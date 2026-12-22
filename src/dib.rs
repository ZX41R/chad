//! Reads the bitmap layout the clipboard uses, just enough to draw a small version.

pub struct Dib<'a> {
    pub w: u32,
    pub h: u32,
    top_down: bool,
    bpp: u32,
    stride: usize,
    /// Red, green, blue and alpha.
    masks: [u32; 4],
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
        let mut masks = match (compression, bpp) {
            (0, 16) => [0x7c00, 0x03e0, 0x001f, 0],
            (0, 32) => [0xff_0000, 0xff00, 0xff, 0],
            (0, 1 | 4 | 8 | 24) => [0; 4],
            // the masks sit right after a short header and inside a long one
            (3 | 6, 16 | 32) => {
                if header == 40 {
                    at += if compression == 3 { 12 } else { 16 };
                }
                [number(40)?, number(44)?, number(48)?, if header >= 56 { number(52)? } else { 0 }]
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
        // an alpha channel that was promised and never filled in would hide everything
        let seen = |pixel: &[u8]| pixel.iter().rev().fold(0, |out, b| out << 8 | *b as u32) & masks[3] != 0;
        if !pixels.chunks_exact(bpp as usize / 8 + (bpp < 8) as usize).any(seen) {
            masks[3] = 0;
        }
        Some(Dib { w: w as u32, h: h.unsigned_abs(), top_down: h < 0, bpp, stride, masks, palette, pixels })
    }

    /// Alpha, red, green, blue. Row 0 is the top one, and what is transparent is on white.
    pub fn color(&self, x: u32, y: u32) -> u32 {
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
        u32::from_le_bytes([b, g, r, 255])
    }

    fn channels(&self, pixel: u32) -> [u8; 3] {
        let one = |mask: u32| match mask {
            0 => 0,
            _ => {
                let shift = mask.trailing_zeros();
                ((pixel & mask) >> shift) as u64 * 255 / (mask >> shift) as u64
            }
        };
        let [r, g, b, a] = self.masks;
        let alpha = if a == 0 { 255 } else { one(a) };
        [b, g, r].map(|mask| ((one(mask) * alpha + 255 * (255 - alpha)) / 255) as u8)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const BLACK: u32 = 0xff00_0000;
    const WHITE: u32 = 0xffff_ffff;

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
        assert_eq!((d.w, d.h, d.color(0, 0), d.color(0, 1)), (1, 2, BLACK, WHITE));
    }

    #[test]
    fn a_negative_height_means_top_down() {
        let b = dib(1, -2, 32, 0, 0, &[], &[255, 255, 255, 0, 0, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.h, d.color(0, 0), d.color(0, 1)), (2, WHITE, BLACK));
    }

    #[test]
    fn rows_of_24_bit_pixels_are_padded_to_four_bytes() {
        let b = dib(1, 2, 24, 0, 0, &[], &[0, 0, 0, 9, 255, 255, 255, 9]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(0, 1)), (WHITE, BLACK));
    }

    #[test]
    fn colours_come_out_the_right_way_round() {
        let b = dib(3, 1, 32, 0, 0, &[], &[255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!([d.color(0, 0), d.color(1, 0), d.color(2, 0)], [0xff00_00ff, 0xff00_ff00, 0xffff_0000]);
    }

    /// The long header, with its own place for the masks.
    fn with_alpha(w: i32, pixels: &[u8]) -> Vec<u8> {
        let mut b = dib(w, 1, 32, 3, 0, &[], &[]);
        b[..4].copy_from_slice(&124u32.to_le_bytes());
        for mask in [0xff_0000u32, 0xff00, 0xff, 0xff00_0000] {
            b.extend(mask.to_le_bytes());
        }
        b.resize(124, 0);
        b.extend(pixels);
        b
    }

    #[test]
    fn what_is_transparent_ends_up_on_white() {
        let b = with_alpha(3, &[0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 255, 255]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(2, 0)), (WHITE, 0xffff_0000));
        assert!((0x7e..=0x80).contains(&(d.color(1, 0) & 0xff)));
    }

    /// Plenty of programs promise an alpha channel and leave it at zero.
    #[test]
    fn an_alpha_channel_nobody_filled_in_is_ignored() {
        let b = with_alpha(2, &[1, 2, 3, 0, 0, 0, 255, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(1, 0)), (0xff03_0201, 0xffff_0000));
    }

    #[test]
    fn channel_masks_are_followed() {
        let masks: Vec<u8> = [0xf800u32, 0x07e0, 0x001f].iter().flat_map(|m| m.to_le_bytes()).collect();
        let b = dib(2, 1, 16, 3, 0, &masks, &[0xff, 0xff, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(1, 0)), (WHITE, BLACK));
    }

    #[test]
    fn small_palettes_work() {
        let colors = [0, 0, 0, 0, 255, 255, 255, 0];
        let b = dib(9, 1, 1, 0, 2, &colors, &[0b1000_0000, 0b1000_0000, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((0..9).map(|x| d.color(x, 0)).collect::<Vec<_>>(), [WHITE, BLACK, BLACK, BLACK, BLACK, BLACK, BLACK, BLACK, WHITE]);
        let b = dib(2, 1, 4, 0, 2, &colors, &[0x10, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(1, 0)), (WHITE, BLACK));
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
