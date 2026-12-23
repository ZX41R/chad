//! Reads the clipboard and puts things back on it.

use super::{
    decode::{pixels, to_png},
    source::{Source, Sources},
    theme, wide,
};
use crate::{
    clip::{Body, Format, Head},
    dib::{self, Dib},
    image::thumb,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    fs,
    path::Path,
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HWND, LPARAM, LRESULT, SYSTEMTIME, WPARAM},
    Graphics::Gdi::{CBM_INIT, CreateDIBitmap, DIB_RGB_COLORS, DeleteObject, GetDC, ReleaseDC},
    System::{DataExchange::*, Memory::*, SystemInformation::GetLocalTime},
    UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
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
    /// Says that a file list is to be copied, not moved.
    effect: u32,
    sources: Sources,
    /// The picture that is on the clipboard as promises, until something else is.
    owed: RefCell<Option<Owed>>,
    #[cfg(test)]
    made: std::cell::Cell<u32>,
}

/// A pasted picture. Its shapes are made when a program asks for one, and no sooner.
struct Owed {
    body: Body,
    /// Width, height and pixels, once a shape needed them.
    pixels: Option<(u32, u32, Vec<u8>)>,
    /// The formats that are on the clipboard for real by now.
    made: Vec<u32>,
}

/// Holds the clipboard open and lets go when dropped.
struct Open;

impl Open {
    fn new(hwnd: HWND, tries: u32) -> Option<Open> {
        for wait in 0..tries {
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Some(Open);
            }
            // whoever has it open may be asking for what we promised. Looking at the
            // messages lets the answer through, a plain sleep would keep them waiting.
            let until = Instant::now() + Duration::from_millis(2 + 4 * wait as u64);
            while Instant::now() < until {
                let mut msg = unsafe { std::mem::zeroed() };
                unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
                sleep(Duration::from_millis(1));
            }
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
        put(format, data)
    }
}

