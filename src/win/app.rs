//! The panel on the screen, and everything that happens to it.
//!
//! It never takes the focus. What was typed into before stays in front, which is also
//! where the paste goes.

use super::{
    caret::Caret,
    clips::{Clips, Job, News},
    clock,
    ink::{Fonts, Ink},
    keys::{self, Grab, WIN_V, down, win_down},
    now,
    registry::Hive,
    theme::{self, theme},
    wide,
};
use crate::{
    deck::{Deck, Spot, Vault},
    panel::{Act, Key, Panel},
    place::{Rect, beside, place},
    view::{self, Hit, Inside, Page, Size, Theme, View},
};
use std::{
    io,
    path::Path,
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::{LibraryLoader::{GetModuleHandleW, GetProcAddress}, SystemInformation::GetTickCount, Threading::*},
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, Input::*, WindowsAndMessaging::*},
};

/// Window class, also how a second chad finds the first.
pub const CLASS: &str = "chad";
pub const SHOW: u32 = WM_APP + 1;
pub const QUIT: u32 = WM_APP + 2;
const NEWS: u32 = WM_APP + 3;
const TICK: usize = 1;
const NO_WIN_V: usize = 2;

pub struct App {
    hwnd: HWND,
    deck: Deck,
    clips: Clips,
    caret: Caret,
    /// For the size the panel had last.
    fonts: Option<(Size, Fonts)>,
    /// Whether Win+V is ours.
    win_v: bool,
    /// The Explorer it was free under, until that one has lasted another second.
    under: Option<u32>,
    /// For as long as it is not surely ours.
    shell: Shell,
    /// The cards are still on their way from the disk.
    loading: bool,
    /// While the panel is up.
    up: Option<Up>,
    /// The key that closed it, until it is let go.
    held: Option<(Grab, u16, Instant)>,
}

struct Up {
    /// Where the paste goes.
    target: HWND,
    /// It runs as admin and would never get the keys.
    admin: bool,
    layout: HKL,
    grab: Grab,
    size: Size,
    theme: Theme,
    anchor: Anchor,
    panel: Panel,
    page: Page,
    ink: Ink,
    /// Whether the window is on the screen yet.
    shown: bool,
    inside: Inside,
    /// Which card that is the inside of.
    inside_of: u64,
    mouse: (i32, i32),
    /// What is under it.
    hot: Option<Hit>,
    tip_due: Option<Instant>,
    tip: Option<Tip>,
    /// Remember the card's timestamp in case another clip takes its place.
    pressed: Option<(Hit, Option<u64>)>,
    wheel: i32,
    /// Since when the panel can be seen. This one and the next are in `GetTickCount` time,
    /// like the messages.
    since: u32,
    /// When Win was last seen down, for as long as it has been since Win+V.
    riding: Option<u32>,
    /// V was tapped again in the meantime.
    walked: bool,
    v_down: bool,
}

/// The Explorer behind the desktop, and since when it has been there.
#[derive(Default)]
struct Shell {
    process: u32,
    since: Option<Instant>,
}

impl Shell {
    /// True once the same one has been there for three seconds. By then it has all the
    /// keys it wants.
    fn settled(&mut self, process: u32, now: Instant) -> bool {
        if process != self.process || self.since.is_none() {
            *self = Shell { process, since: Some(now) };
        }
        process != 0 && self.since.is_some_and(|since| now - since >= Duration::from_secs(3))
    }
}

/// What to do about Win+V once a second, for as long as it is not surely ours.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Step {
    Wait,
    Take,
    Keep,
    LetGo,
}

impl Shell {
    /// `under` is the Explorer that Win+V was free under a second ago, if it was. One
    /// that is gone since had only let go of its keys on the way out.
    fn step(&mut self, process: u32, now: Instant, under: Option<u32>) -> Step {
        match under {
            Some(under) if under == process => Step::Keep,
            Some(_) => {
                *self = Shell::default();
                Step::LetGo
            }
            None if self.settled(process, now) => Step::Take,
            None => Step::Wait,
        }
    }
}

/// The process behind the desktop, 0 if there is none.
fn explorer() -> u32 {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut process) };
    process
}

/// Whether Win is still down from the press that opened the panel. When that took a
/// while nobody can tell, it could have been let go and pressed again.
fn still_held(down: bool, pressed: Option<u32>, shown: u32) -> bool {
    down && pressed.is_some_and(|at| shown.wrapping_sub(at) < 100)
}

/// Nobody has seen the panel yet who presses Win+V this soon after it came up.
const UNSEEN: i32 = 150;

/// What the panel belongs to on the screen. It can get taller while it is up.
struct Anchor {
    caret: Option<Rect>,
    window: Rect,
    work: Rect,
    /// The window is in a layer above ours.
    covered: bool,
}

struct Tip(HWND);

impl Drop for Tip {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

impl Tip {
    fn position(panel: Rect, work: Rect, y: i32, w: i32, h: i32, gap: i32) -> Option<(i32, i32)> {
        let x = panel.right + gap;
        let y = (y - h / 2).clamp(work.top, (work.bottom - h).max(work.top));
        if x + w <= work.right {
            return Some((x, y));
        }
        let left = panel.left - gap - w;
        if left >= work.left {
            return Some((left, y));
        }
        let x = (panel.right - w).max(work.left);
        if panel.bottom + gap + h <= work.bottom {
            return Some((x, panel.bottom + gap));
        }
        (panel.top - gap - h >= work.top).then_some((x, panel.top - gap - h))
    }

    fn show(owner: HWND, up: &Up, fonts: &Fonts) -> Option<Self> {
        use crate::view::{Face, Item, Side};
        let Some(Hit::Plain(spot)) = up.hot else { return None };
        let button = up.page.rows.iter().find(|r| r.spot == spot)?.plain?;
        let label = "Paste as plain text";
        let (size, theme) = (&up.size, up.theme);
        let (w, h) = (fonts.width(Face::Small, label) + size.px(18), size.px(26));
        let (left, top) = up.anchor.place(size, up.ink.h);
        let panel = Rect::new(left, top, size.w, up.ink.h);
        let (x, y) = Self::position(panel, up.anchor.work, top + button.top + button.h() / 2, w, h, size.px(6))?;
        let mut ink = Ink::new(w, h)?;
        let edge = size.px(1);
        let at = Rect::new(edge, edge, w - 2 * edge, h - 2 * edge);
        ink.draw(&[
            Item::Fill(Rect::new(0, 0, w, h), theme.line),
            Item::Fill(at, theme.back),
            Item::Text { at, face: Face::Small, color: theme.ink, side: Side::Middle, text: label.into() },
        ], fonts);
        // A separate click-through window keeps the preview and the paste target intact.
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let hwnd = unsafe { CreateWindowExW(style, wide("STATIC").as_ptr(), wide(label).as_ptr(), WS_POPUP,
            x, y, w, h, owner, null_mut(), GetModuleHandleW(null()), null()) };
        if hwnd.is_null() { return None }
        let tip = Tip(hwnd);
        if !ink.popup(hwnd, x, y) { return None }
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Some(tip)
    }
}

impl Anchor {
    fn gap(size: &Size) -> i32 {
        size.px(8)
    }

