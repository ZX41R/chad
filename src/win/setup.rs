//! Moves in, moves out.
//!
//! Everything chad has is in %LOCALAPPDATA%\chad:
//!
//!   chad.exe
//!   key            wrapped by Windows for this account
//!   deck, pins     one file per card
//!   windows-pins   the pins as Windows had them, untouched
//!   old-*          cards whose key Windows would not open any more

use super::{
    app::{App, CLASS, QUIT, SHOW},
    ask::ask,
    launch, now,
    registry::Hive,
    seal::Safe,
    takeover::{self, Moved, claim, claimed, count, give_back, import, restart_explorer, windows_pins},
    wide,
};
use crate::{
    deck::{Deck, Spot, put},
    notice::Notice,
};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, GetLastError, HWND, NTE_BAD_KEY_STATE, WAIT_OBJECT_0},
    System::{Recovery::*, Threading::*},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

pub fn main() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let Some(home) = env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("chad")) else { return };
    match env::args().nth(1).as_deref() {
        Some("run") => run(&home),
        Some("undo") => undo(&home),
        _ => start(&home),
    }
}

fn run(home: &Path) {
    if !alone("Local\\chad") {
        return;
    }
    unsafe { RegisterApplicationRestart(wide("run").as_ptr(), RESTART_NO_REBOOT) };
    match safe(home).and_then(|vault| App::new(home, vault)) {
        Ok(app) => app.run(),
        Err(e) => tell("CHAD CANNOT OPEN ITS CARDS", &[&e.to_string(), "", "Nothing was deleted. They are in %LOCALAPPDATA%\\chad."]),
    }
}

