//! Takes over from the Windows clipboard history, and gives it back.
//!
//! Under HKEY_CURRENT_USER\Software\Microsoft:
//!
//!   Clipboard                                  EnableClipboardHistory = 0
//!   Windows\CurrentVersion\Explorer\Advanced  DisabledHotkeys gets a V
//!   Windows\CurrentVersion\Run                chad
//!   Windows\CurrentVersion\App Paths          chad.exe, so that win+r finds it
//!   Windows\CurrentVersion\Uninstall          chad, so that it is in the settings
//!
//! What was there before is kept in Software\chad until `give_back`.

use super::{board::picture, registry::Hive, wide};
use crate::{
    clip::{Body, Format, Head},
    deck::{Deck, Vault, write},
    dib::Dib,
};
use std::{
    fs,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, channel},
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, LocalFree, WAIT_OBJECT_0},
    Security::Cryptography::{NCRYPT_SILENT_FLAG, NCryptUnprotectSecret},
    System::{RestartManager::*, Threading::*},
    UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
};

const CLIPBOARD: &str = "Software\\Microsoft\\Clipboard";
const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const PATHS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\chad.exe";
const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\chad";
const OURS: &str = "Software\\chad";
const HISTORY: &str = "EnableClipboardHistory";
const HOTKEYS: &str = "DisabledHotkeys";
/// Stands for a value that did not exist.
const ABSENT: u32 = 2;

/// As long as it is in the settings it can be uninstalled, even when the old values are lost.
pub fn claimed(hive: &Hive) -> bool {
    hive.number(OURS, "saved").is_some() || hive.text(UNINSTALL, "UninstallString").is_some()
}

/// Turns the Windows history off, frees Win+V and starts chad at logon.
pub fn claim(hive: &Hive, exe: &Path) -> bool {
    let hotkeys = hive.text(ADVANCED, HOTKEYS);
    if !claimed(hive) {
        hive.set_number(OURS, HISTORY, hive.number(CLIPBOARD, HISTORY).unwrap_or(ABSENT));
        if let Some(old) = &hotkeys {
            hive.set_text(OURS, HOTKEYS, old);
        }
        hive.set_number(OURS, "saved", 1);
    }
    let hotkeys = hotkeys.unwrap_or_default();
    let free = has_v(&hotkeys) || hive.set_text(ADVANCED, HOTKEYS, &format!("{hotkeys}V"));
    let run = hive.set_text(RUN, "chad", &format!("\"{}\" run", exe.display()));
    list(hive, exe);
    free && run && hive.set_number(CLIPBOARD, HISTORY, 0)
}

/// Puts chad where Windows looks for programs, and this version of it.
pub fn list(hive: &Hive, exe: &Path) {
    let (file, home) = (exe.display().to_string(), exe.parent().map_or(String::new(), |dir| dir.display().to_string()));
    hive.set_text(PATHS, "", &file);
    for (name, value) in [("DisplayName", "chad"), ("DisplayVersion", env!("CARGO_PKG_VERSION")), ("DisplayIcon", &file), ("InstallLocation", &home), ("UninstallString", &format!("\"{file}\" undo"))] {
        hive.set_text(UNINSTALL, name, value);
    }
    for button in ["NoModify", "NoRepair"] {
        hive.set_number(UNINSTALL, button, 1);
    }
    // in KB, Settings shows it next to the name
    if let Ok(on_disk) = fs::metadata(exe) {
        hive.set_number(UNINSTALL, "EstimatedSize", on_disk.len().div_ceil(1024) as u32);
    }
}

/// Puts everything back the way `claim` found it.
pub fn give_back(hive: &Hive) {
    let ours = claimed(hive);
    hive.delete(RUN, "chad");
    hive.delete_key(PATHS);
    hive.delete_key(UNINSTALL);
    if !ours {
        return;
    }
    match hive.number(OURS, HISTORY) {
        Some(ABSENT) | None => hive.delete(CLIPBOARD, HISTORY),
        Some(old) => _ = hive.set_number(CLIPBOARD, HISTORY, old),
    }
    let old = hive.text(OURS, HOTKEYS);
    if !old.as_deref().is_some_and(has_v) {
        // somebody may have added letters of their own since
        let left = hive.text(ADVANCED, HOTKEYS).unwrap_or_default().replace(['V', 'v'], "");
        match (left.is_empty(), old) {
            (true, None) => hive.delete(ADVANCED, HOTKEYS),
            _ => _ = hive.set_text(ADVANCED, HOTKEYS, &left),
        }
    }
    hive.delete_key(OURS);
}

