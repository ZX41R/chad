//! The thread that touches the clipboard. Reading it can mean waiting for whatever
//! program put something there, and this is the only thread that ever waits.

use super::{
    board::{Board, picture_of, sweep, text_of},
    clock, clock_after,
    ink::Fonts,
    keys,
    source::program,
    wide,
};
use crate::{
    deck::{Card, Chore, Vault, read, read_body, write_soon},
    image::{fit, scale},
    text::wrap,
    view::{Face, Inside, Size},
};
use std::{
    io,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW},
    UI::WindowsAndMessaging::*,
};

pub enum Job {
    /// Load a card for the look view, for as much room as there is.
    Look { at: u64, path: PathBuf, size: Size, room: (i32, i32) },
    /// The deck changed, the files have to follow.
    Chore(Chore),
    /// Put a card on the clipboard and press ctrl+v in `target`, unless that is null.
    Paste { path: PathBuf, plain: bool, target: usize, asked: Instant },
}

pub enum News {
    /// Everything that is on the disk. Comes once, before all others.
    Deck(Vec<Card>),
    Card(Card),
    Inside(u64, Inside),
    /// A paste did not work, and why.
    Failed(String),
    /// Worth a note if the panel is up.
    Note(String),
}

pub struct Clips {
    hwnd: usize,
    jobs: Sender<Job>,
    pub news: Receiver<News>,
    since: Arc<Mutex<Option<Instant>>>,
}

const JOB: u32 = WM_APP;
const QUIT: u32 = WM_APP + 1;
const SETTLED: usize = 1;

/// Programs often write the clipboard several times in a row.
const SETTLE: u32 = 40;
/// After this long, whoever wanted to paste has moved on and ctrl+v would land anywhere.
const LATE: Duration = Duration::from_secs(1);
/// Lines to scroll through in the look view.
const LINES: usize = 5000;

impl Clips {
    /// Posts `message` to `ui` when there is news.
    pub fn start(ui: HWND, message: u32, dir: &Path, vault: Arc<dyn Vault>) -> Clips {
        let ((jobs, asked), (tell, news), (ready, started)) = (channel(), channel(), channel());
        let since = Arc::new(Mutex::new(None));
        let (ui, dir, busy) = (ui as usize, dir.to_path_buf(), since.clone());
        #[cfg(test)]
        let desktop = super::private::desktop();
        thread::spawn(move || {
            #[cfg(test)]
            super::private::enter(desktop);
            let hwnd = unsafe {
                CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null())
            };
            let _ = ready.send(hwnd as usize);
            Worker { hwnd, board: Board::attached(hwnd), ui, message, dir, vault, tell, since: busy }.run(&asked);
        });
        Clips { hwnd: started.recv().unwrap_or(0), jobs, news, since }
    }

    pub fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
        unsafe { PostMessageW(self.hwnd as HWND, JOB, 0, 0) };
    }

    /// Keeps the files in step with the deck. In the same line as the pastes, so a
    /// card is always read under the name it has by then.
    pub fn helper(&self) -> Box<dyn Fn(Chore)> {
        let (jobs, hwnd) = (self.jobs.clone(), self.hwnd);
        Box::new(move |chore| {
            let _ = jobs.send(Job::Chore(chore));
            unsafe { PostMessageW(hwnd as HWND, JOB, 0, 0) };
        })
    }

    #[cfg(test)]
    pub fn pretend_to_be_stuck(&self) {
        *self.since.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(5));
    }

    /// The program everybody is waiting for, if there is one.
    pub fn stuck_on(&self) -> Option<String> {
        let since = (*self.since.lock().ok()?)?;
        (since.elapsed() > Duration::from_millis(400)).then(|| named(unsafe { GetClipboardOwner() }))
    }
}

impl Drop for Clips {
    fn drop(&mut self) {
        unsafe { PostMessageW(self.hwnd as HWND, QUIT, 0, 0) };
    }
}

/// Whether a window of this class shows a folder: File Explorer, or the desktop.
fn folder(class: &str) -> bool {
    ["CabinetWClass", "ExploreWClass", "Progman", "WorkerW"].contains(&class)
}

fn refused(e: &io::Error) -> String {
    e.raw_os_error().map_or(e.to_string(), |code| format!("The disk said no, error {code}"))
}

fn named(hwnd: HWND) -> String {
    let name = if hwnd.is_null() { String::new() } else { program(hwnd) };
    if name.is_empty() { "Another program".into() } else { name }
}