    /// How tall the panel can be.
    fn room(&self, size: &Size) -> i32 {
        let tall = self.work.h();
        let free = |c: Rect| (self.work.bottom - c.bottom).max(c.top - self.work.top) - 2 * Anchor::gap(size);
        self.caret.map_or(tall * 4 / 5, free).max(tall / 2)
    }

    fn place(&self, size: &Size, h: i32) -> (i32, i32) {
        match self.covered {
            true => beside(self.window, self.work, (size.w, h)),
            false => place(self.caret, self.window, self.work, (size.w, h), Anchor::gap(size)),
        }
    }
}

impl App {
    pub fn new(dir: &Path, vault: Arc<dyn Vault>) -> io::Result<App> {
        let mut deck = Deck::new(dir, vault.clone())?;
        let hwnd = window()?;
        let clips = Clips::start(hwnd, NEWS, dir, vault);
        deck.helper = Some(clips.helper());
        let mut app = App { hwnd, deck, clips, caret: Caret::new(), fonts: None, win_v: false, under: None, shell: Shell::default(), loading: true, up: None, held: None };
        app.take_win_v(explorer());
        unsafe { SetTimer(hwnd, NO_WIN_V, 1000, None) };
        Ok(app)
    }

    fn take_win_v(&mut self, explorer: u32) {
        self.win_v = keys::take_win_v(self.hwnd);
        self.under = self.win_v.then_some(explorer);
    }

    /// Once a second until Win+V is surely ours. If Explorer still wants it, it has to get
    /// it now, and not at the next logon, when it comes first anyway and nobody would know why.
    fn without_win_v(&mut self) {
        let explorer = explorer();
        match self.shell.step(explorer, Instant::now(), self.under) {
            Step::Wait => {}
            Step::Take => self.take_win_v(explorer),
            Step::LetGo => {
                unsafe { UnregisterHotKey(self.hwnd, WIN_V) };
                (self.win_v, self.under) = (false, None);
            }
            Step::Keep => unsafe {
                self.under = None;
                KillTimer(self.hwnd, NO_WIN_V);
                // for setup, which runs in another process and has to know
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 1);
            },
        }
    }

    /// Until somebody posts QUIT.
    pub fn run(mut self) {
        unsafe {
            let mut msg = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if !self.handle(&msg) {
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    /// True when the message was for the panel and is done with.
    pub fn handle(&mut self, msg: &MSG) -> bool {
        let (w, l) = (msg.wParam, msg.lParam);
        let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
        match msg.message {
            _ if msg.hwnd != self.hwnd => return false,
            WM_HOTKEY => self.hotkey(w as i32, l as u32 & 0xffff, (l >> 16) as u16, msg.time),
            WM_TIMER if w == NO_WIN_V => self.without_win_v(),
            WM_TIMER => self.tick(),
            WM_PAINT => self.paint(),
            WM_MOUSEMOVE => self.hover(x, y, (msg.pt.x, msg.pt.y)),
            WM_MOUSELEAVE => self.hover(-1, -1, (msg.pt.x, msg.pt.y)),
            WM_LBUTTONDOWN => self.button(x, y, true),
            WM_LBUTTONUP => self.button(x, y, false),
            WM_MOUSEWHEEL => self.wheel((w >> 16) as i16 as i32),
            // windows wants to see this one too
            WM_INPUT => {
                self.clicked(l);
                return false;
            }
            NEWS => self.news(),
            SHOW => self.show(),
            QUIT => unsafe { PostQuitMessage(0) },
            _ => return false,
        }
        true
    }

    fn hotkey(&mut self, id: i32, mods: u32, vk: u16, time: u32) {
        if id == WIN_V {
            // the clock starts over after 49 days
            let after = |then: u32| time.wrapping_sub(then) as i32;
            return match &self.up {
                None => self.open(Some(time)),
                // pressed again because there was nothing to see yet
                Some(up) if after(up.since) < 0 => {}
                // nobody lets go of both and presses them again that fast
                Some(up) if up.riding.is_some_and(|seen| after(seen) < 50) => self.key(Key::Walk, None),
                Some(up) if after(up.since) < UNSEEN => {}
                Some(_) => self.close(Some(vk)),
            };
        }
        let Some(up) = &self.up else { return };
        // V may still be on its way up from Win+V
        if vk == VK_V && up.v_down {
            return;
        }
        if let Some(key) = keys::read(mods, vk, up.layout) {
            self.key(key, Some(vk));
        }
    }

    fn key(&mut self, key: Key, vk: Option<u16>) {
        let Some(up) = &mut self.up else { return };
        up.walked |= key == Key::Walk && !up.panel.recent.is_empty();
        let noted = !up.admin && up.panel.note.take().is_some();
        match up.panel.key(key, &self.deck) {
            Act::Nothing if noted => self.draw(),
            act => self.act(act, vk),
        }
    }

    fn act(&mut self, act: Act, vk: Option<u16>) {
        let mut keep = self.selected();
        let Some(up) = &mut self.up else { return };
        // the files follow later, and if they cannot there will be a note
        let _ = match act {
            Act::Nothing => return,
            Act::Draw => return self.draw(),
            Act::Close => return self.close(vk),
            Act::Paste { spot, plain } => return self.paste(spot, plain, vk),
            Act::Pin(Spot::Recent(i)) => self.deck.pin(i),
            Act::Pin(Spot::Pin(i)) => self.deck.unpin(i, clock()).inspect(|_| keep = self.deck.recent.first().map(|c| c.at)),
            Act::Swap(a, b) => self.deck.swap(a, b),
            Act::Remove(spot) => {
                keep = None;
                self.deck.remove(spot)
            }
            Act::Clear => {
                keep = None;
                self.deck.clear()
            }
        };
        up.panel.refresh(&self.deck, keep);
        self.draw();
    }

    pub fn show(&mut self) {
        self.open(None);
    }

    /// `pressed` is when Win+V went down, if that is what opens it.
    fn open(&mut self, pressed: Option<u32>) {
        self.close(None);
        self.held = None;
        let target = unsafe { GetForegroundWindow() };
        let (window, mut screen) = around(target);
        let covered = covers_us(target);
        let caret = if target.is_null() || covered { None } else { self.caret.find(target, window, screen.dpi) };
        if let Some(c) = caret {
            screen = Screen::at(unsafe { MonitorFromPoint(POINT { x: c.left, y: c.top }, MONITOR_DEFAULTTONEAREST) });
        }
        let (size, theme) = (theme::size(screen.dpi), theme(&Hive::default()));
        if self.fonts.as_ref().is_none_or(|f| f.0 != size) {
            self.fonts = Some((size, Fonts::new(&size)));
        }
        let anchor = Anchor { caret, window, work: screen.work, covered };
        let Some(ink) = Ink::new(size.w, view::height(&self.deck, false, &size, anchor.room(&size))) else { return };
        let mut panel = Panel::open(&self.deck);
        let admin = !target.is_null() && out_of_reach(target);
        panel.note = match self.clips.stuck_on() {
            Some(who) => Some(format!("{who} is blocking the clipboard")),
            None if !self.win_v && cfg!(not(test)) => Some("Explorer still has Win+V, sign out once".into()),
            None if admin => Some("Runs as admin, press Ctrl+V there yourself".into()),
            None => None,
        };
        let mut mouse = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut mouse) };
        self.up = Some(Up {
            target,
            admin,
            layout: unsafe { GetKeyboardLayout(GetWindowThreadProcessId(target, null_mut())) },
            grab: Grab::new(self.hwnd),
            size,
            theme,
            anchor,
            page: Page::default(),
            panel,
            ink,
            shown: false,
            inside: Inside::Loading,
            inside_of: 0,
            mouse: (mouse.x, mouse.y),
            hot: None,
            tip_due: None,
            tip: None,
            pressed: None,
            wheel: 0,
            since: 0,
            riding: None,
            walked: false,
            v_down: false,
        });
        unsafe {
            let line = theme.line.swap_bytes() >> 8;
            DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR as u32, &raw const line as _, 4);
            SetTimer(self.hwnd, TICK, 15, None);
        }
        self.draw();
        // after the panel is on the screen, nobody is that fast with the next key
        if let Some(up) = &mut self.up {
            up.since = ticks();
            up.riding = still_held(win_down(), pressed, up.since).then_some(up.since);
            up.v_down = down(VK_V);
            up.grab.take(up.layout);
        }
        watch_mouse(self.hwnd, true);
    }

