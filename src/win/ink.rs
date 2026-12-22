//! The bitmap behind the panel, and the letters on it.

use super::wide;
use crate::{
    image::Canvas,
    text::right_to_left,
    view::{Face, Item, Side, Size},
};
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

/// The ones Windows 11 uses itself. Windows 10 has the second of each pair.
const FACES: [([&str; 2], i32, u32); 4] = [
    (["Segoe UI Variable Text", "Segoe UI"], 13, DEFAULT_QUALITY as u32),
    (["Segoe UI Variable Small", "Segoe UI"], 12, DEFAULT_QUALITY as u32),
    (["Consolas", "Courier New"], 13, DEFAULT_QUALITY as u32),
    // icons with coloured edges look broken
    (["Segoe Fluent Icons", "Segoe MDL2 Assets"], 16, ANTIALIASED_QUALITY as u32),
];

pub struct Fonts {
    dc: HDC,
    fonts: [HFONT; FACES.len()],
}

impl Fonts {
    pub fn new(size: &Size) -> Fonts {
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        let fonts = FACES.map(|(names, px, quality)| unsafe {
            let make = |name: &str| CreateFontW(-size.px(px), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, quality, 0, wide(name).as_ptr());
            let first = make(names[0]);
            // asked for a font it does not have, Windows quietly takes another one
            if face(dc, first).eq_ignore_ascii_case(names[0]) {
                return first;
            }
            DeleteObject(first);
            make(names[1])
        });
        Fonts { dc, fonts }
    }

    pub fn width(&self, face: Face, text: &str) -> i32 {
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.is_empty() {
            return 0;
        }
        let mut size = unsafe { std::mem::zeroed() };
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            GetTextExtentPoint32W(self.dc, units.as_ptr(), units.len() as i32, &mut size);
        }
        size.cx
    }

    /// How many of these have room in `room` pixels.
    pub fn fits(&self, face: Face, units: &[u16], room: i32) -> usize {
        if units.is_empty() {
            return 0;
        }
        let (mut fit, mut size) = (0, unsafe { std::mem::zeroed() });
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            GetTextExtentExPointW(self.dc, units.as_ptr(), units.len() as i32, room, &mut fit, null_mut(), &mut size);
        }
        fit as usize
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            self.fonts.iter().for_each(|f| _ = DeleteObject(*f));
        }
    }
}

fn face(dc: HDC, font: HFONT) -> String {
    let mut name = [0; 64];
    let len = unsafe {
        SelectObject(dc, font);
        GetTextFaceW(dc, name.len() as i32, name.as_mut_ptr())
    };
    String::from_utf16_lossy(&name[..(len - 1).max(0) as usize])
}

pub struct Ink {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Ink {
    pub fn new(w: i32, h: i32) -> Option<Ink> {
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..info.bmiHeader
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            Some(Ink { dc, bitmap, before, bits: bits as *mut u32, w, h })
        }
    }

    pub fn draw(&mut self, items: &[Item], fonts: &Fonts) {
        unsafe { GdiFlush() };
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) };
        let mut canvas = Canvas { w: self.w, h: self.h, px };
        for item in items {
            match item {
                Item::Fill(at, color) => canvas.fill(*at, *color),
                Item::Round(at, radius, color) => canvas.round(*at, *radius, *color),
                Item::Picture(at, radius, image) => canvas.picture(*at, *radius, image),
                Item::Text { .. } => {}
            }
        }
        for item in items {
            let Item::Text { at, face, color, side, text } = item else { continue };
            let place = match side {
                Side::Left => DT_LEFT,
                Side::Right => DT_RIGHT,
                Side::Middle => DT_CENTER,
            };
            let order = if right_to_left(text) { DT_RTLREADING } else { 0 };
            let units: Vec<u16> = text.encode_utf16().collect();
            if units.is_empty() {
                continue;
            }
            let mut rect = RECT { left: at.left, top: at.top, right: at.right, bottom: at.bottom };
            unsafe {
                SelectObject(self.dc, fonts.fonts[*face as usize]);
                SetTextColor(self.dc, color.swap_bytes() >> 8);
                DrawTextW(self.dc, units.as_ptr(), units.len() as i32, &mut rect, DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS | place | order);
            }
        }
        unsafe { GdiFlush() };
    }

    pub fn show(&self, to: HDC) {
        unsafe { BitBlt(to, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }

    /// The finished picture, 0xRRGGBB and nothing useful in the top byte.
    pub fn pixels(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) }
    }
}

