//! Makes the icon and the version info, the way rc.exe would.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res = Path::new(&env::var("OUT_DIR").unwrap()).join("chad.res");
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
        group.extend([size as u8, size as u8, 0, 0]);
        group.extend(words(&[1, 32]));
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

/// A clipboard. Laid out on a grid of 16 and moved to whole pixels at every size, so
/// the small ones stay sharp.
fn icon(size: i32) -> Vec<u8> {
    // left, top, right, bottom, how round, colour at the top and at the bottom
    let shapes = [
        (2, 2, 14, 16, 24, 0x2a8de8, 0x0067c0),
        (4, 5, 12, 14, 8, 0xffffff, 0xeef5fc),
        (5, 7, 11, 8, 0, 0x8fbce6, 0x8fbce6),
        (5, 9, 11, 10, 0, 0x8fbce6, 0x8fbce6),
        (5, 11, 9, 12, 0, 0x8fbce6, 0x8fbce6),
        (5, 0, 11, 4, 16, 0xe6ebf2, 0xb4bfcc),
    ];
    let at = |n: i32| (n * size + 8) / 16;
    let mut rows = Vec::new();
    let mut above = vec![0u8; size as usize * 4];
    for y in 0..size {
        let mut row = Vec::new();
        for x in 0..size {
            let mut px = [0f32; 4];
            for (left, top, right, bottom, round, from, to) in shapes {
                let (left, top, right, bottom) = (at(left), at(top), at(right), at(bottom));
                if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
                    continue;
                }
                let radius = (round * size) as f32 / 256.0;
                let dx = (radius - (x - left) as f32 - 0.5).max(radius - (right - x) as f32 + 0.5);
                let dy = (radius - (y - top) as f32 - 0.5).max(radius - (bottom - y) as f32 + 0.5);
                let part = if dx <= 0.0 || dy <= 0.0 { 1.0 } else { (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) };
                let down = (y - top) as f32 / (bottom - top) as f32;
                let color = |shift: i32| {
                    let one = |c: i32| (c >> shift & 0xff) as f32;
                    one(from) + (one(to) - one(from)) * down
                };
                let alpha = part + px[3] * (1.0 - part);
                for (i, shift) in [16, 8, 0].into_iter().enumerate() {
                    px[i] = (color(shift) * part + px[i] * px[3] * (1.0 - part)) / alpha.max(0.001);
                }
                px[3] = alpha;
            }
            row.extend([px[0].round() as u8, px[1].round() as u8, px[2].round() as u8, (px[3] * 255.0).round() as u8]);
        }
        // what changed since the row above is mostly nothing, which packs well
        rows.push(2);
        rows.extend(row.iter().zip(&above).map(|(a, b)| a.wrapping_sub(*b)));
        above = row;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let body = [kind, data].concat();
        out.extend(&body);
        out.extend((!body.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))).to_be_bytes());
    };
    let side = (size as u32).to_be_bytes();
    chunk(b"IHDR", &[&side[..], &side, &[8, 6, 0, 0, 0]].concat());
    chunk(b"IDAT", &squeeze(&rows));
    chunk(b"IEND", &[]);
    out
}

/// Deflate with nothing but "the same as one pixel ago" and the fixed code table. Flat
/// shapes need no more than that.
fn squeeze(data: &[u8]) -> Vec<u8> {
    let (mut bits, mut out) = (Vec::<bool>::new(), vec![0x78, 0x01]);
    let low_first = |bits: &mut Vec<bool>, value: u32, count: u32| bits.extend((0..count).map(|i| value >> i & 1 == 1));
    let high_first = |bits: &mut Vec<bool>, value: u32, count: u32| bits.extend((0..count).rev().map(|i| value >> i & 1 == 1));
    let symbol = |bits: &mut Vec<bool>, s: u32| match s {
        0..=143 => high_first(bits, 0x30 + s, 8),
        144..=255 => high_first(bits, 0x190 + s - 144, 9),
        256..=279 => high_first(bits, s - 256, 7),
        _ => high_first(bits, 0xc0 + s - 280, 8),
    };
    low_first(&mut bits, 0b011, 3);
    let mut i = 0;
    while i < data.len() {
        let same = if i < 4 { 0 } else { (i..data.len()).take(258).take_while(|j| data[*j] == data[*j - 4]).count() as u32 };
        if same < 4 {
            symbol(&mut bits, data[i] as u32);
            i += 1;
            continue;
        }
        match same {
            258 => symbol(&mut bits, 285),
            4..=10 => symbol(&mut bits, 254 + same),
            _ => {
                // every four codes the steps between them double
                let extra = (same - 3).ilog2() - 2;
                symbol(&mut bits, 257 + 4 * extra + ((same - 3) >> extra));
                low_first(&mut bits, (same - 3) & ((1 << extra) - 1), extra);
            }
        }
        high_first(&mut bits, 3, 5);
        i += same as usize;
    }
    symbol(&mut bits, 256);
    out.extend(bits.chunks(8).map(|byte| byte.iter().enumerate().fold(0u8, |out, (i, bit)| out | (*bit as u8) << i)));
    let (a, b) = data.iter().fold((1u32, 0u32), |(a, b), d| { let a = (a + *d as u32) % 65521; (a, (b + a) % 65521) });
    out.extend((b << 16 | a).to_be_bytes());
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
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
</assembly>
"#;
