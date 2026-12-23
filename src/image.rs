//! Pixels. Everything the panel shows apart from the letters is drawn here.

use crate::place::Rect;

/// Blue in the lowest byte, then green, red and alpha, with the colours already
/// multiplied by the alpha. That is how GDI has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

/// Something to draw on. Colours are 0xRRGGBB and what sticks out gets cut off.
pub struct Canvas<'a> {
    pub w: i32,
    pub h: i32,
    pub px: &'a mut [u32],
}

impl Canvas<'_> {
    pub fn fill(&mut self, at: Rect, color: u32) {
        self.each(at, |_, _, px| *px = color);
    }

    pub fn round(&mut self, at: Rect, radius: f32, color: u32) {
        self.each(at, |x, y, px| *px = mix(*px, color, inside(at, radius, x, y)));
    }

    pub fn picture(&mut self, at: Rect, radius: f32, image: &Image) {
        let to = (at.w().max(1) as u32, at.h().max(1) as u32);
        let other;
        let image = if to == (image.w, image.h) {
            image
        } else {
            other = scale((image.w, image.h), |x, y| image.px[(y * image.w + x) as usize], to);
            &other
        };
        self.each(at, |x, y, px| {
            let over = image.px[(y - at.top) as usize * image.w as usize + (x - at.left) as usize];
            let part = inside(at, radius, x, y);
            let left = 255 - (over >> 24) * part / 255;
            *px = [0, 8, 16].iter().fold(0, |out, s| out | (((over >> s & 0xff) * part + (*px >> s & 0xff) * left + 127) / 255).min(255) << s);
        });
    }

    fn each(&mut self, at: Rect, mut set: impl FnMut(i32, i32, &mut u32)) {
        let (left, right) = (at.left.clamp(0, self.w), at.right.clamp(0, self.w));
        for y in at.top.max(0)..at.bottom.min(self.h) {
            let row = &mut self.px[(y * self.w) as usize..];
            (left..right).zip(&mut row[left as usize..]).for_each(|(x, px)| set(x, y, px));
        }
    }
}