/// Needs the clipboard to be open, by whoever.
fn put(format: u32, data: &[u8]) -> bool {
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

/// The oldest shape there is, a bitmap handle. Takes a bitmap out of `dib::plain` and
/// needs the clipboard to be open.
fn hand_over(plain: &[u8]) -> bool {
    let Some(bits) = plain.get(40..) else { return false };
    unsafe {
        let screen = GetDC(null_mut());
        let bitmap = CreateDIBitmap(screen, plain.as_ptr() as _, CBM_INIT as u32, bits.as_ptr() as _, plain.as_ptr() as _, DIB_RGB_COLORS);
        ReleaseDC(null_mut(), screen);
        if bitmap.is_null() {
            return false;
        }
        let taken = !SetClipboardData(BITMAP, bitmap as _).is_null();
        if !taken {
            DeleteObject(bitmap as _);
        }
        taken
    }
}

/// What the window that owns the clipboard gets asked.
unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let board = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Board;
    if let Some(board) = unsafe { board.as_ref() } {
        match msg {
            WM_RENDERFORMAT => board.make(w as u32),
            WM_RENDERALLFORMATS => board.make_all(),
            // somebody else has copied something
            WM_DESTROYCLIPBOARD => _ = board.owed.try_borrow_mut().map(|mut owed| owed.take()),
            _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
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
            effect: format("Preferred DropEffect"),
            sources: Sources::new(theme::size(unsafe { GetDpiForSystem() }).px(16)),
            owed: RefCell::new(None),
            #[cfg(test)]
            made: std::cell::Cell::new(0),
        }
    }

    /// On the heap, where its window finds it for as long as it lives. Only such a one
    /// can keep the promises it makes when a picture is pasted.
    pub fn attached(hwnd: HWND) -> Box<Board> {
        let board = Box::new(Board::new(hwnd));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &raw const *board as isize);
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, owner as *const () as isize);
        }
        board
    }

    /// What is on the clipboard now. Nothing if it is private, ours or not worth keeping.
    /// When nobody owns up to it, it came from the window in `front`.
    pub fn read(&self, front: HWND) -> Option<(Head, Body)> {
        let fetch = |png: bool| {
            let open = Open::new(self.hwnd, 12)?;
            let raw = self.collect(&open, png)?;
            let owner = unsafe { GetClipboardOwner() };
            Some((self.sources.of(if owner.is_null() { front } else { owner }), raw))
        };
        let (from, raw) = fetch(true)?;
        let png = raw.first().is_some_and(|(format, _)| *format == self.png);
        // the clipboard is closed again, the slow part keeps nobody waiting
        match self.build(raw, from) {
            // a PNG nobody can read is no use, then the bitmap has to do
            None if png => fetch(false).and_then(|(from, raw)| self.build(raw, from)),
            built => built,
        }
    }

    /// Asks only for what will be kept. Some programs draw or convert on demand and take their time.
    fn collect(&self, open: &Open, png: bool) -> Option<Vec<(u32, Vec<u8>)>> {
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
            // a PNG says all that the bitmap says in a fraction of the room
            _ if png && has(self.png) => vec![self.png, self.html],
            // the first one listed is what the program really gave, Windows makes up the others
            Some(&DIB_V5) => vec![DIB_V5, self.html],
            Some(_) => vec![DIB, self.html],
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
            f if f == self.png => {
                let (w, h, px) = pixels(data)?;
                picture(data, (w, h), |x, y| dib::shown(&px, w, x, y), &from.name)
            }
            _ => match Dib::parse(data) {
                Some(bitmap) => picture(data, (bitmap.w, bitmap.h), |x, y| bitmap.color(x, y), &from.name),
                None => Head::image((0, 0), data, None, &from.name),
            },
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

    /// False when another program would not let go of the clipboard. A picture goes on
    /// as promises. With `plain` it goes as a file, and so it does into a `folder`, where
    /// nothing but files can be pasted.
    pub fn write(&self, body: Body, plain: bool, folder: bool) -> bool {
        let text = body.get(&Format::Number(TEXT));
        let list = body.get(&Format::Number(FILES)).and_then(paths);
        let only = match (plain, text, &list) {
            (true, Some(text), _) => Some(text.to_vec()),
            (true, None, Some(paths)) => Some(wide(&paths.join("\r\n")).iter().flat_map(|u| u.to_le_bytes()).collect()),
            _ => None,
        };
        let shapes = self.shapes(&body);
        let picture = text.is_none() && list.is_none() && shapes.iter().any(|(_, stored)| body.get(stored).is_some());
        // written before the clipboard is touched, it can take a moment
        let file = match picture && (plain || folder) {
            true => match as_file(&body, &std::env::temp_dir().join("chad")) {
                Some(file) => Some(file),
                None => return false,
            },
            false => None,
        };

        let Some(open) = Open::new(self.hwnd, 12) else { return false };
        unsafe { EmptyClipboard() };
        open.set(self.ours, &[1]);
        if let Some(only) = only {
            return open.set(TEXT, &only);
        }
        if let Some(file) = file {
            open.set(self.effect, &1u32.to_le_bytes());
            return open.set(FILES, &file);
        }
        // promises need the window to be there for them when somebody asks
        let promise = picture && unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } == self as *const Board as isize;
        let mut done = false;
        if promise {
            // every shape a program may want, each one made when it is asked for
            for (format, _) in &shapes {
                unsafe { SetClipboardData(*format, null_mut()) };
            }
            done = true;
        }
        for (format, data) in body.0.iter().filter(|(format, _)| !promise || shapes.iter().all(|(_, shape)| shape != format)) {
            let format = match format {
                Format::Number(n) => *n,
                Format::Name(name) => unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) },
            };
            done |= open.set(format, data);
        }
        if promise {
            *self.owed.borrow_mut() = Some(Owed { body, pixels: None, made: Vec::new() });
        }
        done
    }

    /// The shapes a stored picture goes out in: the clipboard format and what it is
    /// stored as.
    fn shapes(&self, body: &Body) -> Vec<(u32, Format)> {
        let (png, long, short) = ((self.png, Format::Name("PNG".into())), (DIB_V5, Format::Number(DIB_V5)), (DIB, Format::Number(DIB)));
        match body.get(&png.1).is_some() || body.get(&long.1).is_some() {
            // the two on white before the one with alpha: some programs take the first
            // shape they know, and Windows would make the handle from the wrong one
            true => vec![png, short, (BITMAP, Format::Number(BITMAP)), long],
            // a plain bitmap has nothing see-through in it, and Windows makes the long
            // kind from it by itself. A PNG of a big one would take most of a second.
            false => vec![short],
        }
    }

    /// Somebody wants what was promised. The clipboard is open already, by them.
    fn make(&self, format: u32) {
        let Ok(mut owed) = self.owed.try_borrow_mut() else { return };
        let Some(owed) = owed.as_mut() else { return };
        let Some((_, stored)) = self.shapes(&owed.body).into_iter().find(|(shape, _)| *shape == format) else { return };
        if owed.made.contains(&format) {
            return;
        }
        // copied in this very shape, or made from the pixels
        let made = match owed.body.get(&stored) {
            Some(_) => None,
            None => {
                if owed.pixels.is_none() {
                    owed.pixels = pixels_of(&owed.body);
                }
                let Some((w, h, px)) = &owed.pixels else { return };
                match format {
                    DIB | BITMAP => Some(dib::plain(*w, *h, px)),
                    DIB_V5 => Some(dib::with_alpha(*w, *h, px)),
                    _ => to_png(*w, *h, px),
                }
            }
        };
        let data = match (&made, owed.body.get(&stored)) {
            (Some(made), _) => Cow::Borrowed(&made[..]),
            (None, Some(stored)) => Cow::Borrowed(stored),
            (None, None) => return,
        };
        let done = match format {
            BITMAP => hand_over(&data),
            _ => put(format, &data),
        };
        if done {
            owed.made.push(format);
            #[cfg(test)]
            self.made.set(self.made.get() + 1);
        }
    }

    /// Windows asks for everything that is still owed when the owner is about to go.
    /// For this one the owner has to open the clipboard itself.
    fn make_all(&self) {
        let Some(_open) = Open::new(self.hwnd, 12) else { return };
        if unsafe { GetClipboardOwner() } == self.hwnd {
            let owed = self.owed.borrow().as_ref().map(|owed| self.shapes(&owed.body));
            owed.into_iter().flatten().for_each(|(format, _)| self.make(format));
        }
    }

    /// How many formats were made because somebody asked.
    #[cfg(test)]
    pub fn made(&self) -> u32 {
        self.made.get()
    }

    #[cfg(test)]
    pub fn promises(&self) -> bool {
        self.owed.borrow().is_some()
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self as *const Board as isize {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            }
        }
    }
}

