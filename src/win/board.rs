//! Reads the clipboard and puts things back on it.

use super::wide;
use crate::{
    clip::{Body, Format, Head},
    dib::Dib,
    dither::{dither, fit},
    view::THUMB,
};
use std::{path::Path, thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GlobalFree, HWND},
    System::{DataExchange::*, Memory::*, Threading::*},
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

const BITMAP: u32 = 2;
const DIB: u32 = 8;
const TEXT: u32 = 13;
const FILES: u32 = 15;
const DIB_V5: u32 = 17;

/// Nothing bigger than this is kept.
const MAX: usize = 256 << 20;

pub struct Board {
    hwnd: HWND,
    html: u32,
    rtf: u32,
    png: u32,
    /// Any data in these means hands off.
    private: [u32; 2],
    /// A zero in this one means the same.
    allowed: u32,
    /// Goes along with everything we write, so it does not come back as a new clip.
    ours: u32,
}

/// Holds the clipboard open and lets go when dropped.
struct Open;

impl Open {
    fn new(hwnd: HWND, tries: u32) -> Option<Open> {
        for wait in 0..tries {
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Some(Open);
            }
            sleep(Duration::from_millis(2 + 4 * wait as u64));
        }
        None
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let handle = GetClipboardData(format);
            let len = if handle.is_null() { 0 } else { GlobalSize(handle) };
            if len == 0 || len > MAX {
                return None;
            }
            let data = GlobalLock(handle) as *const u8;
            if data.is_null() {
                return None;
            }
            let out = std::slice::from_raw_parts(data, len).to_vec();
            GlobalUnlock(handle);
            Some(out)
        }
    }

    fn set(&self, format: u32, data: &[u8]) -> bool {
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
            let to = GlobalLock(handle) as *mut u8;
            if to.is_null() {
                return false;
            }
            to.copy_from_nonoverlapping(data.as_ptr(), data.len());
            GlobalUnlock(handle);
            // the clipboard owns the memory from here on, unless it says no
            let taken = !SetClipboardData(format, handle).is_null();
            if !taken {
                GlobalFree(handle);
            }
            taken
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

impl Board {
    /// `hwnd` becomes the owner of what gets written.
    pub fn new(hwnd: HWND) -> Board {
        let format = |name: &str| unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        Board {
            hwnd,
            html: format("HTML Format"),
            rtf: format("Rich Text Format"),
            png: format("PNG"),
            private: [format("ExcludeClipboardContentFromMonitorProcessing"), format("Clipboard Viewer Ignore")],
            allowed: format("CanIncludeInClipboardHistory"),
            ours: format("chad"),
        }
    }

    /// What is on the clipboard now. Nothing if it is private, ours or not worth keeping.
    pub fn read(&self) -> Option<(Head, Body)> {
        let (from, raw) = {
            let open = Open::new(self.hwnd, 12)?;
            let raw = self.collect(&open)?;
            let owner = unsafe { GetClipboardOwner() };
            (program(if owner.is_null() { unsafe { GetForegroundWindow() } } else { owner }), raw)
        };
        // the clipboard is closed again, the slow part keeps nobody waiting
        self.build(raw, &from)
    }

    /// Asks only for what will be kept. Some programs draw or convert on demand and take their time.
    fn collect(&self, open: &Open) -> Option<Vec<(u32, Vec<u8>)>> {
        let mut offered = Vec::new();
        while let format @ 1.. = unsafe { EnumClipboardFormats(offered.last().copied().unwrap_or(0)) } {
            offered.push(format);
        }
        let has = |format: u32| offered.contains(&format);
        let refused = has(self.allowed) && open.get(self.allowed).is_none_or(|v| v.iter().take(4).all(|b| *b == 0));
        if refused || has(self.ours) || self.private.iter().any(|f| has(*f)) {
            return None;
        }
        let bitmap = offered.iter().find(|f| [BITMAP, DIB, DIB_V5].contains(f));
        let want = match bitmap {
            _ if has(FILES) => vec![FILES, TEXT],
            _ if has(TEXT) => vec![TEXT, self.html, self.rtf],
            // the first one listed is what the program really gave, Windows makes up the others
            Some(&DIB_V5) => vec![DIB_V5, self.png, self.html],
            Some(_) => vec![DIB, self.png, self.html],
            None => return None,
        };
        Some(want.into_iter().filter(|f| has(*f)).filter_map(|f| Some((f, open.get(f)?))).collect())
    }

    fn build(&self, mut raw: Vec<(u32, Vec<u8>)>, from: &str) -> Option<(Head, Body)> {
        for (format, data) in &mut raw {
            // blocks are rounded up, so there can be junk after the end
            let end = match *format {
                TEXT => data.chunks_exact(2).position(|u| u == [0, 0]).map(|i| i * 2 + 2),
                f if f == self.html || f == self.rtf => data.iter().position(|b| *b == 0).map(|i| i + 1),
                _ => None,
            };
            data.truncate(end.unwrap_or(data.len()));
        }
        let (format, data) = raw.first()?;
        let head = match *format {
            TEXT => Head::text(&utf16(data), from)?,
            FILES => Head::files(&paths(data)?, from)?,
            _ => {
                let bitmap = Dib::parse(data);
                let (size, thumb) = bitmap.map_or(Default::default(), |d| {
                    let size = (d.w, d.h);
                    (size, dither(size, |x, y| d.gray(x, y), fit(size, THUMB)))
                });
                Head::image(size, data, thumb, from)
            }
        };
        let name = |format: u32| match format {
            f if f == self.html => Format::Name("HTML Format".into()),
            f if f == self.rtf => Format::Name("Rich Text Format".into()),
            f if f == self.png => Format::Name("PNG".into()),
            f => Format::Number(f),
        };
        Some((head, Body(raw.into_iter().map(|(f, data)| (name(f), data)).collect())))
    }

    /// False when another program would not let go of the clipboard.
    pub fn write(&self, body: &Body, plain: bool) -> bool {
        let text = body.get(&Format::Number(TEXT));
        let list = body.get(&Format::Number(FILES)).and_then(paths);
        let only = match (plain, text, list) {
            (true, Some(text), _) => Some(text.to_vec()),
            (true, None, Some(paths)) => Some(wide(&paths.join("\r\n")).iter().flat_map(|u| u.to_le_bytes()).collect()),
            _ => None,
        };

        let Some(open) = Open::new(self.hwnd, 12) else { return false };
        unsafe { EmptyClipboard() };
        open.set(self.ours, &[1]);
        if let Some(only) = only {
            return open.set(TEXT, &only);
        }
        let mut done = false;
        for (format, data) in &body.0 {
            let format = match format {
                Format::Number(n) => *n,
                Format::Name(name) => unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) },
            };
            done |= open.set(format, data);
        }
        done
    }
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// The paths in a copied file list: a header that says where they start, then one
/// after the other with a zero behind each.
fn paths(bytes: &[u8]) -> Option<Vec<String>> {
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().unwrap()));
    let (start, unicode) = (number(0)? as usize, number(16)?);
    let mut rest = bytes.get(start..)?;
    let mut out = Vec::new();
    while unicode != 0 {
        let path = utf16(rest);
        if path.is_empty() {
            break;
        }
        rest = rest.get((path.encode_utf16().count() + 1) * 2..).unwrap_or(&[]);
        out.push(path);
    }
    (!out.is_empty()).then_some(out)
}

