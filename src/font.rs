//! Terminus, packed by build.rs. Five drawn sizes, one for each Windows scaling step.

static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/font.bin"));

const SIZES: [i32; 5] = [16, 20, 24, 28, 32];

#[derive(Clone, Copy)]
pub struct Face {
    pub w: i32,
    pub h: i32,
    table: &'static [u8],
    rows: &'static [u8],
}

pub struct Glyph {
    /// Blank rows above the first drawn one.
    pub top: i32,
    pub rows: i32,
    w: i32,
    data: [u16; 32],
}

impl Glyph {
    /// `y` counts from the first drawn row.
    pub fn bit(&self, x: i32, y: i32) -> bool {
        self.data[y as usize] >> (self.w - 1 - x) & 1 != 0
    }
}

impl Face {
    pub fn glyph(&self, c: char) -> Option<Glyph> {
        let at = index(c)? * 4;
        let mut next = u16_at(self.table, at) as usize * 8;
        let mut bit = || {
            next += 1;
            self.rows[(next - 1) / 8] >> (7 - (next - 1) % 8) & 1
        };
        let (rows, mut data, mut row) = (self.table[at + 3] as usize, [0; 32], 0);
        for out in &mut data[..rows] {
            // a 0 means the same as above
            if bit() != 0 {
                row = (0..self.w).fold(0, |row, _| row << 1 | bit() as u16);
            }
            *out = row;
        }
        Some(Glyph { top: self.table[at + 2] as i32, rows: rows as i32, w: self.w, data })
    }
}

pub fn has(c: char) -> bool {
    index(c).is_some()
}

/// Best size for a line this many pixels tall, and how many times to blow it up.
/// Never taller than asked, except that 16 is the smallest there is.
pub fn pick(height: i32) -> (Face, i32) {
    let (size, times) = (1..=8)
        .flat_map(|times| SIZES.map(|size| (size, times)))
        .filter(|(size, times)| size * times <= height)
        .max_by_key(|(size, times)| (size * times, -times))
        .unwrap_or((SIZES[0], 1));
    (face(size), times)
}

fn face(size: i32) -> Face {
    let count = u16_at(BLOB, 0) as usize;
    let mut at = 2 + count * 2;
    loop {
        let (w, h) = (BLOB[at] as i32, BLOB[at + 1] as i32);
        let len = u32::from_le_bytes(BLOB[at + 2..at + 6].try_into().unwrap()) as usize;
        let rows = at + 6 + count * 4;
        if h == size {
            return Face { w, h, table: &BLOB[at + 6..rows], rows: &BLOB[rows..rows + len] };
        }
        at = rows + len;
    }
}

fn index(c: char) -> Option<usize> {
    let (code, mut low, mut high) = (c as u32, 0, u16_at(BLOB, 0) as usize);
    while low < high {
        let mid = (low + high) / 2;
        match (u16_at(BLOB, 2 + mid * 2) as u32).cmp(&code) {
            std::cmp::Ordering::Equal => return Some(mid),
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
        }
    }
    None
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(px: i32, c: char) -> Vec<String> {
        let (f, _) = pick(px);
        let g = f.glyph(c).unwrap();
        (0..f.h)
            .map(|y| (0..f.w).map(|x| if y >= g.top && y < g.top + g.rows && g.bit(x, y - g.top) { '#' } else { '.' }).collect())
            .collect()
    }

    #[test]
    fn capital_t_looks_like_a_t() {
        let want = [
            "........", "........", "#######.", "...#....", "...#....", "...#....", "...#....", "...#....",
            "...#....", "...#....", "...#....", "...#....", "........", "........", "........", "........",
        ];
        assert_eq!(picture(16, 'T'), want);
    }

    #[test]
    fn every_size_has_the_right_cell() {
        for (px, w) in [(16, 8), (20, 10), (24, 12), (28, 14), (32, 16)] {
            let (f, k) = pick(px);
            assert_eq!((f.w, f.h, k), (w, px, 1));
        }
    }

    #[test]
    fn odd_heights_round_down_and_big_ones_multiply() {
        let cell = |px| { let (f, k) = pick(px); f.h * k };
        assert_eq!(cell(18), 16);
        assert_eq!(cell(36), 32);
        assert_eq!(cell(40), 40);
        assert_eq!(cell(48), 48);
        assert_eq!(cell(64), 64);
        assert_eq!(cell(9), 16);
    }

    #[test]
    fn covers_latin_greek_cyrillic_and_box_drawing() {
        for c in "azAZ09 ~\u{e9}\u{e7}\u{153}\u{3bb}\u{416}\u{2500}\u{2026}\u{20ac}".chars() {
            assert!(has(c), "{c:?}");
        }
    }

    /// These need shaping or right to left order, so they are left to Windows.
    #[test]
    fn leaves_hebrew_arabic_cjk_and_emoji_alone() {
        for c in "\u{5d0}\u{645}\u{4e2d}\u{1f600}\u{301}".chars() {
            assert!(!has(c), "{c:?}");
        }
    }
}
