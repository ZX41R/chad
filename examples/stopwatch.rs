//! Times whatever answers Win+V on this PC, chad or the panel Windows ships.
//!
//!     cargo run --release --example stopwatch
//!
//! It presses Win+V eleven times and Esc after each, so keep your hands off the keyboard
//! for half a minute. The first opening counts apart, nobody had used the panel for a
//! while then. Run it before you install chad and again after, and you have both lines
//! of the table in the README.
//!
//! "window" is from the key going down to a new window on the screen. "done" is from the
//! key to the last moment more than a twentieth of that window still differed from how it
//! ended up, so an animation counts for as long as it runs.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    stopwatch::run()
}

#[cfg(windows)]
mod stopwatch {
    use std::{
        mem::{size_of, zeroed},
        ptr::{null, null_mut},
        thread::sleep,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{
                BITMAPINFO, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
                ReleaseDC, SRCCOPY, SelectObject,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, SendInput, VK_ESCAPE, VK_LWIN, VK_V},
            WindowsAndMessaging::{FindWindowExW, GetWindowRect, IsWindowVisible},
        },
    };

    const OPENINGS: usize = 10;

    pub fn run() {
        let before = shown();
        let (mut window, mut done) = (Vec::new(), Vec::new());
        for round in 0..=OPENINGS {
            let pressed = Instant::now();
            press(&[(VK_LWIN, false), (VK_V, false), (VK_V, true), (VK_LWIN, true)]);
            let Some(panel) = wait_for(|| shown().into_iter().find(|w| !before.contains(w) && big(*w)), 4000) else {
                println!("nothing came up in 4 s");
                press(&[(VK_ESCAPE, false), (VK_ESCAPE, true)]);
                sleep(Duration::from_millis(1500));
                continue;
            };
            let up = ms(pressed);
            let still = settled(panel, pressed);
            match round {
                0 => println!("first    window {up:>4.0} ms   done {still:>4.0} ms"),
                _ => (window.push(up), done.push(still)).0,
            }
            press(&[(VK_ESCAPE, false), (VK_ESCAPE, true)]);
            wait_for(|| (!shown().contains(&panel)).then_some(()), 3000);
            sleep(Duration::from_millis(400));
        }
        if window.is_empty() {
            return;
        }
        for times in [&mut window, &mut done] {
            times.sort_by(f64::total_cmp);
        }
        let (w, d) = (&window, &done);
        println!("median   window {:>4.0} ms   done {:>4.0} ms", w[w.len() / 2], d[d.len() / 2]);
        println!("{} openings, window {:.0} to {:.0} ms, done {:.0} to {:.0} ms", w.len(), w[0], w[w.len() - 1], d[0], d[d.len() - 1]);
    }

    fn ms(since: Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1000.0
    }

    fn press(keys: &[(u16, bool)]) {
        let inputs: Vec<INPUT> = keys
            .iter()
            .map(|&(key, up)| {
                let mut input: INPUT = unsafe { zeroed() };
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki.wVk = key;
                input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
                input
            })
            .collect();
        unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    }

    fn wait_for<T>(mut look: impl FnMut() -> Option<T>, ms: u64) -> Option<T> {
        let from = Instant::now();
        loop {
            match look() {
                None if from.elapsed() < Duration::from_millis(ms) => continue,
                found => return found,
            }
        }
    }

    /// Every top window somebody can see. A window Windows keeps cloaked says it's visible too.
    fn shown() -> Vec<usize> {
        let (mut out, mut window): (Vec<usize>, HWND) = (Vec::new(), null_mut());
        loop {
            window = unsafe { FindWindowExW(null_mut(), window, null(), null()) };
            if window.is_null() || out.len() > 5000 {
                return out;
            }
            let mut cloaked = 0u32;
            unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, &raw mut cloaked as _, 4) };
            if unsafe { IsWindowVisible(window) } != 0 && cloaked == 0 {
                out.push(window as usize);
            }
        }
    }

    fn place(window: usize) -> RECT {
        let mut at = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(window as HWND, &mut at) };
        at
    }

    /// A tooltip or a notification isn't the panel.
    fn big(window: usize) -> bool {
        let at = place(window);
        at.right - at.left > 200 && at.bottom - at.top > 200
    }

    /// Copies the window off the screen for two seconds and says when it stopped changing.
    fn settled(window: usize, pressed: Instant) -> f64 {
        let at = place(window);
        let (x, y, w, h) = (at.left + 4, at.top + 4, at.right - at.left - 8, at.bottom - at.top - 8);
        let mut shots: Vec<(f64, Vec<u32>)> = Vec::new();
        unsafe {
            let screen = GetDC(null_mut());
            let (dc, bitmap) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, w, h));
            SelectObject(dc, bitmap);
            let from = Instant::now();
            while from.elapsed() < Duration::from_secs(2) {
                BitBlt(dc, 0, 0, w, h, screen, x, y, SRCCOPY);
                let taken = ms(pressed);
                let mut pixels = vec![0u32; (w * h) as usize];
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = 40;
                (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
                (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
                GetDIBits(dc, bitmap, 0, h as u32, pixels.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
                shots.push((taken, pixels.into_iter().step_by(23).collect()));
            }
            DeleteDC(dc);
            DeleteObject(bitmap);
            ReleaseDC(null_mut(), screen);
        }
        let Some((_, last)) = shots.last().cloned() else { return 0.0 };
        let other = |a: u32, b: u32| (0..3).any(|k| ((a >> (8 * k) & 255) as i32 - (b >> (8 * k) & 255) as i32).abs() > 12);
        let off = |shot: &[u32]| shot.iter().zip(&last).filter(|(a, b)| other(**a, **b)).count() * 20 > last.len();
        let first_still = shots.iter().rposition(|(_, shot)| off(shot)).map_or(0, |i| i + 1);
        shots[first_still.min(shots.len() - 1)].0
    }
}
