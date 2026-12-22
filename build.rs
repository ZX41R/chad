//! Packs the Terminus BDF files into one blob. src/font.rs reads it back.
//!
//!   u16 count, then count code points (u16, sorted)
//!   per size: u8 width, u8 height, u32 bytes of rows
//!             count entries of u16 first row, u8 blank rows on top, u8 rows
//!             the rows, width bits each, back to back

use std::{collections::BTreeMap, env, fs, path::Path};

const SIZES: [u32; 5] = [16, 20, 24, 28, 32];

/// Scripts that need shaping or right to left order are left to Windows, and so
/// are combining marks. Braille is 256 glyphs nobody would miss.
fn keep(code: u32) -> bool {
    !matches!(code, 0..=0x1f | 0x7f..=0x9f | 0x300..=0x36f | 0x590..=0x8ff | 0x2800..=0x28ff | 0xe000..=0xffff)
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets");

    let fonts: Vec<_> = SIZES.iter().map(|s| bdf(&format!("assets/ter-u{s}n.bdf"))).collect();
    let codes: Vec<u32> = fonts[0].glyphs.keys().copied().filter(|c| keep(*c)).collect();

    let mut out = Vec::new();
    out.extend((codes.len() as u16).to_le_bytes());
    codes.iter().for_each(|c| out.extend((*c as u16).to_le_bytes()));

    for font in &fonts {
        let (mut table, mut bits, mut first) = (Vec::new(), Bits::default(), 0u16);
        for code in &codes {
            let rows = &font.glyphs[code];
            let top = rows.iter().take_while(|r| **r == 0).count();
            let end = rows.iter().rposition(|r| *r != 0).map_or(top, |i| i + 1);
            table.extend(first.to_le_bytes());
            table.extend([top as u8, (end - top) as u8]);
            for row in &rows[top..end] {
                bits.push(*row, font.width);
            }
            first += (end - top) as u16;
        }
        out.extend([font.width as u8, font.height as u8]);
        out.extend((bits.bytes.len() as u32).to_le_bytes());
        out.extend(table);
        out.extend(bits.bytes);
    }
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("font.bin"), out).unwrap();
}

struct Bdf {
    width: u32,
    height: u32,
    glyphs: BTreeMap<u32, Vec<u32>>,
}

fn bdf(path: &str) -> Bdf {
    let text = fs::read_to_string(path).unwrap();
    let mut font = Bdf { width: 0, height: 0, glyphs: BTreeMap::new() };
    let (mut code, mut rows, mut reading) = (0, Vec::new(), false);
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("FONTBOUNDINGBOX") => {
                font.width = words.next().unwrap().parse().unwrap();
                font.height = words.next().unwrap().parse().unwrap();
            }
            Some("ENCODING") => code = words.next().unwrap().parse().unwrap(),
            Some("BITMAP") => reading = true,
            Some("ENDCHAR") => {
                reading = false;
                assert_eq!(rows.len() as u32, font.height, "{path}: glyph {code:#x} is not a full cell");
                font.glyphs.insert(code, std::mem::take(&mut rows));
            }
            Some(hex) if reading => {
                let spare = hex.len() as u32 * 4 - font.width;
                rows.push(u32::from_str_radix(hex, 16).unwrap() >> spare);
            }
            _ => {}
        }
    }
    font
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: usize,
}

impl Bits {
    fn push(&mut self, value: u32, width: u32) {
        for i in (0..width).rev() {
            if self.used % 8 == 0 {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= ((value >> i & 1) as u8) << (7 - self.used % 8);
            self.used += 1;
        }
    }
}
