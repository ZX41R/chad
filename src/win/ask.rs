//! Puts a notice on the screen and waits for the answer. A normal window, unlike the panel.

use super::{ink::Ink, wide};
use crate::{canvas::Canvas, notice::Notice, view::Size};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{ReleaseCapture, VK_ESCAPE, VK_RETURN},
        WindowsAndMessaging::*,
    },
};

const CLOSED: u32 = WM_APP;

/// True for yes. Closing the window is a no.
pub fn ask(notice: &Notice) -> bool {
    unsafe {
        let mut mouse = POINT { x: 0, y: 0 };
        GetCursorPos(&mut mouse);
        let monitor = MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        let (mut dpi, mut same) = (96, 0);
        GetMonitorInfoW(monitor, &mut info);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);

        let size = Size::new(dpi);
        let (w, h, work) = (size.w, notice.height(&size), info.rcWork);
        let mut canvas = Canvas::new(w, h);
        notice.draw(&mut canvas, &size);
        let Some(mut ink) = Ink::new(w, h, &size) else { return false };
        ink.draw(&canvas, &[]);

        let (name, instance) = (wide("chad.notice"), GetModuleHandleW(null()));
        let class = WNDCLASSW {
            lpfnWndProc: Some(behave),
            hInstance: instance,
            hIcon: LoadIconW(instance, 1 as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let (x, y) = ((work.left + work.right - w) / 2, (work.top + work.bottom - h) / 2);
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, name.as_ptr(), wide("chad").as_ptr(), WS_POPUP, x, y, w, h, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() {
            return false;
        }
        let square = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &raw const square as _, 4);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg = std::mem::zeroed();
        let answer = loop {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                break false;
            }
            let at = (msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32);
            match msg.message {
                WM_KEYDOWN if msg.wParam == VK_RETURN as usize => break true,
                WM_KEYDOWN if msg.wParam == VK_ESCAPE as usize => break false,
                CLOSED => break false,
                WM_LBUTTONUP => {
                    if let Some(answer) = notice.hit(&size, h, at.0, at.1) {
                        break answer;
                    }
                }
                // anywhere else moves the window
                WM_LBUTTONDOWN if notice.hit(&size, h, at.0, at.1).is_none() => {
                    ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                }
                WM_PAINT if msg.hwnd == hwnd => {
                    let mut paint = std::mem::zeroed();
                    ink.show(BeginPaint(hwnd, &mut paint));
                    EndPaint(hwnd, &paint);
                }
                _ => _ = DispatchMessageW(&msg),
            }
        };
        DestroyWindow(hwnd);
        answer
    }
}

unsafe extern "system" fn behave(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => PostMessageW(hwnd, CLOSED, 0, 0) as LRESULT * 0,
            WM_ERASEBKGND => 1,
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
