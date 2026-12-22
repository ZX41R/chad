//! Moves in, moves out.
//!
//! Everything chad has is in %LOCALAPPDATA%\chad:
//!
//!   chad.exe
//!   chad.old       the one before, until the next start
//!   key            wrapped by Windows for this account
//!   deck, pins     one file per card
//!   windows-pins   the pins as Windows had them, untouched
//!   old-*          cards whose key Windows would not open any more

use super::{
    app::{App, CLASS, QUIT, SHOW},
    ask::{Question, ask},
    launch, now,
    registry::Hive,
    seal::Safe,
    takeover::{self, Moved, claim, claimed, count, give_back, import, list, restart_explorer, windows_pins},
    wide,
};
use crate::{
    deck::{Deck, Spot, put},
};
use std::{
    env, fs,
    io::{self, Write},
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
    let _ = fs::remove_file(home.join("chad.old"));
    unsafe { RegisterApplicationRestart(wide("run").as_ptr(), RESTART_NO_REBOOT) };
    match safe(home).and_then(|vault| App::new(home, vault)) {
        Ok(app) => app.run(),
        Err(e) => tell("chad can't open its clips", &format!("{e}\n\nNothing was deleted. They are in %LOCALAPPDATA%\\chad.")),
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
    if !find().is_null() {
        return true;
    }
    let Some(started) = launch(&format!("\"{}\" run", own.display())) else { return false };
    // the first time an antivirus reads all of it, and on a slow disk that takes a while
    wait(60, || !find().is_null() || started.gone()) && !find().is_null()
}

/// Somebody opened chad.exe by hand.
fn start(home: &Path) {
    let (Some(pinned), Ok(exe)) = (windows_pins(), env::current_exe()) else { return };
    if !alone("Local\\chad.setup") {
        return;
    }
    let (hive, own) = (Hive::default(), home.join("chad.exe"));
    let first = !claimed(&hive);
    if first && !ask(&Question { title: "chad takes over Win+V", text: &welcome(count(&pinned)), yes: "Take over", cancel: true }) {
        return;
    }
    if first {
        if let Err(e) = take_over(home, &exe, &own, &pinned, &hive) {
            tell("That didn't work", &format!("{e}\n\nWindows keeps Win+V."));
            return;
        }
        restart_explorer();
        if !wait(60, has_win_v) {
            let _ = quit();
            give_back(&hive);
            // or it goes on without Win+V until the next logon
            restart_explorer();
            tell("That didn't work", "Something else holds on to Win+V, maybe another clipboard program.\n\nEverything is back the way it was.");
            return;
        }
        calm(|| unsafe { GetForegroundWindow() } as usize, Duration::from_secs(1));
    } else {
        // a running one holds on to its file
        let updated = if exe == own { Ok(()) } else { quit().and_then(|()| replace(&own, &fs::read(&exe)?)) };
        let up = bring_up(&own);
        if updated.is_ok() {
            list(&hive, &own);
        }
        if let Err(e) = updated {
            tell("The update didn't work", &format!("{e}\n\nThe one you had is still in place."));
        } else if !up {
            tell("chad doesn't start", "Something stops it, maybe the antivirus.\n\nTo give Win+V back to Windows, uninstall chad in Settings.");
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
        false => Err(io::Error::other("chad.exe doesn't start, maybe the antivirus stops it.")),
        true if claim(hive, own) => return Ok(()),
        true => Err(io::Error::other("The registry didn't take the change.")),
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
        return tell("Nothing to undo", "Windows has Win+V already.");
    }
    let question = Question {
        title: "Windows gets Win+V back",
        text: "The Windows clipboard history goes back to how it was, pins included.\n\nExplorer restarts once. Folder windows close and running file copies stop.\n\nYour clips stay in %LOCALAPPDATA%\\chad until you delete that folder.",
        yes: "Give it back",
        cancel: true,
    };
    if ask(&question) {
        let _ = quit();
        give_back(&hive);
        if let Some(Err(e)) = windows_pins().map(|pinned| restore_pins(home, &pinned)) {
            tell("Windows didn't get its pins back", &format!("{e}\n\nThey are in %LOCALAPPDATA%\\chad\\windows-pins."));
        }
        restart_explorer();
    }
}

fn welcome(found: Moved) -> String {
    let pins = match found.pins {
        0 => String::new(),
        1 => "Your pin from Windows comes over first. ".into(),
        n => format!("Your {n} pins from Windows come over first. "),
    };
    let lost = match found.lost {
        0 => String::new(),
        n => format!("{n} can't be read and stay where they are. "),
    };
    let then = if found.pins > 0 { "Then the" } else { "The" };
    format!(
        "{pins}{lost}{then} Windows clipboard history goes off.\n\n\
        Explorer restarts once. Folder windows close and running file copies stop.\n\n\
        To go back later, uninstall chad in Settings."
    )
}

fn tell(title: &str, text: &str) {
    ask(&Question { title, text, yes: "OK", cancel: false });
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

/// A new Explorer moves the focus around for a moment, and that would close the panel.
/// Waits until it has been in one place for so long. Nobody in front is no place.
fn calm(front: impl Fn() -> usize, long: Duration) {
    let mut last = (front(), Instant::now());
    wait(10, || {
        let now = front();
        if now != last.0 || now == 0 {
            last = (now, Instant::now());
        }
        last.1.elapsed() >= long
    });
}

/// Whether it happened in time.
fn wait(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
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
        if gone { Ok(()) } else { Err(io::Error::other("The one that is running doesn't want to end.")) }
    }
}

/// Puts a new chad.exe in the place of the old one, which stays until the new one is on
/// the disk in full. Windows can hold on to the file of a program for a while after it
/// has ended. Then it can't be overwritten, only moved: it goes aside, and away with the
/// next start.
fn replace(own: &Path, new: &[u8]) -> io::Result<()> {
    let (part, old) = (own.with_extension("part"), own.with_extension("old"));
    let written = fs::File::create(&part).and_then(|mut file| {
        file.write_all(new)?;
        file.sync_all()
    });
    let swapped = written.and_then(|()| {
        fs::rename(&part, own).or_else(|_| {
            fs::rename(own, &old)?;
            fs::rename(&part, own).inspect_err(|_| _ = fs::rename(&old, own))
        })
    });
    swapped.inspect_err(|_| _ = fs::remove_file(&part))
}

/// Copies the program and the Windows pins, and reads the pins back from the disk to
/// be sure they made it. Changes nothing outside of `home`.
pub fn move_in(home: &Path, exe: &Path, pinned: &Path) -> io::Result<Moved> {
    fs::create_dir_all(home)?;
    let own = home.join("chad.exe");
    if exe != own {
        // not fs::copy, that would bring along the mark Windows puts on downloads, and
        // then ask about it at every logon
        replace(&own, &fs::read(exe)?)?;
    }
    if !takeover::pins(pinned).is_empty() {
        let (copy, new) = (home.join("windows-pins"), home.join("windows-pins.new"));
        // what a move that stopped halfway may have left
        let _ = fs::remove_dir_all(&new);
        copy_folder(pinned, &new)?;
        if same(&copy, &new) {
            fs::remove_dir_all(&new)?;
        } else {
            if copy.exists() {
                fs::rename(&copy, home.join(format!("windows-pins-{}", now())))?;
            }
            fs::rename(&new, &copy)?;
        }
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

/// Whether two folders hold the same files with the same content.
fn same(a: &Path, b: &Path) -> bool {
    let list = |dir: &Path| {
        let (mut files, mut left) = (Vec::new(), vec![PathBuf::new()]);
        while let Some(part) = left.pop() {
            for entry in fs::read_dir(dir.join(&part)).ok()?.flatten() {
                let name = part.join(entry.file_name());
                if entry.file_type().ok()?.is_dir() {
                    left.push(name);
                } else {
                    let content = fs::read(dir.join(&name)).ok()?;
                    files.push((name, content));
                }
            }
        }
        files.sort();
        Some(files)
    };
    matches!((list(a), list(b)), (Some(a), Some(b)) if a == b)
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
    use windows_sys::Win32::{Foundation::FreeLibrary, System::LibraryLoader::*};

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
    fn the_panel_does_not_come_up_while_the_focus_still_moves() {
        let start = Instant::now();
        // moves every 20 ms for a fifth of a second, then stays
        calm(|| (start.elapsed().as_millis() as usize / 20).min(10), Duration::from_millis(100));
        assert!((290..5000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    }

    /// While it moves nobody has it for a moment, and that can take a while.
    #[test]
    fn nobody_in_front_is_not_calm() {
        let start = Instant::now();
        calm(|| (start.elapsed().as_millis() >= 300) as usize, Duration::from_millis(100));
        assert!((390..5000).contains(&start.elapsed().as_millis()), "{:?}", start.elapsed());
    }

    /// Windows holds on to the file of a program for a while after it has ended.
    #[test]
    fn a_program_that_is_still_in_use_can_be_replaced() {
        let t = Temp::new();
        let own = t.0.join("chad.exe");
        fs::copy(env::current_exe().unwrap(), &own).unwrap();
        let image = unsafe { LoadLibraryExW(wide(&own.display().to_string()).as_ptr(), null_mut(), LOAD_LIBRARY_AS_IMAGE_RESOURCE) };
        assert!(!image.is_null());
        let done = replace(&own, b"MZ newer");
        unsafe { FreeLibrary(image) };
        done.unwrap();
        assert_eq!(fs::read(&own).unwrap(), b"MZ newer");
        // the next one finds the leftovers of this one
        replace(&own, b"MZ newest").unwrap();
        assert_eq!(fs::read(&own).unwrap(), b"MZ newest");
    }

    /// Between moving the old one aside and the new one being there, there is no program.
    #[test]
    fn an_update_is_one_step_when_nothing_holds_on_to_the_old_program() {
        let t = Temp::new();
        let own = t.0.join("chad.exe");
        fs::write(&own, "MZ old").unwrap();
        replace(&own, b"MZ newer").unwrap();
        assert_eq!(fs::read(&own).unwrap(), b"MZ newer");
        assert!(!t.0.join("chad.old").exists() && !t.0.join("chad.part").exists());
    }

    #[test]
    fn an_update_that_fails_leaves_the_old_program() {
        let t = Temp::new();
        let own = t.0.join("chad.exe");
        fs::write(&own, "MZ old").unwrap();
        // stands for a full disk
        fs::create_dir(t.0.join("chad.part")).unwrap();
        assert!(replace(&own, b"MZ newer").is_err());
        assert_eq!(fs::read(&own).unwrap(), b"MZ old");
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

    /// Every new attempt left another copy behind.
    #[test]
    fn moving_in_again_keeps_one_copy_of_the_same_windows_pins() {
        let (w, t) = (Temp::new(), Temp::new());
        let (exe, root) = windows(&w, false);
        let copies = || fs::read_dir(&t.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("windows-pins")).count();
        move_in(&t.0, &exe, &root).unwrap();
        move_in(&t.0, &exe, &root).unwrap();
        assert_eq!(copies(), 1);
        // pins that have changed since are another matter, the copy from before stays
        fs::write(root.join("{6E5060FA-167B-439D-8DA4-DD51A7D9D3A9}").join(ID[0]).join(TEXT), protect(&units("changed"))).unwrap();
        move_in(&t.0, &exe, &root).unwrap();
        assert_eq!(copies(), 2);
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
