//! Punched card code. One character is one column of twelve rows.

/// Holes in one column. The top bit (0x800) is row 12, then 11, 0, 1 and so on down to 9.
pub type Column = u16;

/// Columns shown next to a clip.
pub const COLUMNS: usize = 24;

/// Latin-1 to EBCDIC, code page 037.
#[rustfmt::skip]
const EBCDIC: [u8; 256] = [
    0x00, 0x01, 0x02, 0x03, 0x37, 0x2d, 0x2e, 0x2f, 0x16, 0x05, 0x25, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
    0x10, 0x11, 0x12, 0x13, 0x3c, 0x3d, 0x32, 0x26, 0x18, 0x19, 0x3f, 0x27, 0x1c, 0x1d, 0x1e, 0x1f,
    0x40, 0x5a, 0x7f, 0x7b, 0x5b, 0x6c, 0x50, 0x7d, 0x4d, 0x5d, 0x5c, 0x4e, 0x6b, 0x60, 0x4b, 0x61,
    0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0x7a, 0x5e, 0x4c, 0x7e, 0x6e, 0x6f,
    0x7c, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xd1, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
    0xd7, 0xd8, 0xd9, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xba, 0xe0, 0xbb, 0xb0, 0x6d,
    0x79, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96,
    0x97, 0x98, 0x99, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xc0, 0x4f, 0xd0, 0xa1, 0x07,
    0x20, 0x21, 0x22, 0x23, 0x24, 0x15, 0x06, 0x17, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x09, 0x0a, 0x1b,
    0x30, 0x31, 0x1a, 0x33, 0x34, 0x35, 0x36, 0x08, 0x38, 0x39, 0x3a, 0x3b, 0x04, 0x14, 0x3e, 0xff,
    0x41, 0xaa, 0x4a, 0xb1, 0x9f, 0xb2, 0x6a, 0xb5, 0xbd, 0xb4, 0x9a, 0x8a, 0x5f, 0xca, 0xaf, 0xbc,
    0x90, 0x8f, 0xea, 0xfa, 0xbe, 0xa0, 0xb6, 0xb3, 0x9d, 0xda, 0x9b, 0x8b, 0xb7, 0xb8, 0xb9, 0xab,
    0x64, 0x65, 0x62, 0x66, 0x63, 0x67, 0x9e, 0x68, 0x74, 0x71, 0x72, 0x73, 0x78, 0x75, 0x76, 0x77,
    0xac, 0x69, 0xed, 0xee, 0xeb, 0xef, 0xec, 0xbf, 0x80, 0xfd, 0xfe, 0xfb, 0xfc, 0xad, 0xae, 0x59,
    0x44, 0x45, 0x42, 0x46, 0x43, 0x47, 0x9c, 0x48, 0x54, 0x51, 0x52, 0x53, 0x58, 0x55, 0x56, 0x57,
    0x8c, 0x49, 0xcd, 0xce, 0xcb, 0xcf, 0xcc, 0xe1, 0x70, 0xdd, 0xde, 0xdb, 0xdc, 0x8d, 0x8e, 0xdf,
];

/// Latin-1 gets its EBCDIC card code. For anything else the low twelve bits are
/// punched straight down the column, which is what IBM called column binary.
pub fn punch(c: char) -> Column {
    match EBCDIC.get(c as usize) {
        Some(&byte) => ebcdic(byte),
        None => c as u32 as Column & 0xfff,
    }
}

pub fn stamp(text: &str) -> [Column; COLUMNS] {
    let mut out = [0; COLUMNS];
    for (column, c) in out.iter_mut().zip(text.chars()) {
        *column = punch(c);
    }
    out
}

