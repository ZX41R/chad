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
        let [b, g, r, a] = self.raw(row, x as usize);
        // the colours are multiplied with the alpha already, only the white is missing
        let on = |value: u8| (value as u32 + 255 - a as u32).min(255) as u8;
        u32::from_le_bytes([on(b), on(g), on(r), 255])
    }

    /// Blue, green, red and alpha of every pixel, top row first. The alpha is 255 where
    /// the bitmap has none, and the colours come out without it multiplied in.
    pub fn bgra(&self) -> Vec<u8> {
        let (w, h) = (self.w as usize, self.h as usize);
        // most are stored just the way they are wanted
        let usual = self.bpp == 32 && self.masks[..3] == [0xff_0000, 0xff00, 0xff] && matches!(self.masks[3], 0 | 0xff00_0000);
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let row = if self.top_down { y } else { h - 1 - y } * self.stride;
            if usual {
                out.extend_from_slice(&self.pixels[row..row + w * 4]);
            } else {
                (0..w).for_each(|x| out.extend(self.raw(row, x)));
            }
        }
        if usual && self.masks[3] == 0 {
            out.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
        }
        if self.masks[3] != 0 {
            // stored multiplied with the alpha, wanted without
            for pixel in out.chunks_exact_mut(4).filter(|pixel| pixel[3] < 255) {
                let alpha = pixel[3] as u32;
                pixel[..3].iter_mut().for_each(|value| *value = (*value as u32 * 255 + alpha / 2).checked_div(alpha).unwrap_or(0).min(255) as u8);
            }
        }
        out
    }

    /// Blue, green, red and alpha of the pixel `x` in the row that starts at `row`.
    fn raw(&self, row: usize, x: usize) -> [u8; 4] {
        match self.bpp {
            24 => {
                let pixel = &self.pixels[row + x * 3..][..3];
                [pixel[0], pixel[1], pixel[2], 255]
            }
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
                    Some(color) => [color[0], color[1], color[2], 255],
                    None => [0, 0, 0, 255],
                }
            }
        }
    }

    fn channels(&self, pixel: u32) -> [u8; 4] {
        let one = |mask: u32| match mask {
            0 => 0,
            _ => {
                let shift = mask.trailing_zeros();
                (((pixel & mask) >> shift) as u64 * 255 / (mask >> shift) as u64) as u8
            }
        };
        let [r, g, b, a] = self.masks;
        [one(b), one(g), one(r), if a == 0 { 255 } else { one(a) }]
    }
}

/// One colour value of a pixel that is `alpha` solid, laid on white.
fn on_white(value: u8, alpha: u8) -> u8 {
    ((value as u32 * alpha as u32 + 255 * (255 - alpha as u32)) / 255) as u8
}

/// Alpha, red, green, blue of one pixel out of `Dib::bgra`, on white.
pub fn shown(bgra: &[u8], w: u32, x: u32, y: u32) -> u32 {
    match bgra.get((y as usize * w as usize + x as usize) * 4..).and_then(|rest| rest.get(..4)) {
        Some(p) => u32::from_le_bytes([on_white(p[0], p[3]), on_white(p[1], p[3]), on_white(p[2], p[3]), 255]),
        None => 0xffff_ffff,
    }
}

/// A bitmap for programs that know no transparency: what is see-through is on white.
/// Takes pixels the way `Dib::bgra` gives them.
pub fn plain(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    let mut out = header(40, w, h, 0);
    rows(&mut out, w, bgra, |p| [on_white(p[0], p[3]), on_white(p[1], p[3]), on_white(p[2], p[3]), 255]);
    out
}