    fn close(&mut self, vk: Option<u16>) {
        let Some(up) = self.up.take() else { return };
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        watch_mouse(self.hwnd, false);
        let mut grab = up.grab;
        self.held = vk.map(|vk| {
            grab.keep_only(vk);
            (grab, vk, Instant::now())
        });
    }

    fn paste(&mut self, mut spot: Spot, plain: bool, vk: Option<u16>) {
        let Some(up) = &mut self.up else { return };
        // it would only close the panel and then not paste
        if let Some(who) = self.clips.stuck_on() {
            up.panel.note = Some(format!("{who} is blocking the clipboard"));
            return self.draw();
        }
        let target = if up.admin { 0 } else { up.target as usize };
        if let Spot::Recent(i) = spot
            && self.deck.touch(i, clock()).is_ok()
        {
            spot = Spot::Recent(0);
        }
        self.close(vk);
        if let Some(path) = self.deck.path(spot) {
            self.clips.ask(Job::Paste { path, plain, target, asked: Instant::now() });
        }
    }

    /// By its time, the place can change.
    fn selected(&self) -> Option<u64> {
        let up = self.up.as_ref()?;
        self.deck.get(up.panel.selected()?).map(|card| card.at)
    }

    fn news(&mut self) {
        while let Ok(news) = self.clips.news.try_recv() {
            match news {
                News::Deck(cards) => {
                    // the only thing that can fail is sorting out two pins in one slot
                    let _ = self.deck.fill(cards);
                    self.loading = false;
                    if let Some(up) = &mut self.up {
                        up.panel.refresh(&self.deck, None);
                    }
                }
                News::Card(card) => {
                    let keep = self.selected();
                    self.deck.insert(card);
                    if let Some(up) = &mut self.up {
                        up.panel.refresh(&self.deck, keep);
                    }
                }
                News::Inside(at, inside) => match &mut self.up {
                    Some(up) if up.inside_of == at => up.inside = inside,
                    _ => {}
                },
                News::Note(why) => {
                    if let Some(up) = &mut self.up {
                        up.panel.note = Some(why);
                    }
                }
                News::Failed(why) => {
                    if self.up.is_none() {
                        self.show();
                    }
                    if let Some(up) = &mut self.up {
                        up.panel.note = Some(why);
                    }
                }
            }
        }
        self.draw();
    }

    /// Runs while the panel is up, and until the last key is let go.
    fn tick(&mut self) {
        self.held = self.held.take().filter(|(_, vk, since)| down(*vk) && since.elapsed() < Duration::from_secs(2));
        let Some(up) = &mut self.up else {
            if self.held.is_none() {
                unsafe { KillTimer(self.hwnd, TICK) };
            }
            return;
        };
        up.v_down &= down(VK_V);
        // there is none at all for a moment while the focus moves
        let front = unsafe { GetForegroundWindow() };
        if !front.is_null() && front != up.target {
            return self.close(None);
        }
        if up.riding.is_some() {
            up.riding = win_down().then(ticks);
            // Win was held to walk down the list, letting go picks
            if let (None, true, Some(spot)) = (up.riding, up.walked, up.panel.selected()) {
                return self.paste(spot, false, None);
            }
        }
        if up.tip_due.is_some_and(|due| Instant::now() >= due) {
            up.tip_due = None;
            if let Some((_, fonts)) = &self.fonts {
                up.tip = Tip::show(self.hwnd, up, fonts);
            }
        }
    }

