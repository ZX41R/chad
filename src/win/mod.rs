//! Everything that talks to Windows.

pub mod board;
pub mod caret;
pub mod decode;
pub mod ink;
pub mod keys;
pub mod registry;
pub mod seal;
pub mod takeover;

use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetClassNameW};

/// UTF-16 with a zero at the end.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn class_of(hwnd: HWND) -> String {
    let mut name = [0; 256];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..len.max(0) as usize])
}
