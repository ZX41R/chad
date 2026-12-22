//! PNG and friends to pixels and back. GDI+ does the work.

use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Graphics::{Gdi::BITMAPINFOHEADER, GdiPlus::*},
        UI::Shell::{IStream_Read, IStream_Reset, IStream_Size, SHCreateMemStream},
    },
    core::GUID,
};

/// PixelFormat32bppARGB, a macro in the C headers.
const ARGB: i32 = 0x26_200a;
/// The PNG writer that comes with GDI+.
const ENCODER: GUID = GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0, 0, 0xf8, 0x1e, 0xf3, 0x2e] };

/// 32 bits per pixel, bottom row first, with the transparency kept.
pub fn to_dib(file: &[u8]) -> Option<Vec<u8>> {
    read(file, |image, w, h| {
        let size = w as usize * h as usize * 4;
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: h as i32,
            biPlanes: 1,
            biBitCount: 32,
            biSizeImage: size as u32,
            ..unsafe { std::mem::zeroed() }
        };
        let head = size_of_val(&header);
        let mut out = vec![0; head + size];
        unsafe {
            out.as_mut_ptr().copy_from_nonoverlapping(&raw const header as *const u8, head);
            // a negative stride makes GDI+ write the rows from the bottom up
            lock(image, w, h, -(w as i32 * 4), out.as_mut_ptr().add(head + size - w as usize * 4)).then_some(out)
        }
    })
}

/// Width, height, and blue, green, red and alpha of every pixel, top row first.
pub fn pixels(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    read(file, |image, w, h| {
        let mut out = vec![0; w as usize * h as usize * 4];
        unsafe { lock(image, w, h, w as i32 * 4, out.as_mut_ptr()) }.then_some((w, h, out))
    })
}

/// A PNG file from pixels laid out like that.
pub fn to_png(w: u32, h: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let size = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if size == 0 || size != bgra.len() || i32::try_from(w.checked_mul(4)?).is_err() || i32::try_from(h).is_err() {
        return None;
    }
    session(|| unsafe {
        let mut image = null_mut();
        if GdipCreateBitmapFromScan0(w as i32, h as i32, w as i32 * 4, ARGB, bgra.as_ptr(), &mut image) != 0 || image.is_null() {
            return None;
        }
        let stream = SHCreateMemStream(null(), 0);
        let mut out = None;
        if !stream.is_null() {
            let mut size = 0;
            if GdipSaveImageToStream(image as _, stream, &ENCODER, null()) == 0 && IStream_Size(stream, &mut size) == 0 && IStream_Reset(stream) == 0 {
                let mut file = vec![0u8; size as usize];
                out = (size > 0 && IStream_Read(stream, file.as_mut_ptr() as _, size as u32) == 0).then_some(file);
            }
            release(stream);
        }
        GdipDisposeImage(image as _);
        out
    })
}

/// Starts GDI+ for as long as `work` takes.
fn session<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..unsafe { std::mem::zeroed() } };
    let mut token = 0;
    unsafe {
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return None;
        }
        let out = work();
        GdiplusShutdown(token);
        out
    }
}

/// Opens a picture file and hands it over with its width and height.
fn read<T>(file: &[u8], take: impl FnOnce(*mut GpBitmap, u32, u32) -> Option<T>) -> Option<T> {
    session(|| unsafe {
        let stream = SHCreateMemStream(file.as_ptr(), u32::try_from(file.len()).ok()?);
        if stream.is_null() {
            return None;
        }
        let (mut image, mut out) = (null_mut(), None);
        if GdipCreateBitmapFromStream(stream as _, &mut image) == 0 && !image.is_null() {
            let (mut w, mut h) = (0, 0);
            GdipGetImageWidth(image as _, &mut w);
            GdipGetImageHeight(image as _, &mut h);
            // nothing at all, or more than a gigabyte of pixels
            if (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).is_some_and(|size| (1..1 << 30).contains(&size)) {
                out = take(image, w, h);
            }
            GdipDisposeImage(image as _);
        }
        release(stream as _);
        out
    })
}

