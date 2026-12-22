//! For tests only.

use super::{board::Board, wide};
use crate::clip::{Body, Head};
use std::{ptr::{null, null_mut}, sync::{Mutex, MutexGuard, OnceLock}};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HWND},
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::*,
};

/// A window station of our own has a clipboard of its own. Whatever the person at
/// this machine has copied stays out of it.
pub struct Private {
    pub hwnd: HWND,
    other: HWND,
    _lock: MutexGuard<'static, ()>,
}

impl Private {
    pub fn new() -> Private {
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
            // the test before may have left something
            p.copy(&[]);
            p
        }
    }

    /// Copies like some other program would.
    pub fn copy(&self, formats: &[(u32, &[u8])]) {
        Private::copy_as(self.other, formats);
    }

    /// And like one that has been closed since.
    pub fn copy_and_leave(&self, formats: &[(u32, &[u8])]) {
        unsafe {
            let window = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null());
            Private::copy_as(window, formats);
            DestroyWindow(window);
            assert!(GetClipboardOwner().is_null());
        }
    }

    /// The thread of the test before may still be busy with it for a moment.
    pub fn open(window: HWND) {
        let free = (0..200).any(|_| unsafe { OpenClipboard(window) } != 0 || { std::thread::sleep(std::time::Duration::from_millis(5)); false });
        assert!(free, "the clipboard stays taken");
    }

    fn copy_as(owner: HWND, formats: &[(u32, &[u8])]) {
        unsafe {
            Private::open(owner);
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

    pub fn paste(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            Private::open(self.other);
            let h = GetClipboardData(format);
            let out = (!h.is_null()).then(|| std::slice::from_raw_parts(GlobalLock(h) as *const u8, GlobalSize(h)).to_vec());
            GlobalUnlock(h);
            CloseClipboard();
            out
        }
    }

    pub fn read(&self) -> Option<(Head, Body)> {
        Board::new(self.hwnd).read(null_mut())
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

/// The desktop this thread is on, for a thread it starts.
pub fn desktop() -> usize {
    unsafe { GetThreadDesktop(GetCurrentThreadId()) as usize }
}

pub fn enter(desktop: usize) {
    unsafe { SetThreadDesktop(desktop as _) };
}
