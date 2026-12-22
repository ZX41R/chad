//! Packs the Terminus BDF files into one blob, and makes the icon and the version info.
//!
//! The blob, src/font.rs reads it back:
//!
//!   u16 count, then count code points (u16, sorted)
//!   per size: u8 width, u8 height, u32 bytes of rows
//!             count entries of u16 where its rows start, u8 blank rows on top, u8 rows
//!             the rows, a 0 bit for the same as above, or a 1 and width bits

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
        // A, Alpha and the Cyrillic A are the same picture, once is enough
        let (mut table, mut bytes, mut seen) = (Vec::new(), Vec::new(), BTreeMap::new());
        for code in &codes {
            let rows = &font.glyphs[code];
            let top = rows.iter().take_while(|r| **r == 0).count();
            let end = rows.iter().rposition(|r| *r != 0).map_or(top, |i| i + 1);
            let rows = &rows[top..end];
            let at = *seen.entry(rows).or_insert_with(|| {
                let at = bytes.len();
                bytes.extend(squeeze(rows, font.width));
                at
            });
            table.extend(u16::try_from(at).unwrap().to_le_bytes());
            table.extend([top as u8, rows.len() as u8]);
        }
        out.extend([font.width as u8, font.height as u8]);
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(table);
        out.extend(bytes);
    }
    let dir = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&dir).join("font.bin"), out).unwrap();

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res = Path::new(&dir).join("chad.res");
        fs::write(&res, resources()).unwrap();
        println!("cargo::rustc-link-arg-bins={}", res.display());
    }
}

/// Icon, version and manifest, the way rc.exe would write them.
fn resources() -> Vec<u8> {
    let mut out = resource(0, 0, &[]);
    let sizes = [16, 20, 24, 32, 40, 48, 64, 256];
    let mut group = words(&[0, 1, sizes.len() as u16]);
    for (i, size) in sizes.into_iter().enumerate() {
        let image = icon(size);
        group.extend([size as u8, size as u8, 2, 0]);
        group.extend(words(&[1, 1]));
        group.extend((image.len() as u32).to_le_bytes());
        group.extend(words(&[i as u16 + 1]));
        out.extend(resource(3, i as u16 + 1, &image));
    }
    out.extend(resource(14, 1, &group));
    out.extend(resource(16, 1, &version()));
    out.extend(resource(24, 1, MANIFEST.as_bytes()));
    out
}

fn resource(kind: u16, name: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    out.extend(words(&[0xffff, kind, 0xffff, name, 0, 0, if kind == 0 { 0 } else { 0x1030 }, if kind == 0 { 0 } else { 0x409 }, 0, 0, 0, 0]));
    out.extend(data);
    pad(&mut out);
    out
}

/// A card with a cut corner and C, H, A and D punched into it. Two colors and a mask.
fn icon(size: i32) -> Vec<u8> {
    // on a grid of 16: columns at 1, 5, 9 and 13, the zone row on top, then rows 3, 8, 1 and 4
    let holes = [(1, 2), (5, 2), (9, 2), (13, 2), (1, 7), (5, 12), (9, 5), (13, 8)];
    let at = |n: i32| (n * size + 8) / 16;
    let hole = |x: i32, y: i32| holes.iter().any(|(hx, hy)| (at(*hx)..at(hx + 2)).contains(&x) && (at(*hy)..at(hy + 2)).contains(&y));
    let outside = |x: i32, y: i32| x + y < at(3);
    let plane = |bit: &dyn Fn(i32, i32) -> bool| {
        let stride = (size as usize).div_ceil(32) * 4;
        let mut rows = vec![0u8; stride * size as usize];
        for y in 0..size {
            for x in (0..size).filter(|x| bit(*x, y)) {
                rows[(size - 1 - y) as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
        rows
    };
    let mut out = Vec::new();
    for n in [40, size, size * 2, 1 | 1 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(n.to_le_bytes());
    }
    out.extend([0, 0, 0, 0, 0xcc, 0xe1, 0xe9, 0]);
    out.extend(plane(&|x, y| !outside(x, y) && !hole(x, y)));
    out.extend(plane(&outside));
    out
}

fn version() -> Vec<u8> {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let n: Vec<u32> = version.split('.').map(|n| n.parse().unwrap()).collect();
    let (high, low) = (n[0] << 16 | n[1], n[2] << 16);
    let mut fixed = Vec::new();
    for v in [0xfeef04bd, 0x10000, high, low, high, low, 0x3f, 0, 0x40004, 1, 0, 0, 0] {
        fixed.extend(u32::to_le_bytes(v));
    }
    let strings = [("FileDescription", "chad, clipboard history"), ("ProductName", "chad"), ("OriginalFilename", "chad.exe"), ("FileVersion", &version), ("ProductVersion", &version)];
    let strings = strings.map(|(name, value)| block(name, &text(value), value.len() as u16 + 1, 1, &[]));
    let table = block("040904b0", &[], 0, 1, &strings);
    let language = block("Translation", &words(&[0x409, 1200]), 4, 0, &[]);
    let children = [block("StringFileInfo", &[], 0, 1, &[table]), block("VarFileInfo", &[], 0, 1, &[language])];
    block("VS_VERSION_INFO", &fixed, fixed.len() as u16, 0, &children)
}

fn block(name: &str, value: &[u8], len: u16, kind: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = words(&[0, len, kind]);
    out.extend(text(name));
    pad(&mut out);
    out.extend(value);
    for child in children {
        pad(&mut out);
        out.extend(child);
    }
    let len = out.len() as u16;
    out[..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn text(s: &str) -> Vec<u8> {
    words(&s.encode_utf16().chain([0]).collect::<Vec<_>>())
}

fn words(w: &[u16]) -> Vec<u8> {
    w.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness></windowsSettings></application>
</assembly>
"#;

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

fn squeeze(rows: &[u32], width: u32) -> Vec<u8> {
    let mut bits = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let same = i > 0 && rows[i - 1] == *row;
        bits.push(!same);
        if !same {
            bits.extend((0..width).rev().map(|x| row >> x & 1 != 0));
        }
    }
    bits.chunks(8).map(|byte| byte.iter().enumerate().fold(0, |out, (i, bit)| out | (*bit as u8) << (7 - i))).collect()
}