struct Worker {
    hwnd: HWND,
    board: Box<Board>,
    ui: usize,
    message: u32,
    dir: PathBuf,
    vault: Arc<dyn Vault>,
    tell: Sender<News>,
    /// When it started to wait for the clipboard.
    since: Arc<Mutex<Option<Instant>>>,
}

impl Worker {
    fn run(self, jobs: &Receiver<Job>) {
        sweep(&std::env::temp_dir().join("chad"), SystemTime::now());
        // the panel is up and running by now
        match read(&self.dir, &*self.vault) {
            Ok(cards) => {
                // or what is on the clipboard now could end up below them
                cards.iter().for_each(|card| clock_after(card.at));
                self.say(News::Deck(cards));
            }
            Err(e) => {
                self.say(News::Deck(Vec::new()));
                self.say(News::Note(refused(&e)));
            }
        }
        unsafe {
            AddClipboardFormatListener(self.hwnd);
            // something may be on it already, for who knows how long
            self.copied(null_mut());
            let mut msg = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                match msg.message {
                    // what we put there ourselves is no news
                    WM_CLIPBOARDUPDATE if GetClipboardOwner() != self.hwnd => _ = SetTimer(self.hwnd, SETTLED, SETTLE, None),
                    WM_CLIPBOARDUPDATE => {}
                    WM_TIMER => {
                        KillTimer(self.hwnd, SETTLED);
                        self.copied(GetForegroundWindow());
                    }
                    JOB => jobs.try_iter().for_each(|job| self.work(job)),
                    QUIT => break,
                    _ => _ = DispatchMessageW(&msg),
                }
            }
            // now, while the picture that may still be promised can be made
            DestroyWindow(self.hwnd);
        }
    }

    fn say(&self, news: News) {
        let _ = self.tell.send(news);
        unsafe { PostMessageW(self.ui as HWND, self.message, 0, 0) };
    }

    fn waiting(&self, since: Option<Instant>) {
        if let Ok(mut s) = self.since.lock() {
            *s = since;
        }
    }

    fn copied(&self, front: HWND) {
        self.waiting(Some(Instant::now()));
        let clip = self.board.read(front);
        self.waiting(None);
        let Some((head, body)) = clip else { return };
        self.say(match write_soon(&self.dir, &*self.vault, head, &body, clock()) {
            Ok(card) => News::Card(card),
            Err(e) => News::Note(refused(&e)),
        });
    }

    fn work(&self, job: Job) {
        match job {
            Job::Look { at, path, size, room } => self.say(News::Inside(at, self.look(&path, &size, room))),
            Job::Chore(chore) => {
                let mut result = chore.run();
                for _ in 0..4 {
                    if result.is_err() {
                        // an antivirus may be looking at the file right now
                        thread::sleep(Duration::from_millis(50));
                        result = chore.run();
                    }
                }
                if let Err(e) = result {
                    self.say(News::Note(refused(&e)));
                }
            }
            Job::Paste { path, plain, target, asked } => {
                let Some(body) = read_body(&path, &*self.vault) else {
                    return self.say(News::Failed("This clip can't be read".into()));
                };
                if asked.elapsed() > LATE {
                    return;
                }
                if !self.board.write(body, plain, target != 0 && folder(&super::class_of(target as HWND))) {
                    let who = named(unsafe { GetOpenClipboardWindow() });
                    return self.say(News::Failed(format!("{who} is holding the clipboard")));
                }
                if target != 0 && unsafe { GetForegroundWindow() } as usize == target {
                    keys::paste_into(target as HWND);
                }
            }
        }
    }

    fn look(&self, path: &Path, size: &Size, room: (i32, i32)) -> Inside {
        let Some(body) = read_body(path, &*self.vault) else {
            return Inside::Lines(vec!["This clip can't be read".into()]);
        };
        if let Some(text) = text_of(&body) {
            let fonts = Fonts::new(size, false);
            return Inside::Lines(wrap(&text, LINES, |line, right| fonts.fits(Face::inside(right), line, room.0)));
        }
        match picture_of(&body) {
            Some(p) => {
                let to = fit(p.size(), (room.0.max(1) as u32, room.1.max(1) as u32));
                Inside::Picture(scale(p.size(), |x, y| p.color(x, y), to))
            }
            None => Inside::Lines(vec!["No preview for this kind of picture".into()]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_a_window_of_file_explorer_or_the_desktop() {
        assert!(["CabinetWClass", "ExploreWClass", "Progman", "WorkerW"].iter().all(|class| folder(class)));
        assert!(!folder("Notepad") && !folder("Chrome_WidgetWin_1") && !folder(""));
    }
}
