//! Which program a clip is from, by name and by icon.

use super::{path_of, wide};
use crate::image::Image;
use std::{
    cell::RefCell,
    path::Path,
    ptr::null_mut,
    sync::Arc,
};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*, Storage::FileSystem::*, UI::WindowsAndMessaging::*};

#[derive(Clone, Default)]
pub struct Source {
    pub name: String,
    pub icon: Option<Arc<Image>>,
}

/// Remembers the ones it has seen, so that all clips of a program share one icon.
pub struct Sources {
    seen: RefCell<Vec<(String, Source)>>,
    side: i32,
}

impl Sources {
    /// `side` is how big the icons should be.
    pub fn new(side: i32) -> Sources {
        Sources { seen: RefCell::default(), side }
    }

    pub fn of(&self, hwnd: HWND) -> Source {
        self.at(path_of(hwnd))
    }

    pub fn at(&self, path: String) -> Source {
        let mut seen = self.seen.borrow_mut();
        if let Some((_, known)) = seen.iter().find(|s| s.0 == path) {
            return known.clone();
        }
        let source = Source { name: name(&path), icon: icon(&path, self.side).map(Arc::new) };
        seen.truncate(63);
        seen.insert(0, (path, source.clone()));
        source
    }
}

/// What the task manager calls it, or the name of the file.
fn name(path: &str) -> String {
    let file = Path::new(path).file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
    let name = description(path).unwrap_or_default();
    let name = name.trim().trim_end_matches(".exe");
    if name.is_empty() { file } else { name.chars().take(60).collect() }
}

fn description(path: &str) -> Option<String> {
    let path = wide(path);
    unsafe {
        let len = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        let mut info = vec![0u8; len as usize];
        if len == 0 || GetFileVersionInfoW(path.as_ptr(), 0, len, info.as_mut_ptr() as _) == 0 {
            return None;
        }
        let get = |what: &str| {
            let (mut at, mut len) = (null_mut(), 0);
            let found = VerQueryValueW(info.as_ptr() as _, wide(what).as_ptr(), &mut at, &mut len) != 0 && !at.is_null();
            found.then(|| std::slice::from_raw_parts(at as *const u16, len as usize))
        };
        let language = get("\\VarFileInfo\\Translation").filter(|l| l.len() >= 4)?;
        let text = get(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", language[0], language[1]))?;
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').into())
    }
}

fn icon(path: &str, side: i32) -> Option<Image> {
    let (mut icon, mut id) = (null_mut(), 0);
    unsafe {
        let found = PrivateExtractIconsW(wide(path).as_ptr(), 0, side, side, &mut icon, &mut id, 1, 0);
        if found == 0 || found == u32::MAX || icon.is_null() {
            return None;
        }
        let image = pixels(icon, side);
        DestroyIcon(icon);
        image
    }
}

/// Lets Windows draw it on nothing, which leaves the transparency in the top byte.
unsafe fn pixels(icon: HICON, side: i32) -> Option<Image> {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, ..info.bmiHeader };
    let count = (side * side) as usize;
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let before = SelectObject(dc, bitmap);
        let draw = |how| {
            std::ptr::write_bytes(bits as *mut u32, 0, count);
            DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), how);
            GdiFlush();
            std::slice::from_raw_parts(bits as *const u32, count).to_vec()
        };
        let mut px = draw(DI_NORMAL);
        if px.iter().all(|p| p >> 24 == 0) {
            // one from before there was transparency, the mask is black where the icon is
            let mask = draw(DI_MASK);
            px.iter_mut().zip(mask).for_each(|(p, m)| *p = if m & 0xffffff == 0 { *p | 0xff00_0000 } else { 0 });
        }
        SelectObject(dc, before);
        DeleteDC(dc);
        DeleteObject(bitmap);
        px.iter().any(|p| *p != 0).then_some(Image { w: side as u32, h: side as u32, px })
    }
}

/// The name of the program file a window belongs to. For telling who is to blame.
pub fn program(hwnd: HWND) -> String {
    Path::new(&path_of(hwnd)).file_name().map_or(String::new(), |s| s.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPLORER: &str = "C:\\Windows\\explorer.exe";

    #[test]
    fn a_program_has_a_name_people_know() {
        let name = name(EXPLORER);
        // Explorateur in French, Explorador in Spanish
        assert!(name.contains("xplor") && name != "explorer", "{name}");
        assert_eq!(super::name("C:\\no\\such\\Thing.exe"), "Thing");
        assert_eq!(super::name(""), "");
    }

    #[test]
    fn its_icon_comes_with_transparency_at_any_size() {
        for side in [16, 24, 32, 48] {
            let icon = icon(EXPLORER, side).unwrap();
            assert_eq!((icon.w, icon.h), (side as u32, side as u32));
            assert!(icon.px.iter().any(|p| p >> 24 == 0xff) && icon.px.iter().any(|p| p >> 24 == 0), "{side}");
            // colours are already multiplied by the alpha
            assert!(icon.px.iter().all(|p| [0, 8, 16].iter().all(|s| p >> s & 0xff <= p >> 24)), "{side}");
        }
        assert_eq!(icon("C:\\no\\such\\Thing.exe", 16), None);
        assert_eq!(icon("C:\\Windows\\win.ini", 16), None);
    }

    #[test]
    fn all_clips_of_a_program_share_one_icon() {
        let sources = Sources::new(16);
        let (a, b) = (sources.at(EXPLORER.into()), sources.at(EXPLORER.into()));
        assert_eq!(a.name, b.name);
        assert!(Arc::ptr_eq(&a.icon.unwrap(), &b.icon.unwrap()));
        assert_eq!(sources.seen.borrow().len(), 1);
    }
}