/// Width, height and pixels of a stored picture, from the PNG if there is one.
fn pixels_of(body: &Body) -> Option<(u32, u32, Vec<u8>)> {
    if let Some(found) = body.get(&Format::Name("PNG".into())).and_then(pixels) {
        return Some(found);
    }
    let bitmap = Dib::parse([DIB_V5, DIB].iter().find_map(|f| body.get(&Format::Number(*f)))?)?;
    Some((bitmap.w, bitmap.h, bitmap.bgra()))
}

/// Writes the picture into `dir` as a PNG and gives the file list that names it.
fn as_file(body: &Body, dir: &Path) -> Option<Vec<u8>> {
    let png = match body.get(&Format::Name("PNG".into())) {
        Some(png) => Cow::Borrowed(png),
        None => {
            let (w, h, px) = pixels_of(body)?;
            Cow::Owned(to_png(w, h, &px)?)
        }
    };
    fs::create_dir_all(dir).ok()?;
    let mut now: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut now) };
    let name = format!("Picture {}-{:02}-{:02} {:02}.{:02}.{:02}", now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond);
    // two in the same second are two files
    let path = (0..).map(|n| dir.join(if n == 0 { format!("{name}.png") } else { format!("{name} ({n}).png") })).find(|path| !path.exists())?;
    fs::write(&path, &png).ok()?;
    // a header that says where the names start and that they are wide, the name, and a zero more
    let mut list = 20u32.to_le_bytes().to_vec();
    list.extend([0; 12]);
    list.extend(1u32.to_le_bytes());
    list.extend(wide(&path.display().to_string()).iter().flat_map(|u| u.to_le_bytes()));
    list.extend([0, 0]);
    Some(list)
}

/// Takes away the files of pictures that were pasted as a file a day ago or longer.
pub fn sweep(dir: &Path, now: SystemTime) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|file| file.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > Duration::from_secs(86_400)));
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The text of a clip, or its paths one below the other. Stops after a few million letters.
pub fn text_of(body: &Body) -> Option<String> {
    let text = body.get(&Format::Number(TEXT)).map(|t| utf16(&t[..t.len().min(8 << 20)]));
    text.or_else(|| Some(paths(body.get(&Format::Number(FILES))?)?.join("\n")))
}

/// What the list shows of a picture. `color` gives its pixels on white.
pub fn picture(data: &[u8], size: (u32, u32), color: impl Fn(u32, u32) -> u32, from: &str) -> Head {
    let tall = theme::size(unsafe { GetDpiForSystem() }).thumb() as u32;
    Head::image(size, data, Some(thumb(size, color, tall)), from)
}

