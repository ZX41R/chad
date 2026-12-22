//! Values under HKEY_CURRENT_USER. Nothing here needs admin rights.

use super::wide;
use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::*;

/// `root` goes in front of every path. Empty for the real thing, tests use a corner of their own.
#[derive(Clone, Default)]
pub struct Hive {
    pub root: String,
}

impl Hive {
    fn path(&self, key: &str) -> Vec<u16> {
        wide(&format!("{}{key}", self.root))
    }

    pub fn text(&self, key: &str, name: &str) -> Option<String> {
        let mut out = [0u16; 1024];
        let mut len = size_of_val(&out) as u32;
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, self.path(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), out.as_mut_ptr() as _, &mut len) };
        (status == 0).then(|| String::from_utf16_lossy(&out[..(len as usize / 2).saturating_sub(1)]))
    }

    pub fn number(&self, key: &str, name: &str) -> Option<u32> {
        let mut out = 0u32;
        let mut len = 4;
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, self.path(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_DWORD, null_mut(), &raw mut out as _, &mut len) };
        (status == 0).then_some(out)
    }

    pub fn set_text(&self, key: &str, name: &str, value: &str) -> bool {
        let value = wide(value);
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, self.path(key).as_ptr(), wide(name).as_ptr(), REG_SZ, value.as_ptr() as _, value.len() as u32 * 2) == 0 }
    }

    pub fn set_number(&self, key: &str, name: &str, value: u32) -> bool {
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, self.path(key).as_ptr(), wide(name).as_ptr(), REG_DWORD, &raw const value as _, 4) == 0 }
    }

    pub fn delete(&self, key: &str, name: &str) {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, self.path(key).as_ptr(), wide(name).as_ptr()) };
    }

    pub fn delete_key(&self, key: &str) {
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, self.path(key).as_ptr()) };
    }
}
