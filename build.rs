//! Packs the icon and the version info into the exe, the way rc.exe would.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=art/chad.ico");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res = Path::new(&env::var("OUT_DIR").unwrap()).join("chad.res");
        fs::write(&res, resources()).unwrap();
        println!("cargo::rustc-link-arg-bins={}", res.display());
    }
}

/// Icon, version and manifest, the way rc.exe would write them.
fn resources() -> Vec<u8> {
    let mut out = resource(0, 0, &[]);
    // The .ico is a list of sizes followed by one PNG for each. In an exe every PNG is a
    // resource of its own, and the list names them by number instead of by where they start.
    let ico = fs::read("art/chad.ico").unwrap();
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = &ico[6 + 16 * i..][..16];
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let start = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
        group.extend(&entry[..12]);
        group.extend(words(&[i as u16 + 1]));
        out.extend(resource(3, i as u16 + 1, &ico[start..][..len]));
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
