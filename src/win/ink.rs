//! The bitmap behind the panel. Windows can write on it what the built in font cannot.

use super::wide;
use crate::{
    canvas::Canvas,
    view::{COLORS, Foreign, Size},
};
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

pub struct Ink {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
    /// For whole lines and for single wide characters.
    fonts: [HFONT; 2],
}

#[repr(C)]
struct Header {
    header: BITMAPINFOHEADER,
    colors: [RGBQUAD; COLORS.len()],
}

impl Ink {
    pub fn new(w: i32, h: i32, size: &Size) -> Option<Ink> {
        let mut info: Header = unsafe { std::mem::zeroed() };
        info.header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 8,
            biClrUsed: COLORS.len() as u32,
            ..info.header
        };
        info.colors = COLORS.map(|[r, g, b]| RGBQUAD { rgbBlue: b, rgbGreen: g, rgbRed: r, rgbReserved: 0 });
        let font = |height: i32, name: &str| unsafe {
            CreateFontW(height, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, NONANTIALIASED_QUALITY as u32, 0, wide(name).as_ptr())
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &raw const info as _, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            let fonts = [font(size.ch, "Tahoma"), font(-(size.ch * 13 / 16), "Tahoma")];
            Some(Ink { dc, bitmap, before, bits: bits as *mut u8, w, h, fonts })
        }
    }

    pub fn draw(&mut self, canvas: &Canvas, foreign: &[Foreign]) {
        assert!(canvas.w == self.w && canvas.h == self.h);
        unsafe {
            GdiFlush();
            self.bits.copy_from_nonoverlapping(canvas.px.as_ptr(), canvas.px.len());
            for f in foreign {
                self.write(f);
            }
            GdiFlush();
        }
    }

    unsafe fn write(&self, f: &Foreign) {
        let single = f.text.chars().count() == 1;
        let place = match (single, f.right_to_left) {
            (true, _) => DT_CENTER,
            (_, true) => DT_RIGHT | DT_RTLREADING | DT_END_ELLIPSIS,
            _ => DT_LEFT | DT_END_ELLIPSIS,
        };
        let text: Vec<u16> = f.text.encode_utf16().collect();
        let mut rect = RECT { left: f.x, top: f.y, right: f.x + f.w, bottom: f.y + f.h };
        let [r, g, b] = COLORS[f.color as usize].map(u32::from);
        unsafe {
            SelectObject(self.dc, self.fonts[single as usize]);
            SetTextColor(self.dc, r | g << 8 | b << 16);
            DrawTextW(self.dc, text.as_ptr(), text.len() as i32, &mut rect, DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | place);
        }
    }

    pub fn show(&self, to: HDC) {
        unsafe { BitBlt(to, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }

    /// The finished picture, a palette index per pixel.
    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (((self.w + 3) & !3) * self.h) as usize) }
    }
}

impl Drop for Ink {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
            self.fonts.iter().for_each(|f| _ = DeleteObject(*f));
        }
    }
}