impl Drop for Ink {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Rect;

    const ALL: [Face; 4] = [Face::Text, Face::Small, Face::Mono, Face::Glyph];

    fn text(at: Rect, face: Face, text: &str) -> Item<'_> {
        Item::Text { at, face, color: 0xffffff, side: Side::Left, text: text.into() }
    }

    #[test]
    fn every_font_is_one_of_the_two_asked_for() {
        for dpi in [96, 144, 288] {
            let fonts = Fonts::new(&Size::new(dpi));
            for (font, (names, ..)) in fonts.fonts.iter().zip(FACES) {
                let got = face(fonts.dc, *font);
                assert!(names.contains(&got.as_str()), "{got} instead of {names:?}");
            }
        }
    }

    #[test]
    fn letters_stay_in_their_place() {
        let fonts = Fonts::new(&Size::new(96));
        for face in ALL {
            let mut ink = Ink::new(200, 60).unwrap();
            let at = Rect::new(20, 10, 80, 30);
            let long = if face == Face::Glyph { "\u{e8a5}".into() } else { "a long line that does not fit \u{645}\u{631}\u{62d} \u{1f600}".repeat(9) };
            ink.draw(&[Item::Fill(Rect::new(0, 0, 200, 60), 0), text(at, face, &long)], &fonts);
            let lit = |inside: bool| (0..60 * 200).filter(|i| at.has(i % 200, i / 200) == inside && ink.pixels()[*i as usize] & 0xffffff != 0).count();
            assert!(lit(true) > 20 && lit(false) == 0, "{face:?} {} {}", lit(true), lit(false));
        }
    }

    /// Windows reads from the pointer even if the length is 0, and Rust's leads nowhere.
    #[test]
    fn an_empty_text_draws_nothing() {
        let fonts = Fonts::new(&Size::new(96));
        for face in ALL {
            let mut ink = Ink::new(50, 20).unwrap();
            ink.draw(&[Item::Fill(Rect::new(0, 0, 50, 20), 0), text(Rect::new(0, 0, 50, 20), face, "")], &fonts);
            assert!(ink.pixels().iter().all(|p| p & 0xffffff == 0));
            assert_eq!((fonts.width(face, ""), fonts.fits(face, &[], 100)), (0, 0));
        }
    }

    #[test]
    fn colours_are_not_mixed_up() {
        let fonts = Fonts::new(&Size::new(288));
        let mut ink = Ink::new(90, 60).unwrap();
        let red = Item::Text { at: Rect::new(0, 0, 90, 60), face: Face::Text, color: 0xff0000, side: Side::Middle, text: "\u{2588}\u{2588}".into() };
        ink.draw(&[Item::Fill(Rect::new(0, 0, 90, 60), 0x0000ff), red], &fonts);
        assert_eq!((ink.pixels()[0] & 0xffffff, ink.pixels()[30 * 90 + 40] & 0xffffff), (0x0000ff, 0xff0000));
    }

    #[test]
    fn measuring_agrees_with_itself() {
        let fonts = Fonts::new(&Size::new(96));
        for face in [Face::Text, Face::Small, Face::Mono] {
            let units: Vec<u16> = "aaaaaaaa".encode_utf16().collect();
            assert_eq!(fonts.fits(face, &units, fonts.width(face, "aaaa")), 4, "{face:?}");
            assert!(fonts.width(face, "aaaa") > 0 && fonts.fits(face, &units, 0) == 0 && fonts.width(face, "") == 0);
        }
    }
}