/// How much of a pixel is inside a rectangle with round corners, 0 to 255.
fn inside(at: Rect, radius: f32, x: i32, y: i32) -> u32 {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    let dx = (at.left as f32 + radius - x).max(x - at.right as f32 + radius);
    let dy = (at.top as f32 + radius - y).max(y - at.bottom as f32 + radius);
    if dx <= 0.0 || dy <= 0.0 {
        return 255;
    }
    ((radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 255.0) as u32
}

pub(crate) fn mix(under: u32, over: u32, part: u32) -> u32 {
    [0, 8, 16].iter().fold(0, |out, s| out | (((over >> s & 0xff) * part + (under >> s & 0xff) * (255 - part) + 127) / 255) << s)
}

/// Fits `size` into `max` without changing its shape. Small pictures are not blown up.
pub fn fit(size: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let scale = (max.0 as f32 / size.0 as f32).min(max.1 as f32 / size.1 as f32).min(1.0);
    let one = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    (one(size.0), one(size.1))
}

/// Every new pixel is the average of the area it covers in the old picture.
pub fn scale(size: (u32, u32), color: impl Fn(u32, u32) -> u32, to: (u32, u32)) -> Image {
    // more than eight looks per pixel and direction make no difference anybody can see
    let step = (size.0 / to.0 / 8).min(size.1 / to.1 / 8).max(1);
    let from = (size.0 / step, size.1 / step);
    let across: Vec<Vec<(u32, f32)>> = (0..to.0).map(|x| covered(x, from.0, to.0).collect()).collect();

    let mut out = Image { w: to.0, h: to.1, px: Vec::with_capacity((to.0 * to.1) as usize) };
    // neighbours share the row between them
    let (mut line, mut line_of) = (vec![[0f32; 4]; to.0 as usize], u32::MAX);
    for y in 0..to.1 {
        let mut sum = vec![[0f32; 4]; to.0 as usize];
        for (row, part) in covered(y, from.1, to.1) {
            if row != line_of {
                line_of = row;
                for (cell, spans) in line.iter_mut().zip(&across) {
                    *cell = [0.0; 4];
                    for (column, part) in spans {
                        let color = color(column * step, row * step).to_le_bytes();
                        (0..4).for_each(|i| cell[i] += color[i] as f32 * part);
                    }
                }
            }
            sum.iter_mut().zip(&line).for_each(|(sum, cell)| (0..4).for_each(|i| sum[i] += cell[i] * part));
        }
        out.px.extend(sum.iter().map(|c| u32::from_le_bytes(c.map(|v| (v + 0.5) as u8))));
    }
    out
}

/// What pixel `i` of `to` covers when there were `from` of them, and how much of each.
fn covered(i: u32, from: u32, to: u32) -> impl Iterator<Item = (u32, f32)> {
    let (from, to) = (from as u64, to as u64);
    // in parts of 1/to, so nothing gets lost to rounding
    let (start, end) = (i as u64 * from, (i as u64 + 1) * from);
    (start / to..end.div_ceil(to)).map(move |s| {
        let part = end.min((s + 1) * to) - start.max(s * to);
        (s as u32, part as f32 / from as f32)
    })
}

/// A picture for the list, `h` tall and at most three times as wide. What is longer
/// than that gets cut, squeezed in nobody could tell what it is.
pub fn thumb(size: (u32, u32), color: impl Fn(u32, u32) -> u32, h: u32) -> Image {
    let small = (h as f32 / size.0.min(size.1) as f32).min(1.0);
    let part = |n: u32, most: u32| n.min((most as f32 / small).round() as u32).max(1);
    let part = (part(size.0, 3 * h), part(size.1, h));
    let one = |n: u32| ((n as f32 * small).round() as u32).max(1);
    scale(part, color, (one(part.0), one(part.1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: u32 = 0xff0000;

    fn drawn(w: i32, h: i32, draw: impl Fn(&mut Canvas)) -> Vec<u32> {
        let mut px = vec![0xff00_0000; (w * h) as usize];
        draw(&mut Canvas { w, h, px: &mut px });
        px.iter().map(|p| p & 0xff_ffff).collect()
    }

    fn solid(w: u32, h: u32, color: u32) -> Image {
        Image { w, h, px: vec![color; (w * h) as usize] }
    }

    #[test]
    fn filling_stops_at_the_edges() {
        let px = drawn(4, 3, |c| c.fill(Rect::new(2, 1, 99, 99), RED));
        assert_eq!(px, [0, 0, 0, 0, 0, 0, RED, RED, 0, 0, RED, RED]);
        assert!(drawn(4, 3, |c| c.fill(Rect::new(-9, -9, 5, 5), RED)).iter().all(|p| *p == 0));
    }

    #[test]
    fn round_corners_are_smooth_and_the_same_on_all_four() {
        let px = drawn(20, 12, |c| c.round(Rect::new(0, 0, 20, 12), 4.0, 0xff));
        let at = |x: usize, y: usize| px[y * 20 + x];
        assert_eq!((at(0, 0), at(10, 0), at(0, 6), at(10, 6)), (0, 0xff, 0xff, 0xff));
        assert!((1..0xff).contains(&at(1, 1)), "{}", at(1, 1));
        for (x, y) in (0..5).flat_map(|x| (0..5).map(move |y| (x, y))) {
            assert_eq!([at(19 - x, y), at(x, 11 - y), at(19 - x, 11 - y)], [at(x, y); 3], "{x} {y}");
        }
    }

    #[test]
    fn a_picture_that_fits_exactly_is_copied_as_it_is() {
        let image = Image { w: 2, h: 1, px: vec![0xff11_2233, 0xff44_5566] };
        assert_eq!(drawn(4, 1, |c| c.picture(Rect::new(1, 0, 2, 1), 0.0, &image)), [0, 0x112233, 0x445566, 0]);
    }

    #[test]
    fn see_through_parts_let_the_background_through() {
        let px = drawn(3, 1, |c| {
            c.fill(Rect::new(0, 0, 3, 1), 0x0000ff);
            // nothing, half red, all red
            c.picture(Rect::new(0, 0, 3, 1), 0.0, &Image { w: 3, h: 1, px: vec![0, 0x8080_0000, 0xffff_0000] });
        });
        assert_eq!((px[0], px[2]), (0x0000ff, RED));
        assert!((0x7e..=0x81).contains(&(px[1] >> 16)) && (0x7e..=0x81).contains(&(px[1] & 0xff)), "{:x}", px[1]);
    }

    #[test]
    fn a_picture_gets_scaled_when_the_place_is_another_size() {
        assert!(drawn(4, 4, |c| c.picture(Rect::new(0, 0, 4, 4), 0.0, &solid(3, 9, 0xffff_0000))).iter().all(|p| *p == RED));
    }

    #[test]
    fn a_picture_can_have_round_corners() {
        let px = drawn(16, 16, |c| c.picture(Rect::new(0, 0, 16, 16), 4.0, &solid(16, 16, 0xffff_0000)));
        assert_eq!((px[0], px[8], px[8 * 16 + 8]), (0, RED, RED));
    }

    #[test]
    fn scaling_averages_what_a_pixel_covers() {
        // four columns, black white black white
        let stripes = |x: u32, _: u32| if x % 2 == 1 { 0xffff_ffff } else { 0xff00_0000 };
        let out = scale((4, 2), stripes, (2, 1));
        assert_eq!((out.w, out.h, out.px.len()), (2, 1, 2));
        assert!(out.px.iter().all(|p| (0x7f..=0x80).contains(&(p & 0xff)) && p >> 24 == 0xff), "{:x?}", out.px);
        // three into two, the one in the middle is shared
        let out = scale((3, 1), |x, _| [0xff00_0000, 0xff00_00ff, 0xff00_0000][x as usize], (2, 1));
        assert!(out.px.iter().all(|p| (0x54..=0x56).contains(&(p & 0xff))), "{:x?}", out.px);
    }

    #[test]
    fn a_flat_picture_stays_flat_at_any_size() {
        for (from, to) in [((1, 1), (7, 5)), ((16, 16), (24, 24)), ((24, 24), (16, 16)), ((3840, 2160), (82, 46)), ((5, 9000), (5, 46))] {
            let out = scale(from, |_, _| 0xff12_3456, to);
            assert!(out.px.len() == (to.0 * to.1) as usize && out.px.iter().all(|p| *p == 0xff12_3456), "{from:?} {to:?}");
        }
    }

    #[test]
    fn huge_pictures_are_only_sampled() {
        let looks = std::cell::Cell::new(0);
        scale((8000, 8000), |_, _| { looks.set(looks.get() + 1); 0xff00_0000 }, (46, 46));
        assert!(looks.get() < 2_000_000, "{}", looks.get());
    }

    #[test]
    fn fitting_keeps_the_shape_and_never_enlarges() {
        assert_eq!(fit((1600, 900), (372, 372)), (372, 209));
        assert_eq!(fit((900, 1600), (372, 372)), (209, 372));
        assert_eq!(fit((20, 10), (372, 372)), (20, 10));
        assert_eq!(fit((10_000, 1), (100, 100)), (100, 1));
    }

    #[test]
    fn thumbs_are_as_tall_as_the_row_and_not_too_wide() {
        let size = |w, h| { let t = thumb((w, h), |_, _| 0xff00_0000, 46); (t.w, t.h) };
        assert_eq!(size(1600, 900), (82, 46));
        assert_eq!(size(500, 500), (46, 46));
        assert_eq!(size(8000, 100), (138, 46));
        assert_eq!(size(1080, 2340), (46, 46));
        assert_eq!(size(16, 16), (16, 16));
        assert_eq!(size(2000, 10), (138, 10));
        assert_eq!(size(1, 1), (1, 1));
        assert_eq!(size(1, 5000), (1, 46));
    }

    #[test]
    fn a_cut_thumb_shows_the_top_left_part() {
        // the left half is red, but three times the height is less than that
        let t = thumb((1000, 100), |x, _| if x < 400 { 0xffff_0000 } else { 0xff00_00ff }, 50);
        assert!(t.w == 150 && t.px.iter().all(|p| *p == 0xffff_0000));
        let t = thumb((100, 1000), |_, y| if y < 100 { 0xffff_0000 } else { 0xff00_00ff }, 50);
        assert!(t.h == 50 && t.px.iter().all(|p| *p == 0xffff_0000));
    }
}
