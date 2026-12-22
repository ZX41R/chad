//! Breaks text into lines.

/// Invisible, for text that starts with a letter from the other direction.
const LEFT_TO_RIGHT: char = '\u{200e}';
const RIGHT_TO_LEFT: char = '\u{200f}';

/// The first letter decides, or one of the marks.
pub fn right_to_left(text: &str) -> bool {
    let first = text.chars().find(|c| c.is_alphabetic() || [LEFT_TO_RIGHT, RIGHT_TO_LEFT].contains(c));
    first.is_some_and(|c| matches!(c as u32, 0x200f | 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefe | 0x10800..=0x10fff | 0x1e800..=0x1efff))
}

/// Lines that fit, broken between words where there are any. `fits` gets UTF-16, the way
/// Windows has it, and whether it goes from right to left. It says how much has room.
pub fn wrap(text: &str, max_lines: usize, fits: impl Fn(&[u16], bool) -> usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        // no line is that wide, and measuring all of a huge one again and again takes forever
        let units: Vec<u16> = line.replace('\t', "    ").chars().filter(|c| !c.is_control()).flat_map(|c| c.encode_utf16(&mut [0; 2]).to_vec()).collect();
        let mut rest = &units[..];
        let right = right_to_left(line);
        let whole = |part: &[u16]| {
            let part = String::from_utf16_lossy(part);
            match (right, right_to_left(&part)) {
                (true, false) => format!("{RIGHT_TO_LEFT}{part}"),
                (false, true) => format!("{LEFT_TO_RIGHT}{part}"),
                _ => part,
            }
        };
        loop {
            if out.len() == max_lines {
                return out;
            }
            let near = &rest[..rest.len().min(1000)];
            let mut n = fits(near, right).clamp(1, near.len().max(1));
            if n >= rest.len() {
                out.push(whole(rest));
                break;
            }
            let space = rest[..=n].iter().rposition(|u| *u == ' ' as u16).filter(|at| *at > 0);
            if space.is_none() && (0xd800..0xdc00).contains(&rest[n - 1]) {
                n = if n == 1 { 2 } else { n - 1 };
            }
            let (end, next) = space.map_or((n, n), |at| (at, at + 1));
            out.push(whole(&rest[..end]));
            rest = &rest[next..];
            if rest.is_empty() {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn four(text: &str) -> Vec<String> {
        wrap(text, 99, |line, _| line.len().min(4))
    }

    #[test]
    fn direction_comes_from_the_first_letter() {
        assert!(right_to_left("123 \u{645}\u{631} abc"));
        assert!(!right_to_left("abc \u{645}"));
        assert!(!right_to_left("123"));
    }

    /// A long sentence in Arabic can go on with an English word in the next line.
    #[test]
    fn a_line_keeps_the_direction_of_its_paragraph() {
        let seen = std::cell::RefCell::new(Vec::new());
        let lines = wrap("\u{645}\u{631}\u{62d} word 12\nword \u{645}\u{631}\u{62d}", 99, |l, right| {
            seen.borrow_mut().push(right);
            l.len().min(4)
        });
        assert_eq!(lines.iter().map(|l| right_to_left(l)).collect::<Vec<_>>(), [true, true, true, false, false], "{lines:?}");
        assert_eq!(*seen.borrow(), [true, true, true, false, false]);
        // the marks for it are invisible, and only there when needed
        assert_eq!(lines, ["\u{645}\u{631}\u{62d}", "\u{200f}word", "\u{200f}12", "word", "\u{200e}\u{645}\u{631}\u{62d}"]);
    }

    #[test]
    fn lines_break_between_words() {
        assert_eq!(wrap("one two three", 99, |l, _| l.len().min(8)), ["one two", "three"]);
        assert_eq!(four("ab cd"), ["ab", "cd"]);
        // the space is right where the room ends
        assert_eq!(four("abcd ef"), ["abcd", "ef"]);
        assert_eq!(four("abcd "), ["abcd"]);
    }

    #[test]
    fn a_word_that_is_too_long_gets_cut() {
        assert_eq!(four("abcdefghij kl"), ["abcd", "efgh", "ij", "kl"]);
    }

    #[test]
    fn line_breaks_and_blank_lines_stay() {
        assert_eq!(four("a\r\n\nb\n"), ["a", "", "b"]);
        assert!(four("").is_empty());
    }

    #[test]
    fn tabs_become_spaces_and_control_characters_go() {
        assert_eq!(wrap("\tx\u{7}y", 99, |l, _| l.len()), ["    xy"]);
    }

    #[test]
    fn an_emoji_is_never_cut_in_half() {
        let two = |text| wrap(text, 99, |l: &[u16], _| l.len().min(2));
        assert_eq!(two("a\u{1f600}b"), ["a", "\u{1f600}", "b"]);
        assert_eq!(wrap("\u{1f600}\u{1f600}", 99, |l, _| l.len().min(1)), ["\u{1f600}", "\u{1f600}"]);
    }

    #[test]
    fn it_ends_even_when_nothing_fits_and_after_enough_lines() {
        assert_eq!(wrap("abc", 99, |_, _| 0), ["a", "b", "c"]);
        assert_eq!(wrap("a\nb\nc", 2, |l, _| l.len()), ["a", "b"]);
        assert_eq!(wrap(&"x".repeat(5_000_000), 3, |l, _| l.len().min(4)).len(), 3);
    }
}