fn has_v(hotkeys: &str) -> bool {
    hotkeys.contains(['V', 'v'])
}

#[derive(Debug, PartialEq, Default, Clone, Copy)]
pub struct Moved {
    pub pins: usize,
    /// Pins that could not be read.
    pub lost: usize,
}

/// Where Windows keeps its pins.
pub fn windows_pins() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft\\Windows\\Clipboard\\Pinned"))
}

/// Reads the pins without keeping them.
pub fn count(pinned: &Path) -> Moved {
    let (read, lost): (Vec<_>, Vec<_>) = pins(pinned).into_iter().partition(|p| read_pin(p).is_some());
    Moved { pins: read.len(), lost: lost.len() }
}

/// The folder of every pin.
pub fn pins(pinned: &Path) -> Vec<PathBuf> {
    folders(pinned).iter().flat_map(|set| folders(set)).collect()
}

/// Copies the pins of the Windows history into the deck, newest on F1.
pub fn import(pinned: &Path, dir: &Path, vault: &dyn Vault, deck: &mut Deck) -> Moved {
    let mut items = Vec::new();
    for set in folders(pinned) {
        let list = fs::read_to_string(set.join("metadata.json")).unwrap_or_default();
        for item in folders(&set) {
            let id = item.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let folder_time = || fs::metadata(&item).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
            items.push((timestamp(&list, &id).or_else(folder_time).unwrap_or(0), item));
        }
    }
    items.sort_unstable_by_key(|(at, _): &(u64, PathBuf)| !at);

    let mut moved = Moved::default();
    for (at, item) in items {
        // Windows only keeps the second, and no two pins may have the same time
        let at = (at..).find(|at| deck.pins.iter().all(|c| c.at != *at)).unwrap_or(at);
        let done = read_pin(&item).is_some_and(|(head, body)| {
            deck.pins.iter().any(|c| c.head.same_as(&head)) || write(dir, vault, head, &body, at).and_then(|card| deck.adopt(card)).is_ok()
        });
        *(if done { &mut moved.pins } else { &mut moved.lost }) += 1;
    }
    moved
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

/// One pin is a folder with a file per format. The file names are base64.
fn read_pin(item: &Path) -> Option<(Head, Body)> {
    let about = fs::read_to_string(item.join("metadata.json")).unwrap_or_default();
    // builds before the encryption wrote them as they are
    let open = about.split_whitespace().collect::<String>().contains("\"isEncrypted\":false");
    let get = |name: &str| {
        let file = fs::read(item.join(name)).ok()?;
        unprotect(&file).or(open.then_some(file))
    };
    let text = |name: &str| Some(utf16(&get(name)?));

    let html = text("SFRNTCBGb3JtYXQ=").map(|s| (Format::Name("HTML Format".into()), terminated(&s)));
    if let Some(plain) = text("VGV4dA==") {
        let rtf = text("UmljaCBUZXh0IEZvcm1hdA==").map(|s| (Format::Name("Rich Text Format".into()), terminated(&s)));
        let bytes = wide(&plain).iter().flat_map(|u| u.to_le_bytes()).collect();
        return Some((Head::text(&plain, "")?, Body([Some((Format::Number(13), bytes)), html, rtf].into_iter().flatten().collect())));
    }

    // DeviceIndependentBitmapV5, DeviceIndependentBitmap, and Bitmap which is a whole image file
    let bitmap = [("RGV2aWNlSW5kZXBlbmRlbnRCaXRtYXBWNQ==", 17), ("RGV2aWNlSW5kZXBlbmRlbnRCaXRtYXA=", 8)];
    let found = bitmap.into_iter().find_map(|(name, format)| Some((format, get(name)?)));
    let (format, data) = found.or_else(|| Some((8, super::decode::to_dib(&get("Qml0bWFw")?)?)))?;
    let bitmap = Dib::parse(&data)?;
    let head = picture(&data, (bitmap.w, bitmap.h), |x, y| bitmap.color(x, y), "");
    Some((head, Body([Some((Format::Number(format), data)), html].into_iter().flatten().collect())))
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').into()
}

fn terminated(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}

fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut len) = (null_mut(), 0);
    unsafe {
        let status = NCryptUnprotectSecret(null_mut(), NCRYPT_SILENT_FLAG, data.as_ptr(), data.len() as u32, null(), null_mut(), &mut out, &mut len);
        if status != 0 || out.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out, len as usize).to_vec();
        LocalFree(out as _);
        Some(bytes)
    }
}