/// Copies the pixels to `to`, one row every `stride` bytes. A negative one goes upwards.
unsafe fn lock(image: *mut GpBitmap, w: u32, h: u32, stride: i32, to: *mut u8) -> bool {
    let mut data = BitmapData { Width: w, Height: h, Stride: stride, PixelFormat: ARGB, Scan0: to as _, Reserved: 0 };
    let mode = (ImageLockModeRead | ImageLockModeUserInputBuf) as u32;
    unsafe {
        let ok = GdipBitmapLockBits(image, null(), mode, ARGB, &mut data) == 0;
        if ok {
            GdipBitmapUnlockBits(image, &mut data);
        }
        ok
    }
}

/// IUnknown::Release, the third entry of every COM table.
unsafe fn release(object: *mut core::ffi::c_void) {
    type Release = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
    unsafe {
        let table = *(object as *const *const *const core::ffi::c_void);
        std::mem::transmute::<_, Release>(*table.add(2))(object);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dib::Dib;

    /// Two pixels, solid red and half transparent white.
    #[rustfmt::skip]
    const PNG: &[u8] = &[0x89,0x50,0x4e,0x47,0x0d,0x0a,0x1a,0x0a,0x00,0x00,0x00,0x0d,0x49,0x48,0x44,0x52,0x00,0x00,0x00,0x02,0x00,0x00,0x00,0x01,0x08,0x06,0x00,0x00,0x00,0xf4,0x22,0x7f,0x8a,0x00,0x00,0x00,0x0f,0x49,0x44,0x41,0x54,0x78,0x9c,0x63,0xf8,0xcf,0xc0,0xf0,0x1f,0x08,0x1a,0x00,0x16,0x73,0x05,0x7c,0x26,0x97,0x01,0xd2,0x00,0x00,0x00,0x00,0x49,0x45,0x4e,0x44,0xae,0x42,0x60,0x82];

    #[test]
    fn a_png_becomes_a_bitmap() {
        let out = to_dib(PNG).unwrap();
        assert_eq!(out[40..], [0, 0, 255, 255, 255, 255, 255, 128]);
        let d = Dib::parse(&out).unwrap();
        assert_eq!((d.w, d.h, d.color(1, 0)), (2, 1, 0xffff_ffff));
    }

    #[test]
    fn rows_come_out_bottom_up() {
        // a 1 x 2 bmp file, white on top of black
        let mut file = b"BM".to_vec();
        file.extend(62u32.to_le_bytes());
        file.extend([0; 4]);
        file.extend(54u32.to_le_bytes());
        file.extend(crate::dib::tests::dib(1, 2, 24, 0, 0, &[], &[0, 0, 0, 0, 255, 255, 255, 0]));
        let out = to_dib(&file).unwrap();
        let d = Dib::parse(&out).unwrap();
        assert_eq!((d.color(0, 0), d.color(0, 1)), (0xffff_ffff, 0xff00_0000));
    }

    /// Red, half transparent green, and nothing at all.
    const THREE: [u8; 12] = [0, 0, 255, 255, 0, 255, 0, 128, 0, 0, 0, 0];

    #[test]
    fn pixels_become_a_png_and_come_back_as_they_were() {
        let file = to_png(3, 1, &THREE).unwrap();
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(pixels(&file), Some((3, 1, THREE.to_vec())));
        // two rows stay two rows, the top one first
        let two = [1, 2, 3, 255, 4, 5, 6, 255];
        assert_eq!(pixels(&to_png(1, 2, &two).unwrap()), Some((1, 2, two.to_vec())));
    }

    #[test]
    fn a_png_from_elsewhere_gives_its_pixels() {
        assert_eq!(pixels(PNG), Some((2, 1, vec![0, 0, 255, 255, 255, 255, 255, 128])));
    }

    #[test]
    fn pixels_that_are_not_all_there_make_no_png() {
        assert_eq!(to_png(0, 0, &[]), None);
        assert_eq!(to_png(2, 2, &[0; 4]), None);
        assert_eq!(to_png(u32::MAX, u32::MAX, &[0; 4]), None);
        assert_eq!(pixels(b"this is not a picture"), None);
    }

    #[test]
    fn nonsense_is_refused() {
        assert_eq!(to_dib(b""), None);
        assert_eq!(to_dib(b"this is not a picture"), None);
        assert_eq!(to_dib(&PNG[..40]), None);
    }
}
