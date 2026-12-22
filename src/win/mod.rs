//! Everything that talks to Windows.

pub mod app;
pub mod ask;
pub mod board;
pub mod caret;
pub mod clips;
pub mod decode;
pub mod ink;
pub mod keys;
#[cfg(test)]
pub mod private;
pub mod registry;
pub mod seal;
pub mod setup;
pub mod source;
pub mod takeover;
pub mod theme;

use std::{
    ptr::null,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::SystemTime,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0},
    System::Threading::*,
    UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId},
};

/// UTF-16 with a zero at the end.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn class_of(hwnd: HWND) -> String {
    let mut name = [0; 256];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..len.max(0) as usize])
}

/// The program a window belongs to. Empty if that cannot be told.
pub fn path_of(hwnd: HWND) -> String {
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
    String::from_utf16_lossy(&path[..len as usize])
}

/// A program that was started.
pub struct Started(HANDLE);

impl Started {
    pub fn gone(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Starts a program. Goes through CreateProcess directly, std::process would be 40 KB
/// of the exe.
pub fn launch(line: &str) -> Option<Started> {
    unsafe {
        let mut line = wide(line);
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut started = std::mem::zeroed();
        let ok = CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 0, 0, null(), null(), &start, &mut started) != 0;
        ok.then(|| {
            CloseHandle(started.hThread);
            Started(started.hProcess)
        })
    }
}

static LAST: AtomicU64 = AtomicU64::new(0);

/// Unix milliseconds, never the same twice and never going back. A PC that also runs
/// Linux can wake up an hour off, and a new clip still has to end up on top.
pub fn clock() -> u64 {
    let now = now();
    let last = LAST.fetch_update(Relaxed, Relaxed, |last| Some(now.max(last + 1))).unwrap_or(0);
    now.max(last + 1)
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Tells the clock about the newest card there is.
pub fn clock_after(at: u64) {
    LAST.fetch_max(at, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_only_goes_up() {
        let real = now();
        let times: Vec<u64> = (0..1000).map(|_| clock()).collect();
        assert!(times[0] >= real);
        assert!(times.windows(2).all(|t| t[0] < t[1]));

        let ahead = clock() + 3_600_000;
        clock_after(ahead);
        assert!(clock() > ahead);
    }
}
