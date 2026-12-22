//! Keys while the panel is up. The panel never takes the focus, so it registers the
//! keys it needs as hotkeys when it opens and gives them back when it closes.
//! There is no keyboard hook, nothing here ever sees a key while the panel is closed.

use super::class_of;
use crate::panel::Key;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::*,
};

/// Hotkey number of Win+V.
pub const WIN_V: i32 = 1;
const FIRST: i32 = 100;

/// Works once Explorer has let go of it.
pub fn take_win_v(hwnd: HWND) -> bool {
    unsafe { RegisterHotKey(hwnd, WIN_V, MOD_WIN | MOD_NOREPEAT, VK_V as u32) != 0 }
}

/// The keys the panel has taken. Dropping it gives them back.
pub struct Grab {
    hwnd: HWND,
    keys: Vec<(i32, u16)>,
}

impl Grab {
    /// Nothing yet.
    pub fn new(hwnd: HWND) -> Grab {
        Grab { hwnd, keys: Vec::new() }
    }

    /// About 160 calls, which can take 10 ms on a PC that was idle.
    pub fn take(&mut self, layout: HKL) {
        let repeats = |vk: u16| matches!(vk, VK_BACK | VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT);
        for (id, (mods, vk)) in (FIRST..).zip(wanted(layout)) {
            let mods = mods | if repeats(vk) || types(vk) { 0 } else { MOD_NOREPEAT };
            // one that is already taken by another program is simply not there
            if unsafe { RegisterHotKey(self.hwnd, id, mods, vk as u32) } != 0 {
                self.keys.push((id, vk));
            }
        }
    }

    /// Gives back everything but this key, which is still held down and would
    /// otherwise start repeating into the program underneath.
    pub fn keep_only(&mut self, vk: u16) {
        self.keys.retain(|(id, key)| {
            if *key != vk {
                unsafe { UnregisterHotKey(self.hwnd, *id) };
            }
            *key == vk
        });
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        for (id, _) in &self.keys {
            unsafe { UnregisterHotKey(self.hwnd, *id) };
        }
    }
}

fn wanted(layout: HKL) -> Vec<(HOT_KEY_MODIFIERS, u16)> {
    let plain = [VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_PRIOR, VK_NEXT, VK_HOME, VK_END, VK_RETURN, VK_ESCAPE, VK_TAB, VK_BACK, VK_DELETE];
    let shifted = [VK_UP, VK_DOWN, VK_RETURN, VK_DELETE, VK_BACK];
    let mut out: Vec<_> = plain.map(|vk| (0, vk)).into();
    out.extend((VK_F1..=VK_F10).map(|vk| (0, vk)));
    out.extend(shifted.map(|vk| (MOD_SHIFT, vk)));
    for vk in (0..=255).filter(|vk| types(*vk)) {
        out.extend([(0, vk), (MOD_SHIFT, vk)]);
        // AltGr counts as ctrl and alt
        if typed(MOD_CONTROL | MOD_ALT, vk, layout).is_some() {
            out.push((MOD_CONTROL | MOD_ALT, vk));
        }
    }
    out
}

/// Keys that type something: digits, letters, the number pad and punctuation.
fn types(vk: u16) -> bool {
    matches!(vk, VK_SPACE | VK_0..=VK_9 | VK_A..=VK_Z | VK_NUMPAD0..=VK_DIVIDE | VK_OEM_1..=VK_OEM_3 | VK_OEM_4..=VK_OEM_8 | VK_OEM_102)
}

/// What a hotkey message means to the panel.
pub fn read(mods: HOT_KEY_MODIFIERS, vk: u16, layout: HKL) -> Option<Key> {
    let shift = mods & MOD_SHIFT != 0;
    let pick = |plain: Key, shifted: Key| Some(if shift { shifted } else { plain });
    match vk {
        VK_UP => pick(Key::Up, Key::ShiftUp),
        VK_DOWN => pick(Key::Down, Key::ShiftDown),
        VK_RETURN => pick(Key::Enter, Key::ShiftEnter),
        VK_DELETE => pick(Key::Delete, Key::ShiftDelete),
        VK_LEFT => Some(Key::Left),
        VK_RIGHT => Some(Key::Right),
        VK_PRIOR => Some(Key::PageUp),
        VK_NEXT => Some(Key::PageDown),
        VK_HOME => Some(Key::Home),
        VK_END => Some(Key::End),
        VK_ESCAPE => Some(Key::Esc),
        VK_TAB => Some(Key::Tab),
        VK_BACK => Some(Key::Back),
        VK_F1..=VK_F10 => Some(Key::Function((vk - VK_F1) as u32 + 1)),
        _ => {
            let c = typed(mods, vk, layout)?;
            Some(Key::Char(c, latin(vk, shift).unwrap_or(c)))
        }
    }
}

