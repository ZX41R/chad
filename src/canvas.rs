//! A byte per pixel, each one an index into the palette. All drawing ends up here.

use crate::font::Face;

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// Bytes per row. Windows wants a multiple of four.
    pub stride: i32,
    pub px: Vec<u8>,
}

/// One bit per pixel, rows padded to whole bytes. Set means light.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bits {
    pub w: u16,
    pub h: u16,
    pub data: Vec<u8>,
}

impl Bits {
    pub fn new(w: u16, h: u16) -> Bits {
        Bits { w, h, data: vec![0; w.div_ceil(8) as usize * h as usize] }
    }

    pub fn get(&self, x: i32, y: i32) -> bool {
        let at = y as usize * self.w.div_ceil(8) as usize + x as usize / 8;
        self.data.get(at).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
    }

    pub fn set(&mut self, x: i32, y: i32) {
        let at = y as usize * self.w.div_ceil(8) as usize + x as usize / 8;
        self.data[at] |= 0x80 >> (x % 8);
    }
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let stride = (w + 3) & !3;
        Canvas { w, h, stride, px: vec![0; (stride * h) as usize] }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        let (x0, x1) = (x.clamp(0, self.w), (x + w).clamp(0, self.w));
        for y in y.max(0)..(y + h).min(self.h) {
            let row = (y * self.stride) as usize;
            self.px[row + x0 as usize..row + x1.max(x0) as usize].fill(color);
        }
    }

    /// Draws what fits before `right` and returns where it stopped.
    pub fn text(&mut self, mut x: i32, y: i32, right: i32, face: &Face, times: i32, text: &str, color: u8) -> i32 {
        for c in text.chars() {
            if x + face.w * times > right {
                break;
            }
            if let Some(glyph) = face.glyph(c) {
                for gy in 0..glyph.rows {
                    for gx in 0..face.w {
                        if glyph.bit(gx, gy) {
                            self.fill(x + gx * times, y + (glyph.top + gy) * times, times, times, color);
                        }
                    }
                }
            }
            x += face.w * times;
        }
        x
    }

    pub fn bits(&mut self, x: i32, y: i32, bits: &Bits, times: i32, light: u8, dark: u8) {
        for by in 0..bits.h as i32 {
            for bx in 0..bits.w as i32 {
                let color = if bits.get(bx, by) { light } else { dark };
                self.fill(x + bx * times, y + by * times, times, times, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font;

    #[test]
    fn fill_is_clipped_to_the_canvas() {
        let mut c = Canvas::new(6, 3);
        c.fill(-5, -5, 100, 6, 7);
        c.fill(4, 2, 100, 100, 9);
        c.fill(50, 1, 4, 1, 9);
        assert_eq!(c.stride, 8);
        assert_eq!(&c.px[..6], &[7; 6]);
        assert_eq!(&c.px[8..14], &[0; 6]);
        assert_eq!(&c.px[16..22], &[0, 0, 0, 0, 9, 9]);
    }

    #[test]
    fn text_stops_at_the_right_edge() {
        let (face, times) = font::pick(16);
        let mut c = Canvas::new(100, 16);
        assert_eq!(c.text(0, 0, 40, &face, times, "TTTTTTTT", 1), 40);
        assert!((0..16).all(|y| c.px[(y * c.stride + 40) as usize..(y * c.stride + 100) as usize].iter().all(|p| *p == 0)));
        assert_eq!(c.px[(2 * c.stride) as usize], 1);
    }

    #[test]
    fn bits_remember_what_was_set() {
        let mut b = Bits::new(10, 2);
        b.set(9, 1);
        assert_eq!(b.data, [0, 0, 0, 0x40]);
        assert!(b.get(9, 1) && !b.get(8, 1) && !b.get(9, 0));
    }
}