/// False when another process got here first. Holds on to it until this one ends.
fn alone(name: &str) -> bool {
    unsafe {
        CreateMutexW(null(), 0, wide(name).as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Starts the installed one. True once it is up.
fn bring_up(own: &Path) -> bool {
    if find().is_null() {
        launch(&format!("\"{}\" run", own.display()));
    }
    wait(5, || !find().is_null())
}

/// Somebody opened chad.exe by hand.
fn start(home: &Path) {
    let (Some(pinned), Ok(exe)) = (windows_pins(), env::current_exe()) else { return };
    if !alone("Local\\chad.setup") {
        return;
    }
    let (hive, own) = (Hive::default(), home.join("chad.exe"));
    let first = !claimed(&hive);
    if first && !ask(&welcome(count(&pinned))) {
        return;
    }
    if first {
        if let Err(e) = take_over(home, &exe, &own, &pinned, &hive) {
            tell("THAT DID NOT WORK", &[&e.to_string(), "", "Windows keeps Win+V."]);
            return;
        }
        restart_explorer();
        if !wait(15, has_win_v) {
            let _ = quit();
            give_back(&hive);
            tell("THAT DID NOT WORK", &["Explorer does not let go of Win+V on this Windows.", "", "Everything is back the way it was."]);
            return;
        }
    } else {
        // a running one holds on to its file
        let updated = if exe == own { Ok(()) } else { quit().and_then(|()| put(&own, &fs::read(&exe)?)) };
        let up = bring_up(&own);
        if let Err(e) = updated {
            tell("THE UPDATE DID NOT WORK", &[&e.to_string(), "", "The one you had is still in place."]);
        } else if !up {
            tell("CHAD DOES NOT START", &["Something stops it, maybe the antivirus.", "", "Win+R, chad undo, gives Win+V back to Windows."]);
        }
    }
    poke(SHOW);
}

/// Everything up to the Explorer restart. If any of it fails, Windows is as it was.
fn take_over(home: &Path, exe: &Path, own: &Path, pinned: &Path, hive: &Hive) -> io::Result<()> {
    quit()?;
    move_in(home, exe, pinned)?;
    // it has to run before Windows lets go of anything
    let result = match bring_up(own) {
        false => Err(io::Error::other("chad.exe does not start, maybe the antivirus stops it.")),
        true if claim(hive, own) => return Ok(()),
        true => Err(io::Error::other("The registry did not take the change.")),
    };
    give_back(hive);
    let _ = quit();
    result
}

fn undo(home: &Path) {
    if !alone("Local\\chad.setup") {
        return;
    }
    let hive = Hive::default();
    if !claimed(&hive) {
        return tell("NOTHING TO UNDO", &["Win+V is with Windows already."]);
    }
    let question = Notice {
        title: "WINDOWS GETS WIN+V BACK",
        lines: lines(&[
            "The Windows clipboard history goes back to how it was, pins included.",
            "Explorer restarts once. Folder windows close, running copies stop.",
            "",
            "Your cards stay in %LOCALAPPDATA%\\chad. Delete it when you are done.",
        ]),
        yes: "enter do it",
        no: "esc leave it",
    };
    if ask(&question) {
        let _ = quit();
        give_back(&hive);
        if let Some(Err(e)) = windows_pins().map(|pinned| restore_pins(home, &pinned)) {
            tell("WINDOWS DID NOT GET ITS PINS BACK", &[&e.to_string(), "", "They are in %LOCALAPPDATA%\\chad\\windows-pins."]);
        }
        restart_explorer();
    }
}

fn welcome(found: Moved) -> Notice {
    let pins = |n: usize| if n == 1 { "1 pin".into() } else { format!("{n} pins") };
    let mut text = Vec::new();
    if found.pins > 0 {
        text.push(format!("{} from Windows come over first.", pins(found.pins)));
    }
    if found.lost > 0 {
        text.push(format!("{} cannot be read and stay where they are.", pins(found.lost)));
    }
    text.push("Then the Windows clipboard history goes off.".into());
    text.push("Explorer restarts once. Folder windows close, running copies stop.".into());
    text.push(String::new());
    text.push("Win+R, chad undo, puts it all back.".into());
    Notice { title: "CHAD TAKES OVER WIN+V", lines: text, yes: "enter do it", no: "esc leave it" }
}

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|line| line.to_string()).collect()
}

fn tell(title: &'static str, text: &[&str]) {
    ask(&Notice { title, lines: lines(text), yes: "enter ok", no: "" });
}

fn find() -> HWND {
    unsafe { FindWindowW(wide(CLASS).as_ptr(), null()) }
}

fn poke(message: u32) {
    let hwnd = find();
    if !hwnd.is_null() {
        unsafe { PostMessageW(hwnd, message, 0, 0) };
    }
}

fn has_win_v() -> bool {
    unsafe { GetWindowLongPtrW(find(), GWLP_USERDATA) == 1 }
}

/// Whether it happened in time.
fn wait(seconds: u64, done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > Duration::from_secs(seconds) {
            return false;
        }
        sleep(Duration::from_millis(20));
    }
    true
}

/// Ends a running chad and waits until its file is free.
fn quit() -> io::Result<()> {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(find(), &mut id);
        let process = if id == 0 { null_mut() } else { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) };
        poke(QUIT);
        let gone = process.is_null() || WaitForSingleObject(process, 5000) == WAIT_OBJECT_0;
        if !process.is_null() {
            CloseHandle(process);
        }
        if gone { Ok(()) } else { Err(io::Error::other("The one that is running does not want to end.")) }
    }
}