fn typed(mods: HOT_KEY_MODIFIERS, vk: u16, layout: HKL) -> Option<char> {
    let mut state = [0u8; 256];
    for (bit, vk) in [(MOD_SHIFT, VK_SHIFT), (MOD_CONTROL, VK_CONTROL), (MOD_ALT, VK_MENU)] {
        state[vk as usize] = if mods & bit != 0 { 0x80 } else { 0 };
    }
    let mut out = [0u16; 8];
    // 4 leaves the keyboard state alone, or a dead key would stick to the next letter
    let n = unsafe {
        let scan = MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(vk as u32, scan, state.as_ptr(), out.as_mut_ptr(), out.len() as i32, 4, layout)
    };
    // below zero is a dead key, which comes back as the accent itself
    let n = (n.unsigned_abs() as usize).min(out.len());
    String::from_utf16_lossy(&out[..n]).chars().next().filter(|c| !c.is_control())
}

/// The same key on a US keyboard.
fn latin(vk: u16, shift: bool) -> Option<char> {
    let (plain, shifted) = match vk {
        VK_A..=VK_Z => (vk as u8 + 32, vk as u8),
        VK_0..=VK_9 => (vk as u8, b")!@#$%^&*("[(vk - VK_0) as usize]),
        VK_NUMPAD0..=VK_NUMPAD9 => [(vk - VK_NUMPAD0) as u8 + b'0'; 2].into(),
        VK_OEM_1 => (b';', b':'),
        VK_OEM_PLUS => (b'=', b'+'),
        VK_OEM_COMMA => (b',', b'<'),
        VK_OEM_MINUS => (b'-', b'_'),
        VK_OEM_PERIOD => (b'.', b'>'),
        VK_OEM_2 => (b'/', b'?'),
        VK_OEM_3 => (b'`', b'~'),
        VK_OEM_4 => (b'[', b'{'),
        VK_OEM_5 => (b'\\', b'|'),
        VK_OEM_6 => (b']', b'}'),
        VK_OEM_7 => (b'\'', b'"'),
        _ => return None,
    };
    Some(if shift { shifted } else { plain } as char)
}

pub fn down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

pub fn win_down() -> bool {
    down(VK_LWIN) || down(VK_RWIN)
}

/// Presses ctrl+v. These two terminals want shift+insert.
pub fn paste_into(target: HWND) {
    let terminal = ["mintty", "PuTTY"].contains(&class_of(target).as_str());
    let (hold, tap) = if terminal { (VK_SHIFT, VK_INSERT) } else { (VK_CONTROL, VK_V) };

    // whatever is still held down would turn it into some other shortcut
    let held = [VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN];
    let mut keys: Vec<INPUT> = held.into_iter().filter(|vk| down(*vk)).map(|vk| press(vk, true)).collect();
    keys.extend([press(hold, false), press(tap, false), press(tap, true), press(hold, true)]);
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}

fn press(vk: u16, up: bool) -> INPUT {
    let extended = matches!(vk, VK_INSERT | VK_RCONTROL | VK_RMENU | VK_LWIN | VK_RWIN);
    let flags = if up { KEYEVENTF_KEYUP } else { 0 } | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let scan = unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, null_mut()) } as u16;
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout this thread started with. Good enough for keys every Latin layout shares.
    fn layout() -> HKL {
        unsafe { GetKeyboardLayout(0) }
    }

    #[test]
    fn a_letter_types_itself_and_shift_makes_it_big() {
        assert_eq!(latin(VK_G, false), Some('g'));
        assert_eq!(latin(VK_G, true), Some('G'));
        assert_eq!((latin(VK_OEM_2, false), latin(VK_OEM_2, true)), (Some('/'), Some('?')));
        assert_eq!((latin(VK_1, true), latin(VK_NUMPAD7, true)), (Some('!'), Some('7')));
    }

    #[test]
    fn shift_changes_what_a_key_does() {
        assert_eq!(read(0, VK_RETURN, layout()), Some(Key::Enter));
        assert_eq!(read(MOD_SHIFT, VK_RETURN, layout()), Some(Key::ShiftEnter));
        assert_eq!(read(MOD_SHIFT, VK_DELETE, layout()), Some(Key::ShiftDelete));
        assert_eq!(read(0, VK_F10, layout()), Some(Key::Function(10)));
        assert_eq!(read(0, VK_SPACE, layout()), Some(Key::Char(' ', ' ')));
    }

    #[test]
    fn asks_for_each_key_once() {
        let mut keys = wanted(layout());
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n);
        assert!(keys.iter().all(|(mods, _)| mods & MOD_WIN == 0));
    }
}