/// Looks up `"{id}": { "timestamp": "2026-09-28T10:00:00Z"` without a JSON parser.
fn timestamp(list: &str, id: &str) -> Option<u64> {
    let rest = list.split_once(&format!("\"{id}\""))?.1.split_once("\"timestamp\"")?.1;
    let time = rest.split('"').nth(1)?;
    let part = |range: std::ops::Range<usize>| time.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
    // days since 1970, with the year starting in march so the leap day comes last
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 719_469;
    let seconds = days * 86_400 + part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?;
    u64::try_from(seconds * 1000).ok()
}

/// Whether an Explorer that was asked to close has had its time. `asked` is how long ago
/// that was, `bare` for how long there has been no desktop.
fn overdue(asked: Duration, bare: Option<Duration>) -> bool {
    asked > Duration::from_secs(10) || bare.is_some_and(|bare| bare > Duration::from_secs(3))
}

/// The process behind the desktop, 0 if there is none.
fn shell() -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut id) };
    id
}

/// Restart Manager, on a thread of its own: it can take half a minute to give up on an
/// Explorer that hangs. Sends whether it has started a new one.
fn ask_to_close(id: u32, started: FILETIME, ended: Arc<AtomicBool>) -> Receiver<bool> {
    let (tell, restarted) = channel();
    thread::spawn(move || unsafe {
        let mut back = false;
        let (mut session, mut key) = (0, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
        if RmStartSession(&mut session, 0, key.as_mut_ptr()) == 0 {
            let shell = RM_UNIQUE_PROCESS { dwProcessId: id, ProcessStartTime: started };
            RmRegisterResources(session, 0, null(), 1, &shell, 0, null());
            // it looks for what to shut down when asked for the list
            let (mut needed, mut listed, mut reasons) = (0, 0, 0);
            RmGetList(session, &mut needed, &mut listed, null_mut(), &mut reasons);
            if needed > 0 && RmShutdown(session, 0, None) == 0 && !ended.load(Relaxed) {
                back = RmRestart(session, 0, None) == 0;
            }
            RmEndSession(session);
        }
        let _ = tell.send(back);
    });
    restarted
}

/// Explorer reads DisabledHotkeys when it starts. Asks it to close the way an installer
/// does, which lets it bring its folder windows back, and ends it if it does not go: one
/// that takes its taskbar down and then hangs would leave nobody a desktop. True once
/// there is a new one.
pub fn restart_explorer() -> bool {
    let (old, mut patience) = (shell(), 1);
    unsafe {
        let process = if old == 0 { null_mut() } else { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, old) };
        if !process.is_null() {
            let mut times = [std::mem::zeroed::<FILETIME>(); 4];
            let [start, exit, kernel, user] = &mut times;
            GetProcessTimes(process, start, exit, kernel, user);
            let ended = Arc::new(AtomicBool::new(false));
            let restarted = ask_to_close(old, times[0], ended.clone());

            let (asked, mut bare, mut left) = (Instant::now(), None::<Instant>, true);
            while WaitForSingleObject(process, 100) != WAIT_OBJECT_0 {
                bare = if GetShellWindow().is_null() { bare.or(Some(Instant::now())) } else { None };
                if overdue(asked.elapsed(), bare.map(|since| since.elapsed())) {
                    ended.store(true, Relaxed);
                    TerminateProcess(process, 1);
                    WaitForSingleObject(process, 5000);
                    left = false;
                    break;
                }
            }
            CloseHandle(process);
            // Restart Manager brings back one that left by itself, Windows one that was ended
            let back = restarted.recv_timeout(Duration::from_secs(if left { 15 } else { 2 })).unwrap_or(false);
            patience = if back { 30 } else { 10 };
        }
    }
    // nobody gets left without a taskbar. One that is on its way gets time, a second one
    // would only open a folder window.
    let waiting = Instant::now();
    while shell() == 0 {
        if waiting.elapsed() > Duration::from_secs(patience) {
            super::launch("explorer.exe");
            let launched = Instant::now();
            while shell() == 0 && launched.elapsed() < Duration::from_secs(30) {
                thread::sleep(Duration::from_millis(100));
            }
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let now = shell();
    now != 0 && now != old
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        clip::{Format, Kind},
        deck::{Spot, tests::{Temp, Toy, open}},
        dib::tests::dib,
        win::wide,
    };
    use std::{fs, path::PathBuf, ptr::{null, null_mut}};
    use windows_sys::Win32::Security::Cryptography::*;

    const CLIPBOARD: &str = "Software\\Microsoft\\Clipboard";
    const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

    struct Scratch(Hive);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let s = Scratch(Hive { root: format!("Software\\chad-test-{}-{name}\\", std::process::id()) });
            s.0.set_number(CLIPBOARD, "Something", 1);
            s
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let root = std::mem::take(&mut self.0.root);
            assert!(root.starts_with("Software\\chad-test-"));
            self.0.delete_key(root.trim_end_matches('\\'));
        }
    }

    /// An Explorer that takes its taskbar down and then hangs leaves nobody a desktop.
    #[test]
    fn an_explorer_that_does_not_go_gets_ten_seconds_and_three_without_its_desktop() {
        let s = Duration::from_secs;
        assert!(!overdue(s(2), None) && !overdue(s(9), None) && overdue(s(11), None));
        assert!(!overdue(s(5), Some(s(2))) && overdue(s(5), Some(s(4))));
    }

    #[test]
    fn claiming_turns_history_off_frees_the_key_and_starts_at_logon() {
        let s = Scratch::new("claim");
        s.0.set_number(CLIPBOARD, "EnableClipboardHistory", 1);
        assert!(claim(&s.0, Path::new("C:\\x y\\chad.exe")));
        assert_eq!(s.0.number(CLIPBOARD, "EnableClipboardHistory"), Some(0));
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys").as_deref(), Some("V"));
        assert_eq!(s.0.text(RUN, "chad").as_deref(), Some("\"C:\\x y\\chad.exe\" run"));
        // for win+r, chad undo
        assert_eq!(s.0.text(PATHS, "").as_deref(), Some("C:\\x y\\chad.exe"));
    }

    /// That is where people look when they want to get rid of something.
    #[test]
    fn it_can_be_uninstalled_in_the_settings() {
        let s = Scratch::new("uninstall");
        let entry = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\chad";
        assert!(claim(&s.0, Path::new("C:\\x y\\chad.exe")));
        assert_eq!(s.0.text(entry, "DisplayName").as_deref(), Some("chad"));
        assert_eq!(s.0.text(entry, "UninstallString").as_deref(), Some("\"C:\\x y\\chad.exe\" undo"));
        assert_eq!(s.0.text(entry, "DisplayIcon").as_deref(), Some("C:\\x y\\chad.exe"));
        assert_eq!(s.0.text(entry, "DisplayVersion").as_deref(), Some(env!("CARGO_PKG_VERSION")));
        // or there would be buttons that do nothing
        assert_eq!((s.0.number(entry, "NoModify"), s.0.number(entry, "NoRepair")), (Some(1), Some(1)));
        give_back(&s.0);
        assert_eq!(s.0.text(entry, "DisplayName"), None);
    }

    #[test]
    fn the_settings_show_where_it_is_and_how_big() {
        let (s, t) = (Scratch::new("size"), Temp::new());
        let exe = t.0.join("chad.exe");
        fs::write(&exe, vec![0u8; 3000]).unwrap();
        claim(&s.0, &exe);
        let entry = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\chad";
        // in KB, and a part of one counts
        assert_eq!(s.0.number(entry, "EstimatedSize"), Some(3));
        assert_eq!(s.0.text(entry, "InstallLocation"), Some(t.0.display().to_string()));
    }

    #[test]
    fn the_settings_show_the_new_version_after_an_update() {
        let s = Scratch::new("update");
        let entry = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\chad";
        claim(&s.0, Path::new("C:\\chad.exe"));
        s.0.set_text(entry, "DisplayVersion", "0.0.1");
        list(&s.0, Path::new("C:\\chad.exe"));
        assert_eq!(s.0.text(entry, "DisplayVersion").as_deref(), Some(env!("CARGO_PKG_VERSION")));
    }

    /// Something that cleans up the registry may take that key away.
    #[test]
    fn it_can_be_uninstalled_even_when_the_old_values_are_lost() {
        let s = Scratch::new("cleaned");
        s.0.set_number(CLIPBOARD, "EnableClipboardHistory", 1);
        claim(&s.0, Path::new("C:\\chad.exe"));
        s.0.delete_key("Software\\chad");
        assert!(claimed(&s.0));
        // and an update must not take our values for the old ones
        claim(&s.0, Path::new("C:\\chad.exe"));
        give_back(&s.0);
        assert_eq!(s.0.number(CLIPBOARD, "EnableClipboardHistory"), None);
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys"), None);
        assert!(!claimed(&s.0));
    }

    #[test]
    fn giving_back_leaves_no_trace() {
        let s = Scratch::new("back");
        s.0.set_number(CLIPBOARD, "EnableClipboardHistory", 1);
        claim(&s.0, Path::new("C:\\chad.exe"));
        // running the installer again must not mistake our own values for the old ones
        claim(&s.0, Path::new("C:\\chad.exe"));
        give_back(&s.0);
        assert_eq!(s.0.number(CLIPBOARD, "EnableClipboardHistory"), Some(1));
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys"), None);
        assert_eq!(s.0.text(RUN, "chad"), None);
        assert_eq!(s.0.number("Software\\chad", "saved"), None);
        assert_eq!(s.0.text(PATHS, ""), None);
    }

    #[test]
    fn values_that_were_not_there_are_removed_again() {
        let s = Scratch::new("absent");
        claim(&s.0, Path::new("C:\\chad.exe"));
        give_back(&s.0);
        assert_eq!(s.0.number(CLIPBOARD, "EnableClipboardHistory"), None);
    }

    #[test]
    fn hotkeys_somebody_else_turned_off_stay_off() {
        let s = Scratch::new("others");
        s.0.set_text(ADVANCED, "DisabledHotkeys", "SX");
        claim(&s.0, Path::new("C:\\chad.exe"));
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys").as_deref(), Some("SXV"));
        s.0.set_text(ADVANCED, "DisabledHotkeys", "SXVQ");
        give_back(&s.0);
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys").as_deref(), Some("SXQ"));

        let s = Scratch::new("already");
        s.0.set_text(ADVANCED, "DisabledHotkeys", "v");
        claim(&s.0, Path::new("C:\\chad.exe"));
        give_back(&s.0);
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys").as_deref(), Some("v"));
    }

    #[test]
    fn giving_back_without_having_claimed_changes_nothing() {
        let s = Scratch::new("never");
        s.0.set_number(CLIPBOARD, "EnableClipboardHistory", 1);
        s.0.set_text(ADVANCED, "DisabledHotkeys", "V");
        give_back(&s.0);
        assert_eq!(s.0.number(CLIPBOARD, "EnableClipboardHistory"), Some(1));
        assert_eq!(s.0.text(ADVANCED, "DisabledHotkeys").as_deref(), Some("V"));
    }

    /// Protects bytes exactly like the clipboard service does.
    pub fn protect(data: &[u8]) -> Vec<u8> {
        unsafe {
            let (mut how, mut out, mut len) = (null_mut(), null_mut(), 0);
            assert_eq!(NCryptCreateProtectionDescriptor(wide("LOCAL=user").as_ptr(), 0, &mut how), 0);
            assert_eq!(NCryptProtectSecret(how, 0, data.as_ptr(), data.len() as u32, null(), null_mut(), &mut out, &mut len), 0);
            std::slice::from_raw_parts(out, len as usize).to_vec()
        }
    }

    pub fn units(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    /// Id, timestamp, then file name and content of each format.
    type Pin<'a> = (&'a str, &'a str, &'a [(&'a str, Vec<u8>)]);

    /// Lays out a Pinned folder.
    pub fn pinned(t: &Temp, items: &[Pin]) -> PathBuf {
        let root = t.0.join("Pinned");
        let set = root.join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}");
        let mut list = Vec::new();
        for (id, time, formats) in items {
            let dir = set.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("metadata.json"), "{\"formatMetadata\":{}}").unwrap();
            for (name, data) in *formats {
                fs::write(dir.join(name), data).unwrap();
            }
            list.push(format!("\"{id}\":{{\"timestamp\":\"{time}\",\"source\":\"Local\"}}"));
        }
        fs::create_dir_all(&set).unwrap();
        fs::write(set.join("metadata.json"), format!("{{\"items\":{{{}}}}}", list.join(","))).unwrap();
        root
    }

    pub const TEXT: &str = "VGV4dA==";
    const HTML: &str = "SFRNTCBGb3JtYXQ=";
    const DIB: &str = "RGV2aWNlSW5kZXBlbmRlbnRCaXRtYXA=";
    const ID: [&str; 3] = ["{00000000-0000-0000-0000-000000000001}", "{00000000-0000-0000-0000-000000000002}", "{00000000-0000-0000-0000-000000000003}"];

    #[test]
    fn pins_move_over_newest_first_with_their_formatting() {
        let (t, w) = (Temp::new(), Temp::new());
        let root = pinned(&w, &[
            (ID[0], "2026-09-28T10:00:00Z", &[(TEXT, protect(&units("older"))), (HTML, protect(&units("Version:1.0 \u{e9}")))]),
            (ID[1], "2026-12-22T08:30:01Z", &[(TEXT, protect(&units("newer")))]),
        ]);
        let mut deck = open(&t);
        assert_eq!(import(&root, &t.0, &Toy, &mut deck), Moved { pins: 2, lost: 0 });
        assert_eq!(deck.pins.iter().map(|c| (c.slot, c.head.line.as_str(), c.at)).collect::<Vec<_>>(), [(1, "newer", 1_797_928_201_000), (2, "older", 1_790_589_600_000)]);
        let body = deck.body(Spot::Pin(1)).unwrap();
        assert_eq!(body.get(&Format::Number(13)), Some(&[units("older"), vec![0, 0]].concat()[..]));
        assert_eq!(body.get(&Format::Name("HTML Format".into())), Some("Version:1.0 \u{e9}\0".as_bytes()));
        assert!(deck.recent.is_empty());
    }

    #[test]
    fn pinned_pictures_come_along() {
        let (t, w) = (Temp::new(), Temp::new());
        let bitmap = dib(2, 1, 32, 0, 0, &[], &[255; 8]);
        let root = pinned(&w, &[(ID[0], "2026-09-28T10:00:00Z", &[(DIB, protect(&bitmap))])]);
        let mut deck = open(&t);
        assert_eq!(import(&root, &t.0, &Toy, &mut deck).pins, 1);
        assert_eq!((deck.pins[0].head.kind, deck.pins[0].head.pixels), (Kind::Image, (2, 1)));
        assert_eq!(deck.body(Spot::Pin(0)).unwrap().get(&Format::Number(8)), Some(&bitmap[..]));
    }

    #[test]
    fn a_pin_that_cannot_be_read_is_counted_and_the_rest_still_move() {
        let (t, w) = (Temp::new(), Temp::new());
        let root = pinned(&w, &[
            (ID[0], "2026-09-28T10:00:00Z", &[(TEXT, b"not protected by anybody".to_vec())]),
            (ID[1], "garbage", &[(TEXT, protect(&units("fine")))]),
            (ID[2], "2026-09-28T10:00:00Z", &[]),
        ]);
        let mut deck = open(&t);
        assert_eq!(import(&root, &t.0, &Toy, &mut deck), Moved { pins: 1, lost: 2 });
        assert_eq!(deck.pins[0].head.line, "fine");
    }

    /// Windows only keeps the second. With the same time they would get the same name, and
    /// moving one would overwrite the other.
    #[test]
    fn two_pins_from_the_same_second_stay_two() {
        let (t, w) = (Temp::new(), Temp::new());
        let time = "2026-09-28T10:00:00Z";
        let root = pinned(&w, &[(ID[0], time, &[(TEXT, protect(&units("one")))]), (ID[1], time, &[(TEXT, protect(&units("two")))])]);
        let mut deck = open(&t);
        assert_eq!(import(&root, &t.0, &Toy, &mut deck).pins, 2);
        assert_ne!(deck.pins[0].at, deck.pins[1].at);
        deck.swap(0, 1).unwrap();
        assert_eq!(open(&t).pins, deck.pins);
    }

    #[test]
    fn importing_twice_does_not_double_the_pins() {
        let (t, w) = (Temp::new(), Temp::new());
        let root = pinned(&w, &[(ID[0], "2026-09-28T10:00:00Z", &[(TEXT, protect(&units("once")))])]);
        let mut deck = open(&t);
        import(&root, &t.0, &Toy, &mut deck);
        assert_eq!(import(&root, &t.0, &Toy, &mut deck), Moved { pins: 1, lost: 0 });
        assert_eq!((deck.pins.len(), deck.recent.len()), (1, 0));
    }

    #[test]
    fn no_pins_at_all_is_fine() {
        let t = Temp::new();
        let mut deck = open(&t);
        assert_eq!(import(&t.0.join("nope"), &t.0, &Toy, &mut deck), Moved::default());
    }
}
