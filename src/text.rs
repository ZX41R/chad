//! Decides who draws a line of text, the built in font or Windows.

use crate::font;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub c: char,
    /// 1, or 2 for the wide ones.
    pub width: i32,
    /// Whether the built in font has it.
    pub known: bool,
}

/// The line as cells, or nothing when it has to be drawn in one piece: Arabic and
/// Hebrew run right to left, others join or stack their letters.
pub fn cells(text: &str) -> Option<Vec<Cell>> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        match c as u32 {
            _ if font::has(c) => out.push(Cell { c, width: 1, known: true }),
            0x300..=0x36f | 0x590..=0x109f | 0x1780..=0x18af | 0x1a00..=0x1cff | 0x20d0..=0x20ff | 0xa800..=0xabff => return None,
            _ if backwards(c) => return None,
            // variation selectors and skin tones change the character before them
            0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0000..=0xe0fff => {}
            _ => out.push(Cell { c, width: if wide(c) { 2 } else { 1 }, known: false }),
        }
    }
    Some(out)
}

/// The first letter decides.
pub fn right_to_left(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(backwards)
}

/// Breaks text into lines of at most `width` cells.
pub fn wrap(text: &str, width: i32, max_lines: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (mut row, mut used) = (String::new(), 0);
        for c in line.chars().flat_map(|c| std::iter::repeat_n(if c == '\t' { ' ' } else { c }, if c == '\t' { 4 } else { 1 })) {
            if c.is_control() {
                continue;
            }
            let cells = if wide(c) { 2 } else { 1 };
            if used + cells > width {
                out.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push(c);
            used += cells;
        }
        out.push(row);
        if out.len() >= max_lines {
            break;
        }
    }
    out.truncate(max_lines);
    out
}

fn backwards(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefe | 0x10800..=0x10fff | 0x1e800..=0x1efff)
}

fn wide(c: char) -> bool {
    !font::has(c)
        && matches!(c as u32, 0x1100..=0x115f | 0x2300..=0x27bf | 0x2b00..=0x2bff | 0x2e80..=0xa4cf | 0xac00..=0xd7a3
            | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f000..=0x1faff | 0x20000..=0x3fffd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(s: &str) -> Option<Vec<(i32, bool)>> {
        cells(s).map(|v| v.iter().map(|c| (c.width, c.known)).collect())
    }

    #[test]
    fn latin_is_one_cell_each_from_the_built_in_font() {
        assert_eq!(shape("a\u{e9}\u{416}"), Some(vec![(1, true); 3]));
    }

    #[test]
    fn chinese_and_emoji_take_two_cells_between_known_letters() {
        assert_eq!(shape("a\u{4e2d}b"), Some(vec![(1, true), (2, false), (1, true)]));
        assert_eq!(shape("\u{1f600}\u{2705}"), Some(vec![(2, false); 2]));
    }

    #[test]
    fn emoji_modifiers_take_no_room() {
        assert_eq!(shape("\u{2764}\u{fe0f}\u{1f44d}\u{1f3fd}").unwrap().len(), 2);
    }

    #[test]
    fn scripts_that_join_or_run_backwards_stay_in_one_piece() {
        for s in ["abc \u{645}\u{631}\u{62d}\u{628}\u{627}", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}", "\u{928}\u{92e}", "\u{e2a}\u{e27}", "e\u{301}"] {
            assert_eq!(shape(s), None, "{s}");
        }
    }

    #[test]
    fn direction_comes_from_the_first_letter() {
        assert!(right_to_left("123 \u{645}\u{631} abc"));
        assert!(!right_to_left("abc \u{645}"));
        assert!(!right_to_left("123"));
    }

    #[test]
    fn long_lines_wrap_and_tabs_become_spaces() {
        assert_eq!(wrap("abcdef\r\n\tx\n\nz", 4, 99), ["abcd", "ef", "    ", "x", "", "z"]);
        assert_eq!(wrap("\u{4e2d}\u{4e2d}\u{4e2d}", 4, 99), ["\u{4e2d}\u{4e2d}", "\u{4e2d}"]);
        assert_eq!(wrap("a\nb\nc", 4, 2), ["a", "b"]);
    }
}
