//! Reads the clipboard and puts things back on it.

use super::{
    source::{Source, Sources},
    theme, wide,
};
use crate::{
    clip::{Body, Format, Head},
    dib::Dib,
    image::thumb,
};
use std::{thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HWND},
    System::{DataExchange::*, Memory::*},
    UI::HiDpi::GetDpiForSystem,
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
    sources: Sources,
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
            sources: Sources::new(theme::size(unsafe { GetDpiForSystem() }).px(16)),
        }
    }

    /// What is on the clipboard now. Nothing if it is private, ours or not worth keeping.
    /// When nobody owns up to it, it came from the window in `front`.
    pub fn read(&self, front: HWND) -> Option<(Head, Body)> {
        let (from, raw) = {
            let open = Open::new(self.hwnd, 12)?;
            let raw = self.collect(&open)?;
            let owner = unsafe { GetClipboardOwner() };
            (self.sources.of(if owner.is_null() { front } else { owner }), raw)
        };
        // the clipboard is closed again, the slow part keeps nobody waiting
        self.build(raw, from)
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

    fn build(&self, mut raw: Vec<(u32, Vec<u8>)>, from: Source) -> Option<(Head, Body)> {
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
            TEXT => Head::text(&utf16(data), &from.name)?,
            FILES => Head::files(&paths(data)?, &from.name)?,
            _ => picture(data, Dib::parse(data), &from.name),
        };
        let head = Head { icon: from.icon, ..head };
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

/// The text of a clip, or its paths one below the other. Stops after a few million letters.
pub fn text_of(body: &Body) -> Option<String> {
    let text = body.get(&Format::Number(TEXT)).map(|t| utf16(&t[..t.len().min(8 << 20)]));
    text.or_else(|| Some(paths(body.get(&Format::Number(FILES))?)?.join("\n")))
}

/// What the list shows of a picture.
pub fn picture(data: &[u8], picture: Option<Dib>, from: &str) -> Head {
    let size = picture.as_ref().map_or((0, 0), |p| (p.w, p.h));
    let tall = theme::size(unsafe { GetDpiForSystem() }).thumb() as u32;
    Head::image(size, data, picture.map(|p| thumb(size, |x, y| p.color(x, y), tall)), from)
}

pub fn picture_of(body: &Body) -> Option<Dib<'_>> {
    Dib::parse([DIB, DIB_V5].iter().find_map(|f| body.get(&Format::Number(*f)))?)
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
    if unicode == 0 {
        return None;
    }
    let mut rest = bytes.get(start..)?;
    let mut out = Vec::new();
    loop {
        let path = utf16(rest);
        if path.is_empty() {
            break;
        }
        rest = rest.get((path.encode_utf16().count() + 1) * 2..).unwrap_or(&[]);
        out.push(path);
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clip::{Format, Kind}, dib::tests::dib, win::wide};
    use crate::win::private::Private;
    use std::ptr::null_mut;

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

    /// Some programs copy in nobody's name, and some are gone by the time chad looks.
    #[test]
    fn a_clip_nobody_owns_came_from_the_window_in_front() {
        let p = Private::new();
        p.copy_and_leave(&[(TEXT, &utf16("orphan"))]);
        let from = |front| Board::new(p.hwnd).read(front).unwrap().0.from;
        let us = Sources::new(16).of(p.hwnd).name;
        assert!(!us.is_empty());
        assert_eq!(from(p.hwnd), us);
        assert_eq!(from(null_mut()), "");
        // an owner knows better than the window in front
        p.copy(&[(TEXT, &utf16("owned"))]);
        assert_eq!(from(null_mut()), us);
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
        assert_eq!((head.kind, head.pixels, head.line.as_str()), (Kind::Image, (200, 100), "200 x 100"));
        let thumb = head.thumb.unwrap();
        assert_eq!(thumb.w, thumb.h * 2);
        assert_eq!((thumb.px[0], thumb.px[thumb.w as usize - 1]), (0xffff_ffff, 0xff00_0000));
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
