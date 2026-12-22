//! A question with two answers, for setup and undo. The title is a real punched card:
//! printed along the top, with the holes for every letter under it.

use crate::{
    canvas::Canvas,
    card::punch,
    view::{BLACK, BONE, DIM, FAINT, Size, TAN},
};

pub struct Notice {
    pub title: &'static str,
    pub lines: Vec<String>,
    pub yes: &'static str,
    /// Empty when there is nothing to choose.
    pub no: &'static str,
}

/// Letters that fit on the card, and on a line below it.
const COLUMNS: i32 = 64;
pub const LINE: i32 = 68;

impl Notice {
    pub fn height(&self, size: &Size) -> i32 {
        size.ch + card_height(size) + 6 * size.unit() + self.lines.len() as i32 * size.ch + size.footer()
    }

    pub fn draw(&self, c: &mut Canvas, size: &Size) {
        let (u, cw, ch) = (size.unit(), size.cw, size.ch);
        let (h, left, right) = (self.height(size), 2 * cw, size.right());
        c.fill(0, 0, size.w, h, FAINT);
        c.fill(1, 1, size.w - 2, h - 2, BLACK);

        c.fill(left, ch, right - left, card_height(size), BONE);
        for i in 0..3 * u {
            c.fill(left, ch + i, 3 * u - i, 1, BLACK);
        }
        size.text(c, left + 2 * cw, ch + 2 * u, right, self.title, BLACK);
        let (row, wide) = (row(size), (cw * 3 / 8).max(1));
        let mut title = self.title.chars();
        for column in 0..COLUMNS {
            let holes = punch(title.next().unwrap_or(' '));
            let x = left + (2 + column) * cw + (cw - wide) / 2;
            for i in 0..12 {
                let color = if holes & (0x800 >> i) != 0 { BLACK } else { TAN };
                c.fill(x, ch + 3 * u + ch + i * row, wide, row * 3 / 5, color);
            }
        }

        let top = ch + card_height(size) + 3 * u;
        for (i, line) in self.lines.iter().enumerate() {
            size.text(c, left, top + i as i32 * ch, right, line, BONE);
        }
        c.fill(left, h - size.footer(), right - left, 1, FAINT);
        for (x, label, color) in self.answers(size) {
            size.text(c, x, h - size.footer() + 1 + 2 * u, right, label, color);
        }
    }

    /// The answer under the mouse.
    pub fn hit(&self, size: &Size, h: i32, x: i32, y: i32) -> Option<bool> {
        if !(h - size.footer() + 1..h - size.unit()).contains(&y) {
            return None;
        }
        let place = self.answers(size).iter().position(|(left, label, _)| (*left..left + label.len() as i32 * size.cw).contains(&x));
        place.map(|i| i == 0)
    }

    fn answers(&self, size: &Size) -> [(i32, &'static str, u8); 2] {
        let yes = size.right() - self.yes.len() as i32 * size.cw;
        [(yes, self.yes, BONE), (yes - (2 + self.no.len() as i32) * size.cw, self.no, DIM)]
    }
}

/// From one row of holes to the next.
fn row(size: &Size) -> i32 {
    size.ch * 5 / 16
}

fn card_height(size: &Size) -> i32 {
    5 * size.unit() + size.ch + 12 * row(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{BLACK, BONE};

    fn notice(lines: usize) -> Notice {
        Notice { title: "CHAD TAKES OVER WIN+V", lines: vec!["x".repeat(68); lines], yes: "enter do it", no: "esc leave it" }
    }

    #[test]
    fn it_grows_with_what_it_has_to_say() {
        for dpi in [96, 120, 144, 192, 288] {
            let size = Size::new(dpi);
            assert_eq!(notice(5).height(&size) - notice(2).height(&size), 3 * size.ch);
        }
    }

    #[test]
    fn draws_at_every_scale_without_touching_the_edge() {
        for dpi in [96, 120, 144, 192, 288] {
            let (size, n) = (Size::new(dpi), notice(4));
            let h = n.height(&size);
            let mut c = Canvas::new(size.w, h);
            n.draw(&mut c, &size);
            let at = |x: i32, y: i32| c.px[(y * c.stride + x) as usize];
            assert!((0..h).all(|y| at(1, y) != BONE && at(size.w - 2, y) != BONE));
            assert_eq!(at(size.w / 2, h - 2), BLACK);
        }
    }

    /// Looks for the holes of a letter where the letter is printed.
    #[test]
    fn the_title_is_really_punched() {
        let size = Size::new(96);
        let n = notice(1);
        let mut c = Canvas::new(size.w, n.height(&size));
        n.draw(&mut c, &size);
        let dark = |x: i32| (0..c.h).filter(|y| c.px[(y * c.stride + x) as usize] == BLACK).count();
        // A is 12-1, a space has no holes at all
        let first = 4 * size.cw + size.cw / 2 - 1;
        assert!(dark(first + 2 * size.cw) > dark(first + 4 * size.cw), "the A in CHAD against the space after it");
    }

    #[test]
    fn both_answers_can_be_clicked() {
        let (size, n) = (Size::new(96), notice(2));
        let h = n.height(&size);
        let y = h - size.ch;
        let hits: Vec<_> = (0..size.w).filter_map(|x| n.hit(&size, h, x, y)).collect();
        assert_eq!(hits.iter().filter(|h| **h).count() as i32, 11 * size.cw);
        assert_eq!(hits.iter().filter(|h| !**h).count() as i32, 12 * size.cw);
        assert_eq!(n.hit(&size, h, size.w / 2, size.ch), None);
    }
}