    fn draw(&mut self) {
        let Some(up) = &mut self.up else { return };
        let Some((_, fonts)) = &self.fonts else { return };
        let h = view::height(&self.deck, up.panel.look, &up.size, up.anchor.room(&up.size));
        if h != up.ink.h
            && let Some(ink) = Ink::new(up.size.w, h)
        {
            (up.ink, up.shown) = (ink, false);
        }
        let h = up.ink.h;
        if let (true, Some(spot)) = (up.panel.look, up.panel.selected())
            && let (Some(card), Some(path)) = (self.deck.get(spot), self.deck.path(spot))
            && up.inside_of != card.at
        {
            (up.inside, up.inside_of) = (Inside::Loading, card.at);
            let room = up.size.inside(h);
            self.clips.ask(Job::Look { at: card.at, path, size: up.size, room: (room.w(), room.h()) });
        }
        let ruler = |face, text: &str| fonts.width(face, text);
        up.page = view::page(&mut up.panel, &self.deck, &up.size, h, &ruler);
        view::clamp_look(&mut up.panel, &up.inside);
        // the rows can move under a mouse that does not
        let (left, top) = up.anchor.place(&up.size, h);
        let hot = view::hit(&up.page, up.mouse.0 - left, up.mouse.1 - top);
        if hot != up.hot || !up.shown {
            up.tip = None;
            up.hot = hot;
            up.tip_due = matches!(hot, Some(Hit::Plain(_))).then(|| Instant::now() + Duration::from_secs(1));
        }
        let view = View {
            deck: &self.deck,
            panel: &up.panel,
            size: &up.size,
            theme: &up.theme,
            inside: &up.inside,
            hot: up.hot,
            now: now(),
            ruler: &ruler,
            loading: self.loading,
        };
        up.ink.draw(&view.draw(&up.page), fonts);
        unsafe {
            // not before the picture for it is ready, or it is empty for a moment
            if !std::mem::replace(&mut up.shown, true) {
                let ((x, y), w) = (up.anchor.place(&up.size, h), up.size.w);
                SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOCOPYBITS);
            }
            let dc = GetDC(self.hwnd);
            up.ink.show(dc);
            ReleaseDC(self.hwnd, dc);
        }
    }

    fn paint(&self) {
        unsafe {
            let mut paint = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut paint);
            if let Some(up) = &self.up {
                up.ink.show(dc);
            }
            EndPaint(self.hwnd, &paint);
        }
    }

    fn hover(&mut self, x: i32, y: i32, mouse: (i32, i32)) {
        let Some(up) = &mut self.up else { return };
        // also comes when the panel appears under a mouse nobody touched
        if std::mem::replace(&mut up.mouse, mouse) == mouse {
            return;
        }
        let hit = view::hit(&up.page, x, y);
        let changed = up.hot != hit;
        if matches!(hit, Some(Hit::Card(spot) | Hit::Plain(spot)) if up.panel.select(spot)) || changed {
            self.draw();
        }
        // or the button stays lit when the mouse goes away
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        unsafe { TrackMouseEvent(&mut track) };
    }

    fn button(&mut self, x: i32, y: i32, pressed: bool) {
        let Some(up) = &mut self.up else { return };
        let hit = view::hit(&up.page, x, y).map(|hit| {
            let card = match hit {
                Hit::Card(spot) | Hit::Plain(spot) => self.deck.get(spot).map(|c| c.at),
                Hit::Key(_) => None,
            };
            (hit, card)
        });
        if pressed {
            up.pressed = hit;
        } else if up.pressed.take() == hit {
            match hit {
                Some((Hit::Card(spot), _)) => self.paste(spot, down(VK_SHIFT), None),
                Some((Hit::Plain(spot), _)) => self.paste(spot, true, None),
                Some((Hit::Key(key), _)) => self.key(key, None),
                None => {}
            }
        }
    }

    fn wheel(&mut self, delta: i32) {
        let Some(up) = &mut self.up else { return };
        up.wheel -= delta;
        let notches = up.wheel / WHEEL_DELTA as i32;
        up.wheel %= WHEEL_DELTA as i32;
        let act = up.panel.wheel(notches);
        self.act(act, None);
    }

    /// A mouse button went down somewhere.
    fn clicked(&mut self, handle: LPARAM) {
        unsafe {
            let mut raw: RAWINPUT = std::mem::zeroed();
            let mut size = size_of_val(&raw) as u32;
            GetRawInputData(handle as HRAWINPUT, RID_INPUT, &raw mut raw as _, &mut size, size_of::<RAWINPUTHEADER>() as u32);
            let buttons = RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN;
            if raw.header.dwType == RIM_TYPEMOUSE && raw.data.mouse.Anonymous.Anonymous.usButtonFlags as u32 & buttons != 0 {
                let mut at = POINT { x: 0, y: 0 };
                GetCursorPos(&mut at);
                if WindowFromPoint(at) != self.hwnd {
                    self.close(None);
                }
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.close(None);
        unsafe { DestroyWindow(self.hwnd) };
    }
}

struct Screen {
    /// Without the taskbar.
    work: Rect,
    dpi: u32,
}

impl Screen {
    fn at(monitor: HMONITOR) -> Screen {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
        let (mut dpi, mut same) = (96, 0);
        unsafe {
            GetMonitorInfoW(monitor, &mut info);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        }
        Screen { work: rect(info.rcWork), dpi }
    }
}

fn rect(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// Where a window is. The screen with the mouse if there is no window to speak of.
fn around(target: HWND) -> (Rect, Screen) {
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if target.is_null() || target == GetShellWindow() || IsIconic(target) != 0 || GetWindowRect(target, &mut r) == 0 {
            let mut mouse = POINT { x: 0, y: 0 };
            GetCursorPos(&mut mouse);
            let screen = Screen::at(MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST));
            return (screen.work, screen);
        }
        (rect(r), Screen::at(MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST)))
    }
}

/// Start and search live in a layer above all normal windows, topmost or not. The call
/// that tells is not documented, but has been there since Windows 8.
fn covers_us(target: HWND) -> bool {
    type GetWindowBand = unsafe extern "system" fn(HWND, *mut u32) -> i32;
    let mut band = 1;
    unsafe {
        if let Some(f) = GetProcAddress(GetModuleHandleW(wide("user32").as_ptr()), c"GetWindowBand".as_ptr() as _) {
            std::mem::transmute::<_, GetWindowBand>(f)(target, &mut band);
        }
    }
    band > 1
}

/// Windows does not let a normal program type into one that runs as admin.
fn out_of_reach(target: HWND) -> bool {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(target, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        let theirs = if process.is_null() { None } else { is_admin(process) };
        if !process.is_null() {
            CloseHandle(process);
        }
        theirs.unwrap_or(true) && !is_admin(GetCurrentProcess()).unwrap_or(false)
    }
}

/// Nothing when it is not even allowed to ask.
unsafe fn is_admin(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let (mut out, mut len) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
        let ok = GetTokenInformation(token, TokenElevation, &raw mut out as _, size_of_val(&out) as u32, &mut len) != 0;
        CloseHandle(token);
        ok.then_some(out.TokenIsElevated != 0)
    }
}

fn ticks() -> u32 {
    unsafe { GetTickCount() }
}

/// Mouse buttons anywhere on the screen, only while the panel is up, to close it on a
/// click next to it.
fn watch_mouse(hwnd: HWND, on: bool) {
    let (flags, target) = if on { (RIDEV_INPUTSINK, hwnd) } else { (RIDEV_REMOVE, null_mut()) };
    let mouse = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: flags, hwndTarget: target };
    unsafe { RegisterRawInputDevices(&mouse, 1, size_of_val(&mouse) as u32) };
}