/// The name of the program a window belongs to, lower case and without the .exe.
fn program(hwnd: HWND) -> String {
    let mut path = [0; 1024];
    let (mut len, mut id) = (path.len() as u32, 0);
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut id);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if handle.is_null() || QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) == 0 {
            len = 0;
        }
        if !handle.is_null() {
            CloseHandle(handle);
        }
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    Path::new(&path).file_stem().map_or(String::new(), |s| s.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clip::{Format, Kind}, dib::tests::dib, win::wide};
    use std::{ptr::{null, null_mut}, sync::{Mutex, MutexGuard, OnceLock}};
    use windows_sys::Win32::{
        System::{LibraryLoader::GetModuleHandleW, StationsAndDesktops::*},
        UI::WindowsAndMessaging::*,
    };

    /// A window station of our own has a clipboard of its own. Whatever the person at
    /// this machine has copied stays out of it.
    struct Private {
        hwnd: HWND,
        other: HWND,
        _lock: MutexGuard<'static, ()>,
    }

    impl Private {
        fn new() -> Private {
            static LOCK: Mutex<()> = Mutex::new(());
            static DESKTOP: OnceLock<usize> = OnceLock::new();
            let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let desktop = *DESKTOP.get_or_init(|| {
                    let station = CreateWindowStationW(null(), 0, 0x37f, null());
                    assert!(!station.is_null() && SetProcessWindowStation(station) != 0);
                    CreateDesktopW(wide("test").as_ptr(), null(), null(), 0, 0x1ff, null()) as usize
                });
                assert!(desktop != 0 && SetThreadDesktop(desktop as _) != 0);
                let window = || CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null());
                let p = Private { hwnd: window(), other: window(), _lock: lock };
                assert!(!p.hwnd.is_null() && !p.other.is_null());
                p
            }
        }

        /// Copies like some other program would.
        fn copy(&self, formats: &[(u32, &[u8])]) {
            unsafe {
                assert!(OpenClipboard(self.other) != 0);
                EmptyClipboard();
                for (format, data) in formats {
                    let h = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
                    std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(h) as *mut u8, data.len());
                    GlobalUnlock(h);
                    if SetClipboardData(*format, h).is_null() {
                        GlobalFree(h);
                        panic!("format {format}");
                    }
                }
                CloseClipboard();
            }
        }

        fn paste(&self, format: u32) -> Option<Vec<u8>> {
            unsafe {
                assert!(OpenClipboard(self.other) != 0);
                let h = GetClipboardData(format);
                let out = (!h.is_null()).then(|| std::slice::from_raw_parts(GlobalLock(h) as *const u8, GlobalSize(h)).to_vec());
                GlobalUnlock(h);
                CloseClipboard();
                out
            }
        }

        fn read(&self) -> Option<(Head, Body)> {
            Board::new(self.hwnd).read()
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.hwnd);
                DestroyWindow(self.other);
            }
        }
    }

    const TEXT: u32 = 13;

    fn name(format: &str) -> u32 {
        unsafe { RegisterClipboardFormatW(wide(format).as_ptr()) }
    }

    fn utf16(s: &str) -> Vec<u8> {
        wide(s).iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn drop_list(paths: &[&str]) -> Vec<u8> {
        let mut b = 20u32.to_le_bytes().to_vec();
        b.extend([0; 12]);
        b.extend(1u32.to_le_bytes());
        paths.iter().for_each(|p| b.extend(utf16(p)));
        b.extend([0, 0]);
        b
    }

    #[test]
    fn text_is_read_with_its_formatting() {
        let p = Private::new();
        let html = b"Version:0.9\r\n<b>hi</b>\0";
        p.copy(&[(TEXT, &utf16("hi \u{645}")), (name("HTML Format"), html), (name("Rich Text Format"), b"{\\rtf1 hi}\0"), (name("Some Private Junk"), b"zzz")]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, head.line.as_str()), (Kind::Text, "hi \u{645}"));
        assert_eq!(body.0.len(), 3);
        assert_eq!(body.get(&Format::Number(TEXT)), Some(&utf16("hi \u{645}")[..]));
        assert_eq!(body.get(&Format::Name("HTML Format".into())), Some(&html[..]));
    }

    #[test]
    fn junk_after_the_end_of_the_text_is_cut() {
        let p = Private::new();
        let mut bytes = utf16("short");
        bytes.extend(b"left over memory");
        p.copy(&[(TEXT, &bytes)]);
        assert_eq!(p.read().unwrap().1.get(&Format::Number(TEXT)), Some(&utf16("short")[..]));
    }

    #[test]
    fn half_a_surrogate_pair_does_not_break_anything() {
        let p = Private::new();
        p.copy(&[(TEXT, &[b'a', 0, 0x3d, 0xd8, b'b', 0, 0, 0])]);
        assert_eq!(p.read().unwrap().0.line, "a\u{fffd}b");
    }

    /// Password managers mark what they copy. All three ways have to be respected.
    #[test]
    fn private_clips_are_left_alone() {
        let p = Private::new();
        let secret = utf16("hunter2");
        for (mark, value) in [("ExcludeClipboardContentFromMonitorProcessing", &[1u8, 0, 0, 0][..]), ("CanIncludeInClipboardHistory", &[0; 4]), ("Clipboard Viewer Ignore", &[1])] {
            p.copy(&[(TEXT, &secret), (name(mark), value)]);
            assert!(p.read().is_none(), "{mark}");
        }
        p.copy(&[(TEXT, &secret), (name("CanIncludeInClipboardHistory"), &[1, 0, 0, 0])]);
        assert!(p.read().is_some());
    }

    #[test]
    fn what_we_wrote_ourselves_is_not_a_new_clip() {
        let p = Private::new();
        p.copy(&[(TEXT, &utf16("again"))]);
        let (_, body) = p.read().unwrap();
        assert!(Board::new(p.hwnd).write(&body, false));
        assert!(p.read().is_none());
    }

    #[test]
    fn everything_goes_back_the_way_it_came() {
        let p = Private::new();
        let html = b"Version:0.9\r\n<i>x</i>\0".to_vec();
        let body = Body(vec![(Format::Number(TEXT), utf16("x")), (Format::Name("HTML Format".into()), html.clone())]);
        assert!(Board::new(p.hwnd).write(&body, false));
        assert!(p.paste(TEXT).unwrap().starts_with(&utf16("x")));
        assert!(p.paste(name("HTML Format")).unwrap().starts_with(&html));
        assert!(Board::new(p.hwnd).write(&body, true));
        assert!(p.paste(TEXT).unwrap().starts_with(&utf16("x")));
        assert_eq!(p.paste(name("HTML Format")), None);
    }

    #[test]
    fn a_picture_is_read_once_and_gets_a_thumbnail() {
        let p = Private::new();
        let pixels: Vec<u8> = (0..200 * 100).flat_map(|i| if i % 200 < 100 { [255, 255, 255, 0] } else { [0; 4] }).collect();
        let bitmap = dib(200, 100, 32, 0, 0, &[], &pixels);
        p.copy(&[(8, &bitmap)]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, head.pixels, head.line.as_str()), (Kind::Image, (200, 100), "image 200 x 100"));
        assert_eq!((head.thumb.w, head.thumb.h), (144, 72));
        assert!(head.thumb.get(10, 10) && !head.thumb.get(130, 10));
        assert_eq!(body.0.len(), 1);
        assert!(Board::new(p.hwnd).write(&body, false));
        assert!(p.paste(8).unwrap().starts_with(&bitmap));
    }

    /// Excel offers a picture of every cell it copies. Asking for it makes Excel draw it.
    #[test]
    fn a_picture_next_to_text_is_not_asked_for() {
        let p = Private::new();
        p.copy(&[(8, &dib(1, 1, 32, 0, 0, &[], &[0; 4])), (TEXT, &utf16("42"))]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, body.0.len()), (Kind::Text, 1));
    }

    #[test]
    fn copied_files_are_a_list_of_paths() {
        let p = Private::new();
        let list = drop_list(&["C:\\a\\one.txt", "C:\\a\\\u{645}.txt"]);
        p.copy(&[(15, &list)]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, head.lines, head.line.as_str()), (Kind::Files, 2, "2 files: one.txt, \u{645}.txt"));
        assert!(Board::new(p.hwnd).write(&body, false));
        assert!(p.paste(15).unwrap().starts_with(&list));
        assert!(Board::new(p.hwnd).write(&body, true));
        assert!(p.paste(TEXT).unwrap().starts_with(&utf16("C:\\a\\one.txt\r\nC:\\a\\\u{645}.txt")));
    }

    #[test]
    fn a_broken_file_list_is_ignored() {
        let p = Private::new();
        for bad in [&[][..], &[1, 2, 3], &[255; 24], &20u32.to_le_bytes()] {
            p.copy(&[(15, bad)]);
            assert!(p.read().is_none());
        }
    }

    #[test]
    fn an_empty_clipboard_is_nothing() {
        let p = Private::new();
        p.copy(&[]);
        assert!(p.read().is_none());
        p.copy(&[(TEXT, &utf16("  \r\n"))]);
        assert!(p.read().is_none());
    }
}