/// A stored picture, to look at.
pub enum Shown<'a> {
    Bitmap(Dib<'a>),
    Pixels(u32, u32, Vec<u8>),
}

impl Shown<'_> {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Shown::Bitmap(bitmap) => (bitmap.w, bitmap.h),
            Shown::Pixels(w, h, _) => (*w, *h),
        }
    }

    /// Alpha, red, green, blue, on white.
    pub fn color(&self, x: u32, y: u32) -> u32 {
        match self {
            Shown::Bitmap(bitmap) => bitmap.color(x, y),
            Shown::Pixels(w, _, px) => dib::shown(px, *w, x, y),
        }
    }
}

pub fn picture_of(body: &Body) -> Option<Shown<'_>> {
    if let Some((w, h, px)) = body.get(&Format::Name("PNG".into())).and_then(pixels) {
        return Some(Shown::Pixels(w, h, px));
    }
    Dib::parse([DIB, DIB_V5].iter().find_map(|f| body.get(&Format::Number(*f)))?).map(Shown::Bitmap)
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

    /// Red, and half transparent green.
    const TWO: [u8; 8] = [0, 0, 255, 255, 0, 255, 0, 128];

    fn png() -> Vec<u8> {
        crate::win::decode::to_png(2, 1, &TWO).unwrap()
    }

    fn formats(body: &Body) -> Vec<Format> {
        body.0.iter().map(|(format, _)| format.clone()).collect()
    }

    /// The bitmap of a screen is fifteen times its PNG, and says nothing the PNG does not.
    #[test]
    fn a_picture_that_comes_with_a_png_is_kept_as_the_png_alone() {
        let p = Private::new();
        p.copy(&[(DIB_V5, &crate::dib::with_alpha(2, 1, &TWO)), (name("PNG"), &png()), (name("HTML Format"), b"<img src=x>\0")]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, head.pixels, head.thumb.is_some()), (Kind::Image, (2, 1), true));
        assert_eq!(formats(&body), [Format::Name("PNG".into()), Format::Name("HTML Format".into())]);
        assert!(body.get(&Format::Name("PNG".into())).unwrap().starts_with(&png()));
    }

    #[test]
    fn a_picture_without_a_png_is_kept_as_the_bitmap_it_is() {
        let p = Private::new();
        let with_alpha = crate::dib::with_alpha(2, 1, &TWO);
        p.copy(&[(DIB_V5, &with_alpha)]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.pixels, formats(&body)), ((2, 1), vec![Format::Number(DIB_V5)]));
        assert!(body.get(&Format::Number(DIB_V5)).unwrap().starts_with(&with_alpha));
        p.copy(&[(DIB, &crate::dib::plain(2, 1, &TWO))]);
        assert_eq!(formats(&p.read().unwrap().1), [Format::Number(DIB)]);
    }

    #[test]
    fn a_png_and_nothing_else_is_a_picture_too() {
        let p = Private::new();
        p.copy(&[(name("PNG"), &png())]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.kind, head.pixels, formats(&body)), (Kind::Image, (2, 1), vec![Format::Name("PNG".into())]));
    }

    #[test]
    fn a_png_nobody_can_read_leaves_the_bitmap() {
        let p = Private::new();
        p.copy(&[(DIB, &crate::dib::plain(2, 1, &TWO)), (name("PNG"), b"says it is a PNG")]);
        let (head, body) = p.read().unwrap();
        assert_eq!((head.pixels, formats(&body)), ((2, 1), vec![Format::Number(DIB)]));
    }

    fn picture() -> Body {
        Body(vec![(Format::Name("PNG".into()), png()), (Format::Name("HTML Format".into()), b"<img src=x>\0".to_vec())])
    }

    /// PNG for the programs that know it, a bitmap with its alpha, and one on white for
    /// those that would show what is see-through as black.
    #[test]
    fn a_pasted_picture_is_there_in_every_shape_a_program_may_want() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        assert!(board.write(picture(), false, false));
        assert!(p.paste(name("PNG")).unwrap().starts_with(&png()));
        assert!(p.paste(DIB_V5).unwrap().starts_with(&crate::dib::with_alpha(2, 1, &TWO)));
        assert!(p.paste(DIB).unwrap().starts_with(&crate::dib::plain(2, 1, &TWO)));
        assert!(p.paste(name("HTML Format")).unwrap().starts_with(b"<img src=x>"));
    }

    /// Red, green, blue of one pixel of the bitmap handle on the clipboard, which is how
    /// programs asked before there was anything else.
    fn handle_pixel(p: &Private, x: i32) -> Option<[u8; 3]> {
        use windows_sys::Win32::Graphics::Gdi::*;
        unsafe {
            Private::open(p.hwnd);
            let bitmap = GetClipboardData(BITMAP);
            let mut out = None;
            if !bitmap.is_null() {
                let dc = CreateCompatibleDC(null_mut());
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: 2, biHeight: -1, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
                let mut px = [0u8; 8];
                if GetDIBits(dc, bitmap as _, 0, 1, px.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS) == 1 {
                    let at = x as usize * 4;
                    out = Some([px[at + 2], px[at + 1], px[at]]);
                }
                DeleteDC(dc);
            }
            CloseClipboard();
            out
        }
    }

    #[test]
    fn the_oldest_way_of_asking_gets_the_picture_on_white() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        assert_eq!((handle_pixel(&p, 0), handle_pixel(&p, 1)), (Some([255, 0, 0]), Some([127, 255, 127])));
    }

    /// Some programs take the first shape they know. The ones that know no transparency
    /// have to meet the picture on white before the one with alpha.
    #[test]
    fn the_shapes_come_in_an_order_that_suits_old_programs() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        let mut offered = Vec::new();
        unsafe {
            Private::open(p.hwnd);
            while let format @ 1.. = EnumClipboardFormats(offered.last().copied().unwrap_or(0)) {
                offered.push(format);
            }
            CloseClipboard();
        }
        let place = |format: u32| offered.iter().position(|f| *f == format).unwrap();
        assert!(place(name("PNG")) < place(DIB) && place(DIB) < place(BITMAP) && place(BITMAP) < place(DIB_V5), "{offered:?}");
    }

    /// A bitmap that can carry transparency goes out as a PNG too, and on white for the
    /// programs that would show its see-through parts as black.
    #[test]
    fn a_pasted_bitmap_with_alpha_is_there_as_a_png_and_on_white() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        let bitmap = crate::dib::with_alpha(2, 1, &TWO);
        assert!(board.write(Body(vec![(Format::Number(DIB_V5), bitmap.clone())]), false, false));
        assert_eq!(crate::win::decode::pixels(&p.paste(name("PNG")).unwrap()), Some((2, 1, TWO.to_vec())));
        assert!(p.paste(DIB_V5).unwrap().starts_with(&bitmap));
        assert!(p.paste(DIB).unwrap().starts_with(&crate::dib::plain(2, 1, &TWO)));
        assert_eq!(board.made(), 3);
    }

    /// Making a PNG of a big one takes most of a second, and the program that copied it
    /// never offered one.
    #[test]
    fn a_plain_bitmap_goes_back_the_way_it_came_and_nothing_is_added() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        let bitmap = crate::dib::plain(2, 1, &[1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(board.write(Body(vec![(Format::Number(DIB), bitmap.clone())]), false, false));
        assert_eq!(p.paste(name("PNG")), None);
        assert!(p.paste(DIB).unwrap().starts_with(&bitmap));
        // the long kind Windows makes from it by itself
        assert!(p.paste(DIB_V5).is_some());
        assert_eq!(board.made(), 1);
    }

    /// A screen as a bitmap is 33 MB. Nobody should wait for three of them to get one.
    #[test]
    fn nothing_is_made_before_somebody_asks_for_it() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        assert_eq!(board.made(), 0);
        p.paste(DIB);
        assert_eq!(board.made(), 1);
        p.paste(DIB);
        p.paste(name("PNG"));
        assert_eq!(board.made(), 2);
    }

    #[test]
    fn a_new_copy_ends_the_promises() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        assert!(board.promises());
        p.copy(&[(TEXT, &utf16("something else"))]);
        assert!(!board.promises());
    }

    /// Windows asks for everything that is still owed when the owner is about to go.
    #[test]
    fn what_was_promised_is_still_there_when_chad_is_gone() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        unsafe { SendMessageW(p.hwnd, WM_RENDERALLFORMATS, 0, 0) };
        drop(board);
        assert!(p.paste(DIB_V5).is_some() && p.paste(DIB).is_some() && p.paste(name("PNG")).is_some());
    }

    /// chad looks at the clipboard after every change, its own included. A program that
    /// asks for the picture in that moment must not wait until chad gives up.
    #[test]
    fn a_promise_is_kept_while_the_owner_waits_for_the_clipboard() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        board.write(picture(), false, false);
        let (desktop, png, (opened, ready)) = (crate::win::private::desktop(), name("PNG"), std::sync::mpsc::channel());
        let other = std::thread::spawn(move || unsafe {
            crate::win::private::enter(desktop);
            assert!(OpenClipboard(null_mut()) != 0);
            opened.send(()).unwrap();
            let asked = std::time::Instant::now();
            let got = !GetClipboardData(png).is_null();
            CloseClipboard();
            (got, asked.elapsed())
        });
        ready.recv().unwrap();
        let _ = Open::new(p.hwnd, 12);
        // without this the thread above would never get its answer and the test would hang
        while !other.is_finished() {
            let mut msg = unsafe { std::mem::zeroed() };
            unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
            sleep(Duration::from_millis(1));
        }
        let (got, took) = other.join().unwrap();
        assert!(got && took < Duration::from_millis(150), "{got} {took:?}");
    }

    #[test]
    fn files_of_pictures_pasted_as_a_file_go_after_a_day() {
        let t = crate::deck::tests::Temp::new();
        let (old, new) = (t.0.join("old.png"), t.0.join("new.png"));
        fs::write(&old, "x").unwrap();
        fs::write(&new, "x").unwrap();
        let now = SystemTime::now();
        fs::File::options().write(true).open(&old).unwrap().set_modified(now - Duration::from_secs(90_000)).unwrap();
        sweep(&t.0, now);
        assert!(!old.exists() && new.exists());
    }

    /// File Explorer takes files from the clipboard and nothing else.
    #[test]
    fn a_picture_pasted_into_a_folder_goes_as_a_file_without_being_asked() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        assert!(board.write(picture(), false, true));
        let list = paths(&p.paste(FILES).unwrap()).unwrap();
        assert!(list.len() == 1 && list[0].ends_with(".png"), "{list:?}");
        std::fs::remove_file(&list[0]).unwrap();
    }

    #[test]
    fn copied_files_go_into_a_folder_as_the_files_they_are() {
        let p = Private::new();
        let body = Body(vec![(Format::Number(FILES), drop_list(&["C:\\a.txt"]))]);
        assert!(Board::new(p.hwnd).write(body, false, true));
        assert_eq!(paths(&p.paste(FILES).unwrap()).unwrap(), ["C:\\a.txt"]);
    }

    #[test]
    fn a_picture_pasted_the_plain_way_goes_out_as_a_file() {
        let p = Private::new();
        let board = Board::attached(p.hwnd);
        assert!(board.write(picture(), true, false));
        let list = paths(&p.paste(FILES).unwrap()).unwrap();
        assert!(list.len() == 1 && list[0].ends_with(".png"), "{list:?}");
        assert_eq!(crate::win::decode::pixels(&std::fs::read(&list[0]).unwrap()), Some((2, 1, TWO.to_vec())));
        std::fs::remove_file(&list[0]).unwrap();
        // and nothing else that a program could take in its place
        assert!(p.paste(name("PNG")).is_none() && p.paste(DIB).is_none());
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
        assert!(Board::new(p.hwnd).write(body.clone(), false, false));
        assert!(p.read().is_none());
    }

    #[test]
    fn everything_goes_back_the_way_it_came() {
        let p = Private::new();
        let html = b"Version:0.9\r\n<i>x</i>\0".to_vec();
        let rtf = b"{\\rtf1 x}\0".to_vec();
        let body = Body(vec![
            (Format::Number(TEXT), utf16("x")),
            (Format::Name("HTML Format".into()), html.clone()),
            (Format::Name("Rich Text Format".into()), rtf.clone()),
        ]);
        assert!(Board::new(p.hwnd).write(body.clone(), false, false));
        assert!(p.paste(TEXT).unwrap().starts_with(&utf16("x")));
        assert!(p.paste(name("HTML Format")).unwrap().starts_with(&html));
        assert!(p.paste(name("Rich Text Format")).unwrap().starts_with(&rtf));
        assert!(Board::new(p.hwnd).write(body.clone(), true, false));
        assert!(p.paste(TEXT).unwrap().starts_with(&utf16("x")));
        assert_eq!(p.paste(name("HTML Format")), None);
        assert_eq!(p.paste(name("Rich Text Format")), None);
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
        assert!(Board::new(p.hwnd).write(body.clone(), false, false));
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
        assert!(Board::new(p.hwnd).write(body.clone(), false, false));
        assert!(p.paste(15).unwrap().starts_with(&list));
        assert!(Board::new(p.hwnd).write(body.clone(), true, false));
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
