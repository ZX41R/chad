//! Draws the panel with made up clips into a .ppm file. The picture in the README comes from here.
//!
//!   cargo run --example picture -- out.ppm [dpi] [keys]
//!
//! Keys are typed into the panel first: letters as they are, < and > for up and
//! down, = for the look key, ! for delete.

use chad::{
    canvas::Canvas,
    clip::{Body, Head},
    deck::{Deck, Vault, write},
    dither::{dither, fit},
    panel::{Key, Panel},
    text::wrap,
    view::{self, COLORS, Inside, Size, THUMB},
};
use std::{io::Write, sync::Arc};

struct Open;

impl Vault for Open {
    fn lock(&self, plain: &[u8]) -> Option<Vec<u8>> {
        Some(plain.to_vec())
    }
    fn unlock(&self, locked: &[u8]) -> Option<Vec<u8>> {
        Some(locked.to_vec())
    }
}

const NOW: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;

const PINS: &[&str] = &[
    "ssh root@10.0.0.4 -p 2222",
    "SELECT id, email FROM users WHERE id = 7;",
    "docker compose up -d --build",
    "-----BEGIN PUBLIC KEY-----",
];

const RECENT: &[(&str, &str, u64)] = &[
    ("C:\\Windows\\System32\\drivers\\etc\\hosts", "explorer", 5 * 60),
    ("Le caf\u{e9} est pr\u{ea}t \u{e0} 8h", "notepad", 3 * 60),
    ("+213 555 01 23 45", "telegram", 61),
    ("for (i = 0; i < n; i++)\n    sum += a[i];\nreturn sum;", "code", 14),
    ("picture", "snippingtool", 11),
    ("0x7ffe0000", "windbg", 9),
    ("https://doc.rust-lang.org/std/", "firefox", 2),
    ("git push --force-with-lease origin main", "windowsterminal", 0),
];

/// A lit ball over a floor, so there is a picture to show without borrowing one.
fn ball(x: u32, y: u32) -> u8 {
    let (x, y) = ((x as f32 - 800.0) / 330.0, (y as f32 - 400.0) / 330.0);
    let r = x * x + y * y;
    if r < 1.0 {
        let z = (1.0 - r).sqrt();
        return ((-0.55 * x - 0.6 * y + 0.58 * z).max(0.03) * 255.0) as u8;
    }
    if y > 0.55 {
        let (sx, sy) = (x - 0.5, (y - 1.05) * 3.2);
        let shadow = (sx * sx * 0.6 + sy * sy).min(1.0);
        return (40.0 + 170.0 * shadow * (0.5 + 0.5 * (y - 0.55))) as u8;
    }
    (18.0 + 30.0 * (y + 1.2)) as u8
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dpi = args.get(2).map_or(96, |s| s.parse().unwrap());
    let dir = std::env::temp_dir().join(format!("chad-picture-{}", std::process::id()));
    let mut deck = Deck::open(&dir, Arc::new(Open)).unwrap();
    let add = |deck: &mut Deck, text: &str, from: &str, at: u64| {
        let head = match text {
            "picture" => {
                let size = (1600, 900);
                Head::image(size, &[0; 412_000], dither(size, ball, fit(size, THUMB)), from)
            }
            _ => Head::text(text, from).unwrap(),
        };
        deck.insert(write(&dir, &Open, head, &Body::default(), at).unwrap());
    };
    for (i, pin) in PINS.iter().enumerate() {
        add(&mut deck, pin, "", NOW - 9_999 * MIN + i as u64);
        deck.pin(0).unwrap();
    }
    for (text, from, minutes) in RECENT {
        add(&mut deck, text, from, NOW - minutes * MIN);
    }

    let size = Size::new(dpi);
    let h = view::height(&deck, &size, 40 * size.ch);
    let mut panel = Panel::open(&deck);
    view::page(&mut panel, &deck, &size, h);
    for c in args.get(3).map_or("", |s| s).chars() {
        let key = match c {
            '<' => Key::Up,
            '>' => Key::Down,
            '=' => Key::Right,
            '!' => Key::Delete,
            c => Key::Char(c, c),
        };
        panel.key(key, &deck);
    }
    let page = view::page(&mut panel, &deck, &size, h);
    let inside = match panel.selected().and_then(|s| deck.get(s)) {
        Some(card) if card.head.thumb.w > 0 => {
            let (w, lines) = size.inside(h);
            let room = ((w * size.cw) as u32, (lines * size.ch) as u32);
            Inside::Picture(dither((1600, 900), ball, fit((1600, 900), room)))
        }
        Some(card) => {
            let text = RECENT.iter().find(|r| Head::text(r.0, r.1).unwrap().same_as(&card.head)).map_or("", |r| r.0);
            Inside::Lines(wrap(text, size.inside(h).0, 5000))
        }
        None => Inside::Loading,
    };
    let mut canvas = Canvas::new(size.w, h);
    view::draw(&mut canvas, &page, &panel, &deck, &size, NOW, &inside);
    std::fs::remove_dir_all(&dir).unwrap();

    let mut out = format!("P6\n{} {h}\n255\n", size.w).into_bytes();
    for row in canvas.px.chunks(canvas.stride as usize) {
        row[..size.w as usize].iter().for_each(|p| out.extend(COLORS[*p as usize]));
    }
    std::fs::File::create(&args[1]).unwrap().write_all(&out).unwrap();
}
