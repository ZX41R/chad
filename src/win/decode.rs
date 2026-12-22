//! PNG and friends to the bitmap layout the clipboard uses. GDI+ does the work and is
//! only loaded when there is something to decode.

use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Graphics::{Gdi::BITMAPINFOHEADER, GdiPlus::*},
    UI::Shell::SHCreateMemStream,
};

/// PixelFormat32bppARGB, a macro in the C headers.
const ARGB: i32 = 0x26_200a;

/// 32 bits per pixel, bottom row first, with the transparency kept.
pub fn to_dib(file: &[u8]) -> Option<Vec<u8>> {
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..unsafe { std::mem::zeroed() } };
    let mut token = 0;
    unsafe {
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return None;
        }
        let out = decode(file);
        GdiplusShutdown(token);
        out
    }
}

unsafe fn decode(file: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let stream = SHCreateMemStream(file.as_ptr(), u32::try_from(file.len()).ok()?);
        if stream.is_null() {
            return None;
        }
        let mut image = null_mut();
        let opened = GdipCreateBitmapFromStream(stream as _, &mut image) == 0 && !image.is_null();
        let out = if opened { pixels(image) } else { None };
        if opened {
            GdipDisposeImage(image as _);
        }
        release(stream as _);
        out
    }
}

unsafe fn pixels(image: *mut GpBitmap) -> Option<Vec<u8>> {
    let (mut w, mut h) = (0, 0);
    unsafe {
        GdipGetImageWidth(image as _, &mut w);
        GdipGetImageHeight(image as _, &mut h);
    }
    let size = (w as usize).checked_mul(h as usize)?.checked_mul(4).filter(|s| (1..1 << 30).contains(s))?;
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
        let mut data = BitmapData {
            Width: w,
            Height: h,
            Stride: -(w as i32 * 4),
            PixelFormat: ARGB,
            Scan0: out.as_mut_ptr().add(head + size - w as usize * 4) as _,
            Reserved: 0,
        };
        let mode = (ImageLockModeRead | ImageLockModeUserInputBuf) as u32;
        let ok = GdipBitmapLockBits(image, null(), mode, ARGB, &mut data) == 0;
        if ok {
            GdipBitmapUnlockBits(image, &mut data);
        }
        ok.then_some(out)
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

    #[test]
    fn nonsense_is_refused() {
        assert_eq!(to_dib(b""), None);
        assert_eq!(to_dib(b"this is not a picture"), None);
        assert_eq!(to_dib(&PNG[..40]), None);
    }
}