/// The System/360 card code. The table is four blocks of four columns, regular
/// except along the edges.
fn ebcdic(byte: u8) -> Column {
    const R12: Column = 0x800;
    const R11: Column = 0x400;
    const R0: Column = 0x200;
    let row = |n: u8| R0 >> n;

    let (zone, low) = ((byte >> 4 & 3) as usize, byte & 15);
    let one = [R12, R11, R0, 0][zone];
    let two = [R12 | R0, R12 | R11, R11 | R0, R12 | R11 | R0][zone];
    // 0 to 8 are a single punch, 9 is 8-1, A to F are 8-2 to 8-7
    let digit = match low {
        0..=8 => row(low),
        _ => row(8) | row(low - 8),
    };

    match byte {
        0x40 => 0,
        0x50 => R12,
        0x60 => R11,
        0x70 => R12 | R11 | R0,
        0x61 => R0 | row(1),
        0x6a => R12 | R11,
        0xc0 => R12 | R0,
        0xd0 => R11 | R0,
        0xe0 => R0 | row(8) | row(2),
        0xe1 => R11 | R0 | row(9) | row(1),
        _ => match (byte >> 6, low) {
            (0, 0) => two | row(9) | row(8) | row(1),
            (0, _) => one | row(9) | digit,
            (1, 0..=8) => two | row(9) | digit,
            (1, _) => one | digit,
            (2, 0) => two | row(8) | row(1),
            (2, 9) | (3, 9) => (if byte < 0xc0 { two } else { one }) | row(9),
            (2, _) => two | digit,
            (_, 0..=8) => one | digit,
            _ => two | row(9) | digit,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows as they are read off a card, e.g. "12-8-3".
    fn rows(c: Column) -> String {
        let names = ["12", "11", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let hit: Vec<_> = (0..12)
            .filter(|i| c & (0x800 >> i) != 0)
            .map(|i| names[i])
            .collect();
        hit.join("-")
    }

    #[test]
    fn letters_and_digits_match_the_029_keypunch() {
        for (c, want) in [
            ('A', "12-1"), ('I', "12-9"), ('J', "11-1"), ('R', "11-9"), ('S', "0-2"), ('Z', "0-9"),
            ('0', "0"), ('1', "1"), ('9', "9"),
        ] {
            assert_eq!(rows(punch(c)), want, "{c}");
        }
    }

    #[test]
    fn lower_case_adds_a_second_zone_punch() {
        for (c, want) in [('a', "12-0-1"), ('i', "12-0-9"), ('j', "12-11-1"), ('r', "12-11-9"), ('s', "11-0-2"), ('z', "11-0-9")] {
            assert_eq!(rows(punch(c)), want, "{c}");
        }
    }

    #[test]
    fn punctuation_matches_the_029_keypunch() {
        for (c, want) in [
            ('&', "12"), ('-', "11"), ('/', "0-1"), ('.', "12-3-8"), ('<', "12-4-8"), ('(', "12-5-8"),
            ('+', "12-6-8"), ('|', "12-7-8"), ('!', "11-2-8"), ('$', "11-3-8"), ('*', "11-4-8"),
            (')', "11-5-8"), (';', "11-6-8"), (',', "0-3-8"), ('%', "0-4-8"), ('_', "0-5-8"),
            ('>', "0-6-8"), ('?', "0-7-8"), (':', "2-8"), ('#', "3-8"), ('@', "4-8"), ('\'', "5-8"),
            ('=', "6-8"), ('"', "7-8"),
        ] {
            assert_eq!(rows(punch(c)), want, "{c}");
        }
    }

    #[test]
    fn a_space_is_an_unpunched_column() {
        assert_eq!(punch(' '), 0);
    }

    /// Any mix of zones, 8 and 9 plus at most one of 1 to 7 is a legal column, and each is used once.
    #[test]
    fn latin_1_uses_every_legal_column_exactly_once() {
        let mut all: Vec<Column> = (0u8..=255).map(|b| punch(b as char)).collect();
        assert!(all.iter().all(|c| (c & 0x1fc).count_ones() <= 1));
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 256);
    }

    #[test]
    fn other_scripts_are_punched_in_column_binary() {
        assert_eq!(punch('\u{0645}'), 0x645); // arabic meem
        assert_eq!(punch('\u{4e2d}'), 0xe2d); // low twelve bits only
    }

    #[test]
    fn a_short_clip_leaves_the_rest_of_the_card_blank() {
        let s = stamp("Hi");
        assert_eq!(rows(s[0]), "12-8");
        assert_eq!(rows(s[1]), "12-0-9");
        assert!(s[2..].iter().all(|c| *c == 0));
    }

    #[test]
    fn a_long_clip_is_cut_at_the_last_column() {
        assert_eq!(stamp(&"9".repeat(500)), [1; COLUMNS]);
    }
}