/// A bitmap with the long header that says where the alpha is. The colours are multiplied
/// with it, the way browsers write theirs.
pub fn with_alpha(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    let mut out = header(124, w, h, 3);
    for (at, value) in [(40, 0xff_0000u32), (44, 0xff00), (48, 0xff), (52, 0xff00_0000), (56, u32::from_le_bytes(*b"BGRs")), (108, 4)] {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let times = |value: u8, alpha: u8| ((value as u32 * alpha as u32 + 127) / 255) as u8;
    rows(&mut out, w, bgra, |p| [times(p[0], p[3]), times(p[1], p[3]), times(p[2], p[3]), p[3]]);
    out
}

/// Size, width, height, one plane, 32 bits, and how the pixels are laid out.
fn header(size: u32, w: u32, h: u32, compression: u32) -> Vec<u8> {
    let mut out = vec![0; size as usize];
    for (at, value) in [(0, size), (4, w), (8, h), (12, 1 | 32 << 16), (16, compression), (20, w.saturating_mul(h).saturating_mul(4))] {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// Bitmaps start with the bottom row.
fn rows(out: &mut Vec<u8>, w: u32, bgra: &[u8], pixel: impl Fn(&[u8]) -> [u8; 4]) {
    out.reserve(bgra.len());
    // nothing see-through means nothing to work out, and that is most pictures
    let solid = bgra.chunks_exact(4).all(|p| p[3] == 255);
    for row in bgra.chunks_exact((w as usize * 4).max(4)).rev() {
        let start = out.len();
        match solid {
            true => out.extend_from_slice(row),
            false => {
                out.resize(start + row.len(), 0);
                out[start..].chunks_exact_mut(4).zip(row.chunks_exact(4)).for_each(|(to, from)| to.copy_from_slice(&pixel(from)));
            }
        }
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
    fn pixels_come_out_top_row_first_with_their_alpha() {
        // two rows, stored bottom up: blue below, half transparent red on top
        let mut b = with_alpha(1, &[]);
        b[8..12].copy_from_slice(&2i32.to_le_bytes());
        b.extend([255, 0, 0, 255, 0, 0, 255, 128]);
        assert_eq!(Dib::parse(&b).unwrap().bgra(), [0, 0, 255, 128, 255, 0, 0, 255]);
        // no alpha in the bitmap means nothing is see-through
        let b = dib(1, 2, 32, 0, 0, &[], &[1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(Dib::parse(&b).unwrap().bgra(), [4, 5, 6, 255, 1, 2, 3, 255]);
        let b = dib(2, 1, 24, 0, 0, &[], &[1, 2, 3, 4, 5, 6, 0, 0]);
        assert_eq!(Dib::parse(&b).unwrap().bgra(), [1, 2, 3, 255, 4, 5, 6, 255]);
        let b = dib(2, 1, 1, 0, 2, &[0, 0, 0, 0, 255, 255, 255, 0], &[0b0100_0000, 0, 0, 0]);
        assert_eq!(Dib::parse(&b).unwrap().bgra(), [0, 0, 0, 255, 255, 255, 255, 255]);
        let masks: Vec<u8> = [0xf800u32, 0x07e0, 0x001f].iter().flat_map(|m| m.to_le_bytes()).collect();
        let b = dib(1, 1, 16, 3, 0, &masks, &[0x1f, 0, 0, 0]);
        assert_eq!(Dib::parse(&b).unwrap().bgra(), [255, 0, 0, 255]);
    }

    /// Windows and the browsers multiply the colours of such a bitmap with its alpha.
    #[test]
    fn colours_in_a_bitmap_with_alpha_are_taken_as_multiplied() {
        // half transparent white, stored as grey
        let b = with_alpha(1, &[128, 128, 128, 128]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!(d.color(0, 0), WHITE);
        assert_eq!(d.bgra(), [255, 255, 255, 128]);
        // and what comes out goes back in as it was
        let again = super::with_alpha(1, 1, &d.bgra());
        assert_eq!(again[124..], [128, 128, 128, 128]);
    }

    #[test]
    fn a_pixel_of_a_picture_is_shown_on_white() {
        assert_eq!([shown(&THREE, 3, 0, 0), shown(&THREE, 3, 1, 0), shown(&THREE, 3, 2, 0)], [0xffff_0000, 0xff7f_ff7f, WHITE]);
    }

    /// Red, half transparent green, and nothing at all.
    const THREE: [u8; 12] = [0, 0, 255, 255, 0, 255, 0, 128, 9, 9, 9, 0];

    #[test]
    fn a_plain_bitmap_has_what_is_transparent_on_white() {
        let b = plain(3, 1, &THREE);
        assert_eq!((&b[..4], b.len()), (&40u32.to_le_bytes()[..], 40 + 12));
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.w, d.h, d.color(0, 0), d.color(2, 0)), (3, 1, 0xffff_0000, WHITE));
        // every pixel says it is solid, for the programs that do look at the fourth byte
        assert_eq!(b[40..], [0, 0, 255, 255, 127, 255, 127, 255, 255, 255, 255, 255]);
    }

    /// Most pictures have nothing see-through in them, and are big.
    #[test]
    fn a_solid_picture_comes_out_the_same_whichever_way_it_is_made() {
        let solid: Vec<u8> = (0..5 * 3).flat_map(|i| [i as u8, 2 * i as u8, 3 * i as u8, 255]).collect();
        let mut clear = solid.clone();
        clear[3] = 254;
        // one pixel that is not quite solid sends the whole picture down the slow road
        let (fast, slow) = (plain(5, 3, &solid), plain(5, 3, &clear));
        assert_eq!(fast[40 + 4 * 5 * 2 + 4..], slow[40 + 4 * 5 * 2 + 4..]);
        assert_eq!(fast[40..40 + 4 * 5 * 2], slow[40..40 + 4 * 5 * 2]);
        let (fast, slow) = (super::with_alpha(5, 3, &solid), super::with_alpha(5, 3, &clear));
        assert_eq!(fast[124..124 + 4 * 5 * 2], slow[124..124 + 4 * 5 * 2]);
        assert_eq!(Dib::parse(&fast).unwrap().bgra(), solid);
    }

    #[test]
    fn rows_go_into_a_bitmap_bottom_up() {
        let two = [1, 1, 1, 255, 2, 2, 2, 255];
        assert_eq!(plain(1, 2, &two)[40..], [2, 2, 2, 255, 1, 1, 1, 255]);
        assert_eq!(super::with_alpha(1, 2, &two)[124..], [2, 2, 2, 255, 1, 1, 1, 255]);
    }

    /// The way browsers write it: colours multiplied with the alpha, masks in the header.
    #[test]
    fn a_bitmap_with_alpha_says_where_it_is() {
        let b = super::with_alpha(3, 1, &THREE);
        assert_eq!((&b[..4], b.len(), &b[16..20]), (&124u32.to_le_bytes()[..], 124 + 12, &3u32.to_le_bytes()[..]));
        let masks: Vec<u32> = b[40..56].chunks(4).map(|m| u32::from_le_bytes(m.try_into().unwrap())).collect();
        assert_eq!(masks, [0xff_0000, 0xff00, 0xff, 0xff00_0000]);
        assert_eq!(&b[56..60], b"BGRs");
        assert_eq!(b[124..], [0, 0, 255, 255, 0, 128, 0, 128, 0, 0, 0, 0]);
        let d = Dib::parse(&b).unwrap();
        assert_eq!((d.color(0, 0), d.color(2, 0)), (0xffff_0000, WHITE));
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