/// Copies the program and the Windows pins, and reads the pins back from the disk to
/// be sure they made it. Changes nothing outside of `home`.
pub fn move_in(home: &Path, exe: &Path, pinned: &Path) -> io::Result<Moved> {
    fs::create_dir_all(home)?;
    let own = home.join("chad.exe");
    if exe != own {
        // not fs::copy, that would bring along the mark Windows puts on downloads, and
        // then ask about it at every logon
        put(&own, &fs::read(exe)?)?;
    }
    if !takeover::pins(pinned).is_empty() {
        let (copy, new) = (home.join("windows-pins"), home.join("windows-pins.new"));
        copy_folder(pinned, &new)?;
        if copy.exists() {
            fs::rename(&copy, home.join(format!("windows-pins-{}", now())))?;
        }
        fs::rename(&new, &copy)?;
    }

    let vault = safe(home)?;
    let mut deck = Deck::open(home, vault.clone())?;
    let moved = import(pinned, home, &*vault, &mut deck);
    if moved.pins < count(pinned).pins {
        return Err(io::Error::other("Not every pin could be copied. Is the disk full?"));
    }
    let written = Deck::open(home, vault)?;
    let whole = (0..written.pins.len()).all(|i| written.body(Spot::Pin(i)).is_some());
    if written.pins != deck.pins || !whole {
        return Err(io::Error::other("The pins did not arrive in one piece."));
    }
    Ok(moved)
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &to)?;
        } else {
            put(&to, &fs::read(entry.path())?)?;
        }
    }
    Ok(())
}

/// Gives Windows its pins back if it lost them in the meantime.
pub fn restore_pins(home: &Path, pinned: &Path) -> io::Result<()> {
    let copy = home.join("windows-pins");
    if copy.exists() && takeover::pins(pinned).is_empty() {
        copy_folder(&copy, pinned)?;
    }
    Ok(())
}

/// Opens the key. One that Windows will not open for this account any more goes aside
/// together with the cards it is for, nothing gets deleted.
pub fn safe(home: &Path) -> io::Result<Arc<Safe>> {
    let has_key = home.join("key").exists();
    let has_cards = ["deck", "pins"].iter().any(|dir| fs::read_dir(home.join(dir)).is_ok_and(|mut dir| dir.next().is_some()));
    if has_key || !has_cards {
        match Safe::open(home) {
            Ok(safe) => return Ok(Arc::new(safe)),
            // anything else may be over in a minute, and is no reason to put cards away
            Err(e) if !foreign(&e) => return Err(e),
            Err(_) => {}
        }
    }
    let aside = home.join(format!("old-{}", now()));
    fs::create_dir_all(&aside)?;
    for name in ["key", "deck", "pins"] {
        if home.join(name).exists() {
            fs::rename(home.join(name), aside.join(name))?;
        }
    }
    Ok(Arc::new(Safe::open(home)?))
}

