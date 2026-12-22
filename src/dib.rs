//! Reads the bitmap layout the clipboard uses, just enough to draw it in two colours.

pub struct Dib<'a> {
    pub w: u32,
    pub h: u32,
    top_down: bool,
    bpp: u32,
    stride: usize,
    masks: [u32; 3],
    palette: &'a [u8],
    pixels: &'a [u8],
}

impl<'a> Dib<'a> {
    /// Nothing for compressed bitmaps and for headers that promise more than there is.
    pub fn parse(bytes: &'a [u8]) -> Option<Dib<'a>> {
        let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().unwrap()));
        let header = number(0)? as usize;
        let (w, h) = (number(4)? as i32, number(8)? as i32);
        let (bpp, compression, used) = (number(12)? >> 16, number(16)?, number(32)? as usize);
        if header < 40 || w <= 0 || h == 0 {
            return None;
        }

        let mut at = header;
        let masks = match (compression, bpp) {
            (0, 16) => [0x7c00, 0x03e0, 0x001f],
            (0, 32) => [0xff_0000, 0xff00, 0xff],
            (0, 1 | 4 | 8 | 24) => [0; 3],
            // the masks sit right after a short header and inside a long one
            (3 | 6, 16 | 32) => {
                if header == 40 {
                    at += if compression == 3 { 12 } else { 16 };
                }
                [number(40)?, number(44)?, number(48)?]
            }
            _ => return None,
        };

        let colors = match (used, bpp) {
            (0, 1..=8) => 1 << bpp,
            _ => used,
        };
        let palette = bytes.get(at..at.checked_add(colors.checked_mul(4)?)?)?;
        let stride = (w as usize * bpp as usize).div_ceil(32) * 4;
        let pixels = bytes.get(at + palette.len()..)?;
        if stride.checked_mul(h.unsigned_abs() as usize)? > pixels.len() {
            return None;
        }
        Some(Dib { w: w as u32, h: h.unsigned_abs(), top_down: h < 0, bpp, stride, masks, palette, pixels })
    }

    /// Brightness, 0 to 255. Row 0 is the top one.
    pub fn gray(&self, x: u32, y: u32) -> u8 {
        let row = if self.top_down { y } else { self.h - 1 - y } as usize * self.stride;
        let x = x as usize;
        let [b, g, r] = match self.bpp {
            24 => self.pixels[row + x * 3..][..3].try_into().unwrap(),
            16 => {
                let at = row + x * 2;
                self.channels(u16::from_le_bytes([self.pixels[at], self.pixels[at + 1]]) as u32)
            }
            32 => self.channels(u32::from_le_bytes(self.pixels[row + x * 4..][..4].try_into().unwrap())),
            bpp => {
                let bit = x * bpp as usize;
                let shift = 8 - bpp as usize - bit % 8;
                let index = (self.pixels[row + bit / 8] >> shift) as usize & ((1 << bpp) - 1);
                match self.palette.get(index * 4..index * 4 + 3) {
                    Some(color) => color.try_into().unwrap(),
                    None => [0; 3],
                }
            }
        };
        ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8
    }

    fn channels(&self, pixel: u32) -> [u8; 3] {
        let one = |mask: u32| match mask {
            0 => 0,
            _ => {
                let shift = mask.trailing_zeros();
                (((pixel & mask) >> shift) as u64 * 255 / (mask >> shift) as u64) as u8
            }
        };
        [one(self.masks[2]), one(self.masks[1]), one(self.masks[0])]
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A bitmap header with `extra` between it and the pixels.
    pub fn dib(w: i32, h: i32, bpp: u16, compression: u32, colors: u32, extra: &[u8], pixels: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(40u32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(bpp.to_le_bytes());
        b.extend(compression.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend([0; 8]);
        b.extend(colors.to_le_bytes());
        b.extend([0; 4]);
        b.extend(extra);
        b.extend(pixels);
        b
    }

    #[test]
    fn rows_are_stored_bottom_up() {
        let b = dib(1, 2, 32, 0, 0, &[], &[255, 255, 255, 0, 0, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.w, d.h, d.gray(0, 0), d.gray(0, 1)), (1, 2, 0, 255));
    }

    #[test]
    fn a_negative_height_means_top_down() {
        let b = dib(1, -2, 32, 0, 0, &[], &[255, 255, 255, 0, 0, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.h, d.gray(0, 0), d.gray(0, 1)), (2, 255, 0));
    }

    #[test]
    fn rows_of_24_bit_pixels_are_padded_to_four_bytes() {
        let b = dib(1, 2, 24, 0, 0, &[], &[0, 0, 0, 9, 255, 255, 255, 9]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.gray(0, 0), d.gray(0, 1)), (255, 0));
    }

    #[test]
    fn green_counts_more_than_blue() {
        let b = dib(3, 1, 32, 0, 0, &[], &[255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0]);
        let d = Dib::parse(&b).unwrap();
        assert!(d.gray(1, 0) > d.gray(2, 0) && d.gray(2, 0) > d.gray(0, 0));
    }

    #[test]
    fn channel_masks_are_followed() {
        let masks: Vec<u8> = [0xf800u32, 0x07e0, 0x001f].iter().flat_map(|m| m.to_le_bytes()).collect();
        let b = dib(2, 1, 16, 3, 0, &masks, &[0xff, 0xff, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.gray(0, 0), d.gray(1, 0)), (255, 0));
    }

    #[test]
    fn small_palettes_work() {
        let colors = [0, 0, 0, 0, 255, 255, 255, 0];
        let b = dib(9, 1, 1, 0, 2, &colors, &[0b1000_0000, 0b1000_0000, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((0..9).map(|x| d.gray(x, 0)).collect::<Vec<_>>(), [255, 0, 0, 0, 0, 0, 0, 0, 255]);
        let b = dib(2, 1, 4, 0, 2, &colors, &[0x10, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.gray(0, 0), d.gray(1, 0)), (255, 0));
    }

    #[test]
    fn a_header_that_promises_too_much_is_refused() {
        assert!(Dib::parse(&[]).is_none());
        assert!(Dib::parse(&dib(100, 100, 32, 0, 0, &[], &[0; 16])).is_none());
        assert!(Dib::parse(&dib(i32::MAX, i32::MIN, 32, 0, 0, &[], &[0; 16])).is_none());
        assert!(Dib::parse(&dib(0, 5, 32, 0, 0, &[], &[0; 16])).is_none());
        assert!(Dib::parse(&dib(4, 1, 8, 1, 0, &[0; 1024], &[0; 16])).is_none());
    }
}
