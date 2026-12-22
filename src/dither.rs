//! Turns a picture into dots.

use crate::canvas::Bits;

/// Fits `size` into `max` without changing its shape. Small pictures are not blown up.
pub fn fit(size: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let scale = (max.0 as f32 / size.0 as f32).min(max.1 as f32 / size.1 as f32).min(1.0);
    let one = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    (one(size.0), one(size.1))
}

/// Shrinks to `to` and dithers the way the first Macintosh did (Bill Atkinson's).
pub fn dither(size: (u32, u32), gray: impl Fn(u32, u32) -> u8, to: (u32, u32)) -> Bits {
    let (w, h) = (to.0 as usize, to.1 as usize);
    let mut light = shrink(size, gray, to);
    stretch(&mut light);

    let mut out = Bits::new(w as u16, h as u16);
    for y in 0..h {
        for x in 0..w {
            let old = light[y * w + x];
            let on = old >= 128;
            if on {
                out.set(x as i32, y as i32);
            }
            // an eighth each to six neighbours, a quarter is thrown away. keeps blacks black.
            let error = (old - if on { 255 } else { 0 }) / 8;
            for (dx, dy) in [(1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                let (nx, ny) = (x as i32 + dx, y + dy);
                if (0..w as i32).contains(&nx) && ny < h {
                    light[ny * w + nx as usize] += error;
                }
            }
        }
    }
    out
}

/// Average of every source pixel that lands in a target one.
fn shrink(size: (u32, u32), gray: impl Fn(u32, u32) -> u8, to: (u32, u32)) -> Vec<i32> {
    let span = |i: u32, from: u32, to: u32| {
        let start = (i as u64 * from as u64 / to as u64) as u32;
        let end = ((i + 1) as u64 * from as u64 / to as u64) as u32;
        start..end.max(start + 1)
    };
    let mut out = Vec::with_capacity((to.0 * to.1) as usize);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let (mut sum, mut count) = (0u64, 0u64);
            for sy in span(y, size.1, to.1) {
                for sx in span(x, size.0, to.0) {
                    sum += gray(sx, sy) as u64;
                    count += 1;
                }
            }
            out.push((sum / count) as i32);
        }
    }
    out
}

/// Stretches the contrast, or a dark window would come out as a black box.
fn stretch(light: &mut [i32]) {
    let mut sorted = light.to_vec();
    sorted.sort_unstable();
    let (low, high) = (sorted[sorted.len() / 100], sorted[sorted.len() - 1 - sorted.len() / 100]);
    if high - low >= 16 {
        light.iter_mut().for_each(|v| *v = ((*v - low) * 255 / (high - low)).clamp(0, 255));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(b: &Bits, x0: i32, x1: i32) -> f32 {
        let n = (0..b.h as i32).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|(x, y)| b.get(*x, *y)).count();
        n as f32 / ((x1 - x0) * b.h as i32) as f32
    }

    #[test]
    fn keeps_the_shape_and_never_grows() {
        assert_eq!(fit((1920, 1080), (144, 80)), (142, 80));
        assert_eq!(fit((80, 4000), (144, 80)), (2, 80));
        assert_eq!(fit((4000, 3), (144, 80)), (144, 1));
        assert_eq!(fit((10, 10), (144, 80)), (10, 10));
    }

    #[test]
    fn black_stays_black_and_white_stays_white() {
        let half = dither((64, 64), |x, _| if x < 32 { 0 } else { 255 }, (32, 32));
        assert_eq!(lit(&half, 0, 15), 0.0);
        assert_eq!(lit(&half, 17, 32), 1.0);
    }

    #[test]
    fn a_ramp_gets_steadily_lighter() {
        let ramp = dither((256, 64), |x, _| x as u8, (128, 32));
        let steps: Vec<f32> = (0..4).map(|i| lit(&ramp, i * 32, i * 32 + 32)).collect();
        assert!(steps.windows(2).all(|p| p[0] + 0.1 < p[1]), "{steps:?}");
    }

    /// A screenshot of a dark window is nearly all black. It still has to show something.
    #[test]
    fn a_dark_picture_is_stretched_to_full_range() {
        let dark = dither((100, 100), |x, _| if x % 20 < 10 { 12 } else { 40 }, (100, 100));
        assert!(lit(&dark, 0, 100) > 0.3);
    }

    #[test]
    fn a_flat_picture_does_not_divide_by_zero() {
        assert_eq!(lit(&dither((10, 10), |_, _| 0, (5, 5)), 0, 5), 0.0);
        assert_eq!(lit(&dither((10, 10), |_, _| 255, (5, 5)), 0, 5), 1.0);
    }
}
