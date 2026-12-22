//! Finds the text cursor of another program without ever waiting for that program.

use crate::place::{Rect, believable};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::{Com::*, Variant::*},
        UI::{Accessibility::AccessibleObjectFromWindow, HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::GUID,
};

const ACCESSIBLE: GUID = GUID::from_u128(0x618736e0_3c3d_11cf_810c_00aa00389b71);

/// Asking a browser means sending it a message, and a hung one never answers. So a
/// helper thread asks, and the panel gives up on it after a few milliseconds.
pub struct Caret {
    ask: Sender<[usize; 2]>,
    answer: Receiver<Option<Rect>>,
    waiting: bool,
}

impl Caret {
    pub fn new() -> Caret {
        let (ask, asked) = channel::<[usize; 2]>();
        let (tell, answer) = channel();
        thread::spawn(move || {
            unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
            for windows in asked {
                let found = windows.into_iter().filter(|w| *w != 0).find_map(|w| unsafe { accessible(w as HWND) });
                if tell.send(found).is_err() {
                    break;
                }
            }
        });
        Caret { ask, answer, waiting: false }
    }

    /// In screen pixels. `dpi` is the one of the screen the window is on.
    pub fn find(&mut self, target: HWND, window: Rect, dpi: u32) -> Option<Rect> {
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of_val(&info) as u32;
        unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(target, null_mut()), &mut info) };
        let classic = unsafe { on_screen(info.hwndCaret, info.rcCaret, dpi) };
        classic.filter(|c| believable(*c, window)).or_else(|| {
            let focus = if info.hwndFocus.is_null() { target } else { info.hwndFocus };
            let page: Vec<u16> = super::wide("Chrome_RenderWidgetHostHWND");
            let inner = unsafe { FindWindowExW(target, null_mut(), page.as_ptr(), null()) };
            self.ask([focus as usize, inner as usize]).filter(|c| believable(*c, window))
        })
    }

    fn ask(&mut self, windows: [usize; 2]) -> Option<Rect> {
        // an answer to an older question may have come in late
        if self.waiting && self.answer.try_recv().is_err() {
            return None;
        }
        self.waiting = self.ask.send(windows).is_ok();
        let found = self.answer.recv_timeout(Duration::from_millis(25)).ok()?;
        self.waiting = false;
        found
    }
}

/// Client pixels to screen pixels. Windows that do not know about scaling count in their own size.
unsafe fn on_screen(hwnd: HWND, rect: RECT, dpi: u32) -> Option<Rect> {
    let mut origin = POINT { x: 0, y: 0 };
    let own = unsafe { GetDpiForWindow(hwnd) };
    if hwnd.is_null() || own == 0 || unsafe { ClientToScreen(hwnd, &mut origin) } == 0 {
        return None;
    }
    let scale = |n: i32| n * dpi as i32 / own as i32;
    Some(Rect {
        left: origin.x + scale(rect.left),
        top: origin.y + scale(rect.top),
        right: origin.x + scale(rect.right),
        bottom: origin.y + scale(rect.bottom),
    })
}

/// What Chrome and everything built on it answer to.
unsafe fn accessible(hwnd: HWND) -> Option<Rect> {
    type Location = unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32, *mut i32, *mut i32, VARIANT) -> i32;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    unsafe {
        let mut object = null_mut();
        if AccessibleObjectFromWindow(hwnd, OBJID_CARET as u32, &ACCESSIBLE, &mut object) != 0 || object.is_null() {
            return None;
        }
        // IAccessible by hand: accLocation is entry 22, Release is entry 2
        let table = *(object as *const *const *const c_void);
        let location: Location = std::mem::transmute(*table.add(22));
        let release: Release = std::mem::transmute(*table.add(2));
        let mut itself: VARIANT = std::mem::zeroed();
        itself.Anonymous.Anonymous.vt = VT_I4;
        let [mut x, mut y, mut w, mut h] = [0; 4];
        let result = location(object, &mut x, &mut y, &mut w, &mut h, itself);
        release(object);
        (result == 0 && h > 0).then_some(Rect { left: x, top: y, right: x + w, bottom: y + h })
    }
}