fn window() -> io::Result<HWND> {
    let name = wide(CLASS);
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(behave),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let style = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let hwnd = CreateWindowExW(style, name.as_ptr(), name.as_ptr(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), class.hInstance, null());
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let set = |what: DWMWINDOWATTRIBUTE, value: i32| DwmSetWindowAttribute(hwnd, what as u32, &raw const value as _, 4) == 0;
        // no fading in, it should just be there
        set(DWMWA_TRANSITIONS_FORCEDISABLED, 1);
        if !set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND) {
            // the shadow comes with the corners on 11, on 10 it has to be asked for
            SetClassLongPtrW(hwnd, GCL_STYLE, CS_DROPSHADOW as isize);
        }
        Ok(hwnd)
    }
}

/// Only for messages that do not go through the queue. The rest ends up in `App::handle`.
unsafe extern "system" fn behave(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        // asked to close, by taskkill or an installer
        WM_DESTROY | WM_ENDSESSION if msg == WM_DESTROY || w != 0 => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        deck::{Spot, tests::{Temp, Toy, add}},
        win::{keys::WIN_V, private::Private},
    };
    use std::{fs, thread::sleep};

    /// The whole app on a desktop nobody sees, with a clipboard of its own.
    struct Bench {
        app: App,
        temp: Temp,
        board: Private,
    }

    impl Bench {
        fn new() -> Bench {
            let mut b = Bench::on(Temp::new());
            b.until(|app| !app.loading);
            b
        }

        /// With whatever is in that folder already, and before it has read any of it.
        fn on(temp: Temp) -> Bench {
            let board = Private::new();
            Bench { app: App::new(&temp.0, Arc::new(Toy)).unwrap(), temp, board }
        }

        fn with(texts: &[&str]) -> Bench {
            let mut b = Bench::new();
            for (i, text) in texts.iter().enumerate() {
                b.copy(text);
                b.until(|app| app.deck.recent.len() == i + 1);
            }
            b
        }

        fn copy(&self, text: &str) {
            self.board.copy(&[(13, &units(text))]);
        }

        fn copied(&self) -> String {
            let units: Vec<u16> = self.board.paste(13).unwrap_or_default().chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').into()
        }

        fn turn(&mut self) {
            unsafe {
                let mut msg = std::mem::zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if !self.app.handle(&msg) {
                        DispatchMessageW(&msg);
                    }
                }
            }
            sleep(Duration::from_millis(2));
        }

        fn until(&mut self, done: impl Fn(&App) -> bool) {
            let started = Instant::now();
            while !done(&self.app) {
                assert!(started.elapsed() < Duration::from_secs(3), "waited for nothing");
                self.turn();
            }
        }

        fn wait(&mut self, ms: u64) {
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(ms) {
                self.turn();
            }
        }

        /// So many milliseconds from now, below zero for one that had to wait its turn.
        fn press(&mut self, id: i32, mods: u32, vk: u16, ms: i32) {
            let time = ticks().wrapping_add_signed(ms);
            let msg = MSG { hwnd: self.app.hwnd, message: WM_HOTKEY, wParam: id as usize, lParam: (mods | (vk as u32) << 16) as isize, time, ..unsafe { std::mem::zeroed() } };
            assert!(self.app.handle(&msg));
        }

        fn key(&mut self, vk: u16) {
            self.press(100, 0, vk, 0);
        }

        fn win_v(&mut self) {
            self.press(WIN_V, MOD_WIN, VK_V, 0);
        }

        /// By somebody who has seen the panel.
        fn win_v_again(&mut self) {
            self.press(WIN_V, MOD_WIN, VK_V, 400);
        }

        /// The middle of the plain text button of a card.
        fn plain(&self, spot: Spot) -> (i32, i32) {
            let row = self.app.up.as_ref().unwrap().page.rows.iter().find(|r| r.spot == spot).unwrap();
            let at = row.plain.unwrap();
            ((at.left + at.right) / 2, (at.top + at.bottom) / 2)
        }

        /// A mouse message for a place in the panel.
        fn mouse(&mut self, message: u32, (x, y): (i32, i32)) {
            let up = self.app.up.as_ref().unwrap();
            let (left, top) = up.anchor.place(&up.size, up.ink.h);
            let msg = MSG { hwnd: self.app.hwnd, message, lParam: ((y << 16) | (x & 0xffff)) as isize, pt: POINT { x: left + x, y: top + y }, ..unsafe { std::mem::zeroed() } };
            assert!(self.app.handle(&msg));
        }

        fn hot(&self) -> Option<Hit> {
            self.app.up.as_ref()?.hot
        }

        fn visible(&self) -> bool {
            // IsWindowVisible also asks the desktop, and this one never is
            unsafe { GetWindowLongW(self.app.hwnd, GWL_STYLE) as u32 & WS_VISIBLE != 0 }
        }

        fn lines(&self) -> Vec<&str> {
            self.app.deck.recent.iter().map(|c| c.head.line.as_str()).collect()
        }

        fn selected(&self) -> Option<Spot> {
            self.app.up.as_ref()?.panel.selected()
        }
    }

    fn units(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn win_v_opens_the_panel_and_again_closes_it() {
        let mut b = Bench::new();
        assert!(!b.visible());
        b.win_v();
        assert!(b.visible());
        b.win_v_again();
        assert!(!b.visible());
        b.win_v();
        b.key(VK_ESCAPE);
        assert!(!b.visible() && b.app.up.is_none());
    }

    /// On a slow day nothing happens for a second, and people press it again.
    #[test]
    fn a_second_win_v_from_before_the_panel_was_there_does_not_close_it() {
        let mut b = Bench::new();
        b.win_v();
        b.press(WIN_V, MOD_WIN, VK_V, -100);
        assert!(b.visible());
        b.win_v_again();
        assert!(!b.visible());
    }

    /// The second press can also land right after the panel is there at last.
    #[test]
    fn a_win_v_nobody_can_have_seen_the_panel_for_does_not_close_it() {
        let mut b = Bench::new();
        b.win_v();
        b.press(WIN_V, MOD_WIN, VK_V, 60);
        assert!(b.visible());
        b.win_v_again();
        assert!(!b.visible());
    }

    /// After a slow opening Win could have been let go and pressed again, and then the
    /// next V is not a walk down the list.
    #[test]
    fn win_only_counts_as_held_when_the_panel_came_up_fast() {
        let held = [still_held(true, Some(1000), 1010), still_held(true, Some(1000), 1300), still_held(false, Some(1000), 1010), still_held(true, None, 1010)];
        assert_eq!(held, [true, false, false, false]);
        // the clock starts over after 49 days
        assert!(still_held(true, Some(u32::MAX - 5), 4));
    }

    /// The system clock can be behind the newest card, after an hour in Linux.
    #[test]
    fn a_clip_from_before_the_start_goes_on_top_whatever_the_clock_says() {
        let temp = Temp::new();
        let mut deck = crate::deck::tests::open(&temp);
        add(&mut deck, &temp, "newest on disk", crate::win::now() + 5000);
        let board = Private::new();
        board.copy(&[(13, &units("copied before the start"))]);
        let mut b = Bench { app: App::new(&temp.0, Arc::new(Toy)).unwrap(), temp, board };
        // the other thread is done long before anybody here looks
        sleep(Duration::from_millis(200));
        b.until(|app| app.deck.recent.len() == 2);
        assert_eq!(b.lines(), ["copied before the start", "newest on disk"]);
    }

    /// Win could have been let go and pressed again while nobody looked. Then it is not a
    /// walk, and letting go must not paste.
    #[test]
    fn win_v_after_a_gap_closes_the_panel_instead_of_walking() {
        let mut b = Bench::with(&["old", "new"]);
        b.board.copy(&[(13, &units("mine"))]);
        b.until(|app| app.deck.recent.len() == 3);
        b.win_v();
        b.app.up.as_mut().unwrap().riding = Some(ticks());
        b.press(WIN_V, MOD_WIN, VK_V, 200);
        assert!(!b.visible());
        b.wait(100);
        assert_eq!(b.copied(), "mine");
    }

    /// Reading 500 cards from a cold hard disk takes seconds.
    #[test]
    fn the_panel_opens_before_the_cards_are_there() {
        let temp = Temp::new();
        let mut deck = crate::deck::tests::open(&temp);
        for (i, text) in ["pinned", "old", "new"].iter().enumerate() {
            add(&mut deck, &temp, text, i as u64 + 1);
            if i == 0 {
                deck.pin(0).unwrap();
            }
        }
        let mut b = Bench::on(temp);
        b.win_v();
        assert!(b.visible() && b.app.loading && b.selected().is_none());
        b.until(|app| !app.loading);
        assert_eq!((b.lines(), b.app.deck.pins.len(), b.selected()), (vec!["new", "old"], 1, Some(Spot::Recent(0))));
    }

    #[test]
    fn what_gets_copied_shows_up_on_top() {
        let b = Bench::with(&["one", "two"]);
        assert_eq!(b.lines(), ["two", "one"]);
    }

    /// Even if it is the same thing again, which takes the place of the older one.
    #[test]
    fn a_copy_the_disk_does_not_take_costs_nothing() {
        let mut b = Bench::with(&["one"]);
        b.app.show();
        let (deck, away) = (b.temp.0.join("deck"), b.temp.0.join("away"));
        fs::rename(&deck, &away).unwrap();
        b.copy("one");
        b.until(|app| app.up.as_ref().unwrap().panel.note.is_some());
        b.wait(50);
        fs::rename(&away, &deck).unwrap();
        assert!(b.app.up.as_ref().unwrap().panel.note.as_ref().unwrap().starts_with("The disk said no"));
        assert!(b.lines() == ["one"] && b.app.deck.body(Spot::Recent(0)).is_some());
    }

    #[test]
    fn a_new_clip_does_not_move_the_selection_away() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        b.key(VK_DOWN);
        assert_eq!(b.selected(), Some(Spot::Recent(1)));
        b.copy("three");
        b.until(|app| app.deck.recent.len() == 3);
        assert_eq!(b.selected(), Some(Spot::Recent(2)));
    }

    #[test]
    fn picking_a_card_copies_it_and_puts_it_on_top() {
        let mut b = Bench::with(&["one", "two", "three"]);
        b.win_v();
        b.key(VK_3);
        assert!(!b.visible());
        assert_eq!(b.lines(), ["one", "three", "two"]);
        b.wait(150);
        assert_eq!(b.copied(), "one");
        assert_eq!(b.lines(), ["one", "three", "two"], "our own copy came back as a new card");
    }

    /// Copies a text with formatting, the way a browser does.
    fn formatted(b: &mut Bench, text: &str) {
        let cards = b.app.deck.recent.len();
        b.board.copy(&[(13, &units(text)), (format("HTML Format"), b"<b>formatted</b>")]);
        b.until(|app| app.deck.recent.len() == cards + 1);
    }

    /// Clicks the button of a formatted text, and sees what gets pasted.
    fn click_plain(pinned: bool) {
        let mut b = Bench::new();
        formatted(&mut b, "rich");
        b.copy("newer");
        b.until(|app| app.deck.recent.len() == 2);
        b.win_v();
        let mut spot = Spot::Recent(1);
        if pinned {
            b.key(VK_DOWN);
            b.key(VK_TAB);
            spot = Spot::Pin(0);
        }
        let at = b.plain(spot);
        b.mouse(WM_LBUTTONDOWN, at);
        assert!(b.visible());
        b.mouse(WM_LBUTTONUP, at);
        assert!(!b.visible());
        b.wait(150);
        assert_eq!((b.copied().as_str(), b.board.paste(format("HTML Format"))), ("rich", None));
    }

    #[test]
    fn the_plain_text_button_pastes_without_the_formatting() {
        click_plain(false);
    }

    #[test]
    fn the_plain_text_button_of_a_pin_does_the_same() {
        click_plain(true);
    }

    #[test]
    fn the_plain_text_button_works_on_what_a_search_found() {
        let mut b = Bench::new();
        formatted(&mut b, "rich");
        b.copy("newer");
        b.until(|app| app.deck.recent.len() == 2);
        b.win_v();
        b.app.key(Key::Char('r', 'r'), None);
        b.app.key(Key::Char('i', 'i'), None);
        let at = b.plain(Spot::Recent(1));
        b.mouse(WM_LBUTTONDOWN, at);
        b.mouse(WM_LBUTTONUP, at);
        b.wait(150);
        assert_eq!((b.copied().as_str(), b.board.paste(format("HTML Format"))), ("rich", None));
    }

    #[test]
    fn a_click_next_to_the_plain_text_button_keeps_the_formatting() {
        let mut b = Bench::new();
        formatted(&mut b, "rich");
        b.board.copy(&[]);
        b.win_v();
        let at = (b.app.up.as_ref().unwrap().size.px(100), b.plain(Spot::Recent(0)).1);
        b.mouse(WM_LBUTTONDOWN, at);
        b.mouse(WM_LBUTTONUP, at);
        b.wait(150);
        assert_eq!(b.copied(), "rich");
        assert!(b.board.paste(format("HTML Format")).is_some_and(|html| html.starts_with(b"<b>formatted</b>")));
    }

    #[test]
    fn letting_go_somewhere_else_than_pressed_pastes_nothing() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        let (first, second) = (b.plain(Spot::Recent(0)), b.plain(Spot::Recent(1)));
        let card = (b.app.up.as_ref().unwrap().size.px(100), second.1);
        for (from, to) in [(first, second), (second, card), (card, second)] {
            b.mouse(WM_LBUTTONDOWN, from);
            b.mouse(WM_LBUTTONUP, to);
            assert!(b.visible(), "{from:?} {to:?}");
        }
        assert_eq!(b.lines(), ["two", "one"]);
    }

    /// The row is in the same place, but it is another clip now.
    #[test]
    fn a_new_clip_under_a_pressed_plain_text_button_is_not_pasted() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        let at = b.plain(Spot::Recent(0));
        b.mouse(WM_LBUTTONDOWN, at);
        b.copy("three");
        b.until(|app| app.deck.recent.len() == 3);
        // the panel can be taller now, the row is still the first one
        let at = b.plain(Spot::Recent(0));
        b.mouse(WM_LBUTTONUP, at);
        assert!(b.visible());
    }

    #[test]
    fn tooltip_stays_outside_the_panel() {
        let work = Rect::new(-1000, 0, 1000, 800);
        let at = |x, y, w| Tip::position(Rect::new(x, y, w, 300), work, y + 20, 140, 26, 6);
        assert_eq!(at(-900, 0, 400), Some((-494, 7)));
        assert_eq!(at(-400, 0, 400), Some((-546, 7)));
        assert_eq!(at(-1000, 0, 1000), Some((-140, 306)));
        assert_eq!(at(-1000, 500, 1000), Some((-140, 468)));
        assert_eq!(Tip::position(work, work, 20, 140, 26, 6), None);
    }

    #[test]
    fn the_plain_text_button_lights_up_and_selects_its_row() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        let at = b.plain(Spot::Recent(1));
        let started = Instant::now();
        b.mouse(WM_MOUSEMOVE, at);
        assert_eq!((b.hot(), b.selected()), (Some(Hit::Plain(Spot::Recent(1))), Some(Spot::Recent(1))));
        let due = b.app.up.as_ref().unwrap().tip_due.unwrap();
        assert!(due >= started + Duration::from_secs(1) && due <= Instant::now() + Duration::from_secs(1));
        b.app.up.as_mut().unwrap().tip_due = Some(Instant::now());
        let before = b.app.up.as_ref().unwrap().page.clone();
        b.app.tick();
        assert!(b.app.up.as_ref().unwrap().tip_due.is_none());
        assert_eq!(b.app.up.as_ref().unwrap().page, before);
        let tip = b.app.up.as_ref().unwrap().tip.as_ref().unwrap().0;
        assert_ne!(unsafe { GetWindowLongW(tip, GWL_STYLE) } as u32 & WS_VISIBLE, 0);
        b.mouse(WM_MOUSEMOVE, (b.app.up.as_ref().unwrap().size.px(100), at.1));
        assert_eq!(unsafe { IsWindow(tip) }, 0);
        assert_eq!((b.hot(), b.selected()), (Some(Hit::Card(Spot::Recent(1))), Some(Spot::Recent(1))));
        b.mouse(WM_MOUSEMOVE, at);
        assert!(b.app.up.as_ref().unwrap().tip_due.is_some());
        b.mouse(WM_MOUSELEAVE, (-1, -1));
        assert!(b.app.up.as_ref().unwrap().tip_due.is_none());
        assert_eq!(b.hot(), None);
    }

    /// The mouse stays where it is and the list moves.
    #[test]
    fn the_light_follows_the_rows() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        let at = b.plain(Spot::Recent(1));
        b.mouse(WM_MOUSEMOVE, at);
        b.app.key(Key::Tab, None);
        let up = b.app.up.as_ref().unwrap();
        let (left, top) = up.anchor.place(&up.size, up.ink.h);
        assert_eq!(up.hot, view::hit(&up.page, up.mouse.0 - left, up.mouse.1 - top));
        assert_ne!(up.hot, Some(Hit::Plain(Spot::Recent(1))));
    }

    #[test]
    fn tab_pins_and_the_function_key_copies_it() {
        let mut b = Bench::with(&["keep", "other"]);
        b.win_v();
        b.key(VK_DOWN);
        b.key(VK_TAB);
        assert_eq!((b.app.deck.pins.len(), b.lines(), b.selected()), (1, vec!["other"], Some(Spot::Pin(0))));
        b.key(VK_F1);
        b.wait(150);
        assert_eq!((b.copied().as_str(), b.app.deck.pins.len()), ("keep", 1));
    }

    #[test]
    fn unpinning_keeps_it_selected() {
        let mut b = Bench::with(&["keep", "other"]);
        b.win_v();
        b.key(VK_TAB);
        b.key(VK_TAB);
        assert_eq!((b.app.deck.pins.len(), b.lines(), b.selected()), (0, vec!["other", "keep"], Some(Spot::Recent(0))));
    }

    #[test]
    fn right_shows_the_whole_thing() {
        let mut b = Bench::with(&["first line\nsecond line"]);
        b.win_v();
        b.key(VK_RIGHT);
        b.until(|app| matches!(app.up.as_ref().unwrap().inside, Inside::Lines(_)));
        let Inside::Lines(lines) = &b.app.up.as_ref().unwrap().inside else { panic!() };
        assert_eq!(lines, &["first line", "second line"]);
    }

    /// Red, and half transparent green, as a PNG.
    fn picture() -> Vec<u8> {
        crate::win::decode::to_png(2, 1, &[0, 0, 255, 255, 0, 255, 0, 128]).unwrap()
    }

    fn format(name: &str) -> u32 {
        unsafe { windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(wide(name).as_ptr()) }
    }

    /// The whole way: copied by another program, kept, picked with a key, and made by the
    /// other thread when somebody asks.
    #[test]
    fn a_picked_picture_is_made_for_whoever_asks() {
        let mut b = Bench::new();
        b.board.copy(&[(format("PNG"), &picture())]);
        b.until(|app| app.deck.recent.len() == 1);
        assert_eq!((b.app.deck.recent[0].head.kind, b.app.deck.recent[0].head.pixels), (crate::clip::Kind::Image, (2, 1)));
        b.board.copy(&[]);
        b.win_v();
        b.key(VK_1);
        b.wait(150);
        assert!(b.board.paste(format("PNG")).unwrap().starts_with(&picture()));
        assert!(b.board.paste(8).is_some() && b.board.paste(17).is_some());
    }

    #[test]
    fn shift_and_enter_on_a_picture_paste_it_as_a_file() {
        let mut b = Bench::new();
        b.board.copy(&[(format("PNG"), &picture())]);
        b.until(|app| app.deck.recent.len() == 1);
        b.win_v();
        b.press(100, MOD_SHIFT, VK_RETURN, 0);
        b.wait(300);
        let list = b.board.paste(15).unwrap();
        let name: Vec<u16> = list[20..].chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).take_while(|u| *u != 0).collect();
        let path = String::from_utf16_lossy(&name);
        assert!(path.ends_with(".png") && fs::read(&path).unwrap() == picture(), "{path}");
        fs::remove_file(&path).unwrap();
    }

    /// An update or a logoff must not take the picture that was just pasted with it.
    #[test]
    fn a_pasted_picture_is_still_there_when_chad_has_gone() {
        let mut b = Bench::new();
        b.board.copy(&[(format("PNG"), &picture())]);
        b.until(|app| app.deck.recent.len() == 1);
        b.win_v();
        b.key(VK_1);
        b.wait(150);
        let Bench { app, temp: _temp, board } = b;
        drop(app);
        sleep(Duration::from_millis(300));
        assert!(board.paste(format("PNG")).is_some() && board.paste(8).is_some());
    }

    #[test]
    fn a_card_that_is_gone_from_the_disk_brings_the_panel_back_with_a_note() {
        let mut b = Bench::with(&["one", "two"]);
        for file in fs::read_dir(b.temp.0.join("deck")).unwrap().flatten() {
            fs::write(file.path(), "damaged").unwrap();
        }
        b.win_v();
        b.key(VK_1);
        b.until(|app| app.up.is_some());
        assert!(b.visible() && b.app.up.as_ref().unwrap().panel.note.is_some());
        assert_eq!(b.copied(), "two");
    }

    #[test]
    fn a_paste_that_got_stuck_does_not_go_off_later() {
        let b = Bench::with(&["one", "two"]);
        let path = b.app.deck.path(Spot::Recent(1)).unwrap();
        let long_ago = Instant::now() - Duration::from_secs(5);
        b.app.clips.ask(crate::win::clips::Job::Paste { path, plain: false, target: 0, asked: long_ago });
        sleep(Duration::from_millis(100));
        assert_eq!(b.copied(), "two");
    }

    #[test]
    fn everything_is_still_there_after_a_restart() {
        let mut b = Bench::with(&["one", "two"]);
        b.win_v();
        b.key(VK_TAB);
        b.wait(150);
        let deck = Deck::open(&b.temp.0, Arc::new(Toy)).unwrap();
        assert_eq!((deck.pins[0].head.line.as_str(), deck.recent[0].head.line.as_str()), ("two", "one"));
    }

    /// Win+V, V again with Win still down, then letting go.
    fn walk(b: &mut Bench) {
        b.win_v();
        b.app.up.as_mut().unwrap().riding = Some(ticks());
        b.win_v();
        b.app.tick();
        b.wait(150);
    }

    #[test]
    fn letting_go_of_win_after_a_walk_pastes() {
        let mut b = Bench::with(&["one", "two", "three"]);
        walk(&mut b);
        assert_eq!((b.copied().as_str(), b.visible()), ("two", false));
    }

    #[test]
    fn a_walk_with_a_single_card_pastes_that_one() {
        let mut b = Bench::with(&["only"]);
        b.board.copy(&[]);
        walk(&mut b);
        assert_eq!(b.copied(), "only");
    }

    #[test]
    fn a_walk_with_nothing_but_pins_pastes_nothing() {
        let mut b = Bench::with(&["secret"]);
        b.win_v();
        b.key(VK_TAB);
        b.key(VK_ESCAPE);
        b.board.copy(&[]);
        walk(&mut b);
        assert_eq!((b.copied().as_str(), b.visible()), ("", true));
    }

    #[test]
    fn while_a_program_blocks_the_clipboard_picking_says_so() {
        let mut b = Bench::with(&["one"]);
        b.win_v();
        b.app.clips.pretend_to_be_stuck();
        b.key(VK_1);
        assert!(b.visible());
        assert!(b.app.up.as_ref().unwrap().panel.note.as_ref().unwrap().contains("blocking the clipboard"));
    }

    #[test]
    fn win_v_has_to_wait_until_an_explorer_has_settled() {
        let start = Instant::now();
        let mut shell = Shell::default();
        let mut at = |seconds: u64, process: u32| shell.settled(process, start + Duration::from_secs(seconds));
        assert_eq!([at(0, 7), at(2, 7), at(3, 7), at(9, 7)], [false, false, true, true]);
        // it restarts
        assert_eq!([at(10, 0), at(20, 0), at(21, 8), at(23, 8), at(24, 8)], [false, false, false, false, true]);
    }

    /// While Explorer goes down it lets go of its keys. Taking Win+V in that moment would
    /// say nothing about the next Explorer.
    #[test]
    fn win_v_taken_under_an_explorer_on_its_way_out_is_given_back() {
        let start = Instant::now();
        let mut shell = Shell::default();
        let mut at = |seconds: u64, process: u32, under: Option<u32>| shell.step(process, start + Duration::from_secs(seconds), under);
        assert_eq!([at(0, 7, None), at(3, 7, None)], [Step::Wait, Step::Take]);
        // it worked, and a second later that Explorer is gone
        assert_eq!(at(4, 0, Some(7)), Step::LetGo);
        // the next one gets its three seconds like any other
        assert_eq!([at(5, 8, None), at(7, 8, None), at(8, 8, None)], [Step::Wait, Step::Wait, Step::Take]);
        assert_eq!(at(9, 8, Some(8)), Step::Keep);
    }

    #[test]
    fn without_any_explorer_win_v_is_kept() {
        assert_eq!(Shell::default().step(0, Instant::now(), Some(0)), Step::Keep);
    }

    #[test]
    fn asking_it_to_close_ends_the_program() {
        for (message, w) in [(WM_CLOSE, 0), (WM_ENDSESSION, 1)] {
            let b = Bench::new();
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            unsafe {
                SendMessageW(b.app.hwnd, message, w, 0);
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 && msg.message != WM_QUIT {}
            }
            assert_eq!(msg.message, WM_QUIT);
        }
    }

    #[test]
    fn removing_the_last_card_leaves_an_empty_panel() {
        let mut b = Bench::with(&["one"]);
        b.win_v();
        b.key(VK_DELETE);
        assert_eq!((b.app.deck.recent.len(), b.selected(), b.visible()), (0, None, true));
        b.key(VK_RETURN);
        assert!(b.visible());
    }
}