/// What Windows says about a key that was wrapped for somebody else, is damaged, or is
/// not a key at all, like the empty file a power cut can leave.
fn foreign(e: &io::Error) -> bool {
    [NTE_BAD_KEY_STATE, ERROR_INVALID_DATA as i32, ERROR_INVALID_PARAMETER as i32].iter().any(|code| e.raw_os_error() == Some(*code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clip::{Body, Head},
        deck::{Deck, Spot, tests::Temp, write},
        win::takeover::tests::{TEXT, pinned, protect, units},
    };
    use std::fs;

    const ID: [&str; 2] = ["{00000000-0000-0000-0000-000000000001}", "{00000000-0000-0000-0000-000000000002}"];

    /// A made up program and two pins, one of them broken if asked for.
    fn windows(t: &Temp, broken: bool) -> (std::path::PathBuf, std::path::PathBuf) {
        let exe = t.0.join("download.exe");
        fs::write(&exe, "MZ program").unwrap();
        let second = if broken { b"junk".to_vec() } else { protect(&units("two")) };
        let root = pinned(t, &[(ID[0], "2026-09-28T10:00:00Z", &[(TEXT, protect(&units("one")))]), (ID[1], "2026-09-29T10:00:00Z", &[(TEXT, second)])]);
        (exe, root)
    }

    fn pins(home: &Path) -> Vec<String> {
        let deck = Deck::open(home, safe(home).unwrap()).unwrap();
        deck.pins.iter().map(|c| c.head.line.clone()).collect()
    }

    #[test]
    fn moving_in_brings_the_program_and_the_pins() {
        let (w, t) = (Temp::new(), Temp::new());
        let ((exe, root), home) = (windows(&w, false), t.0.join("chad"));
        assert_eq!(move_in(&home, &exe, &root).unwrap(), Moved { pins: 2, lost: 0 });
        assert_eq!(fs::read(home.join("chad.exe")).unwrap(), b"MZ program");
        assert_eq!(pins(&home), ["two", "one"]);
        let original = fs::read(root.join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").join(ID[0]).join(TEXT)).unwrap();
        let copy = home.join("windows-pins").join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").join(ID[0]).join(TEXT);
        assert_eq!(fs::read(copy).unwrap(), original);
    }

    #[test]
    fn a_pin_that_cannot_be_read_is_reported_and_its_file_is_kept() {
        let (w, t) = (Temp::new(), Temp::new());
        let (exe, root) = windows(&w, true);
        assert_eq!(move_in(&t.0, &exe, &root).unwrap(), Moved { pins: 1, lost: 1 });
        assert!(t.0.join("windows-pins").join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").join(ID[1]).join(TEXT).exists());
    }

    /// Both pins can be read, but one of them cannot be written.
    #[test]
    fn a_pin_that_does_not_arrive_stops_the_move() {
        let (w, t) = (Temp::new(), Temp::new());
        let (exe, root) = windows(&w, false);
        safe(&t.0).unwrap();
        let in_the_way = t.0.join("deck").join(format!("{:012x}.part", 1_790_589_600_000u64));
        fs::create_dir_all(in_the_way).unwrap();
        assert!(move_in(&t.0, &exe, &root).is_err());
    }

    #[test]
    fn moving_in_twice_changes_nothing() {
        let (w, t) = (Temp::new(), Temp::new());
        let (exe, root) = windows(&w, false);
        move_in(&t.0, &exe, &root).unwrap();
        // the second time it runs from its own folder and Windows has no pins any more
        fs::remove_dir_all(&root).unwrap();
        move_in(&t.0, &t.0.join("chad.exe"), &root).unwrap();
        assert_eq!(pins(&t.0), ["two", "one"]);
        assert_eq!(fs::read(t.0.join("chad.exe")).unwrap(), b"MZ program");
        assert!(t.0.join("windows-pins").join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").exists());
    }

    #[test]
    fn windows_gets_its_pins_back_only_when_they_are_gone() {
        let (w, t) = (Temp::new(), Temp::new());
        let (exe, root) = windows(&w, false);
        move_in(&t.0, &exe, &root).unwrap();
        let file = root.join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").join(ID[0]).join(TEXT);
        fs::write(&file, "changed since").unwrap();
        restore_pins(&t.0, &root).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"changed since");
        fs::remove_dir_all(&root).unwrap();
        restore_pins(&t.0, &root).unwrap();
        assert!(file.exists());
    }

    #[test]
    fn a_key_from_another_account_goes_aside_with_its_cards() {
        let t = Temp::new();
        let first = safe(&t.0).unwrap();
        Deck::open(&t.0, first.clone()).unwrap();
        write(&t.0, &*first, Head::text("mine", "").unwrap(), &Body::default(), 1).unwrap();
        fs::write(t.0.join("key"), "wrapped for somebody else").unwrap();

        let second = safe(&t.0).unwrap();
        let deck = Deck::open(&t.0, second).unwrap();
        assert!(deck.get(Spot::Recent(0)).is_none());
        let aside = fs::read_dir(&t.0).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("old-")).unwrap().path();
        assert_eq!(fs::read(aside.join("key")).unwrap(), b"wrapped for somebody else");
        assert_eq!(fs::read_dir(aside.join("deck")).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_key_with_cards_around_also_sets_them_aside() {
        let t = Temp::new();
        let first = safe(&t.0).unwrap();
        Deck::open(&t.0, first.clone()).unwrap();
        write(&t.0, &*first, Head::text("mine", "").unwrap(), &Body::default(), 1).unwrap();
        fs::remove_file(t.0.join("key")).unwrap();
        safe(&t.0).unwrap();
        assert!(fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("old-")));
    }
}
