//! Lays the panel out and draws it. Everything is a multiple of the font cell.

use crate::{
    canvas::{Bits, Canvas},
    card::{COLUMNS, stamp},
    clip::{BREAK, Kind},
    deck::{Card, Deck, Spot},
    font::{self, Face},
    panel::{Armed, Key, Panel},
    text::{cells, right_to_left},
};

/// Palette. Black, bone and one red.
pub const COLORS: [[u8; 3]; 8] = [
    [0x00, 0x00, 0x00],
    [0xe9, 0xe1, 0xcc],
    [0x8d, 0x86, 0x74],
    [0x5d, 0x57, 0x49],
    [0x38, 0x35, 0x2d],
    [0x1c, 0x1a, 0x16],
    [0xc9, 0xc0, 0xa9],
    [0xd9, 0x4a, 0x2b],
];
pub const BLACK: u8 = 0;
pub const BONE: u8 = 1;
pub const DIM: u8 = 2;
const MID: u8 = 3;
pub const FAINT: u8 = 4;
const SOOT: u8 = 5;
pub const TAN: u8 = 6;
const RED: u8 = 7;

/// Pins with a function key. An XT keyboard had ten.
pub const KEYS: usize = 10;
/// Room for a picture in the list.
pub const THUMB: (u32, u32) = (144, 80);

pub struct Size {
    pub w: i32,
    pub cw: i32,
    pub ch: i32,
    face: Face,
    times: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub spot: Spot,
    pub y: i32,
    pub h: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub h: i32,
    pub rows: Vec<Row>,
    /// The line between pins and recent clips.
    rule: Option<i32>,
}

/// Text the built in font cannot do. Windows draws it on top afterwards.
#[derive(Clone, Debug, PartialEq)]
pub struct Foreign {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub text: String,
    pub color: u8,
    pub back: u8,
    pub right_to_left: bool,
}

/// The inside of a clip, for the look key.
pub enum Inside {
    Loading,
    Lines(Vec<String>),
    Picture(Bits),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Card(Spot),
    Key(Key),
}

impl Size {
    pub fn new(dpi: u32) -> Size {
        let (face, times) = font::pick(16 * dpi as i32 / 96);
        let (cw, ch) = (face.w * times, face.h * times);
        Size { w: 72 * cw, cw, ch, face, times }
    }

    /// A quarter of a line.
    pub fn unit(&self) -> i32 {
        self.ch / 4
    }

    /// From one hole to the next.
    fn pitch(&self) -> i32 {
        (self.ch * 3 + 8) / 16
    }

    fn stamp_x(&self) -> i32 {
        6 * self.cw
    }

    fn text_x(&self) -> i32 {
        self.stamp_x() + COLUMNS as i32 * self.pitch() + 2 * self.cw
    }

    pub fn right(&self) -> i32 {
        self.w - 2 * self.cw
    }

    fn header(&self) -> i32 {
        10 * self.unit() + 1
    }

    pub fn footer(&self) -> i32 {
        8 * self.unit() + 1
    }

    fn pin_h(&self) -> i32 {
        5 * self.unit()
    }

    fn plain_h(&self) -> i32 {
        (11 * self.unit()).max(12 * self.pitch() + 2 * self.unit())
    }

    fn row_h(&self, card: &Card) -> i32 {
        self.plain_h().max(card.head.thumb.h as i32 * self.zoom() + 2 * self.unit() + 2)
    }

    fn zoom(&self) -> i32 {
        (self.ch / 16).max(1)
    }

    pub fn text(&self, c: &mut Canvas, x: i32, y: i32, right: i32, text: &str, color: u8) -> i32 {
        c.text(x, y, right, &self.face, self.times, text, color)
    }

    /// Everything around the pins except the pins.
    fn pin_frame(&self) -> i32 {
        4 * self.unit() + 1
    }

    /// Pins shown at once. Recent clips get room for three rows before the pins get theirs.
    fn pins_shown(&self, count: usize, h: i32) -> usize {
        let left = h - self.header() - self.footer() - self.pin_frame() - 2 * self.unit() - 3 * 11 * self.unit();
        count.min(KEYS).min((left / self.pin_h()).max(1) as usize)
    }

    /// Cells across the panel when looking inside a clip, and lines down.
    pub fn inside(&self, h: i32) -> (i32, i32) {
        let room = h - self.header() - self.footer() - self.plain_h() - 6 * self.unit();
        ((self.right() - 2 * self.cw) / self.cw, room / self.ch)
    }
}

/// How tall the panel wants to be, with `room` as the limit.
pub fn height(deck: &Deck, size: &Size, room: i32) -> i32 {
    let u = size.unit();
    let mut h = size.header() + 2 * u + size.footer();
    if !deck.pins.is_empty() {
        h += size.pin_frame() + size.pins_shown(deck.pins.len(), room) as i32 * size.pin_h();
    }
    let mut rows = deck.recent.iter().take(9).map(|c| size.row_h(c)).peekable();
    if rows.peek().is_none() {
        h += 3 * size.ch;
    }
    for row in rows {
        if h + row > room {
            break;
        }
        h += row;
    }
    h.min(room)
}

/// Where the rows go. Scrolls the panel so the selected one is among them.
pub fn page(panel: &mut Panel, deck: &Deck, size: &Size, h: i32) -> Page {
    let u = size.unit();
    let (mut y, foot) = (size.header(), h - size.footer());
    let mut page = Page { h, rows: Vec::new(), rule: None };

    if let (true, Some(spot)) = (panel.look, panel.selected()) {
        page.rows.push(Row { spot, y: y + u, h: size.plain_h() });
        panel.page = size.inside(page.h).1.max(1) as usize;
        return page;
    }

    let (pins, sel) = (panel.pins.len(), panel.sel);
    if pins > 0 {
        let shown = size.pins_shown(pins, h);
        let top = &mut panel.top.0;
        if sel < pins {
            *top = (*top).clamp((sel + 1).saturating_sub(shown), sel);
        }
        *top = (*top).min(pins - shown);
        y += 2 * u;
        for i in &panel.pins[*top..*top + shown] {
            page.rows.push(Row { spot: Spot::Pin(*i), y, h: size.pin_h() });
            y += size.pin_h();
        }
        y += 2 * u;
        page.rule = Some(y);
        y += 1;
    }

    let tall: Vec<i32> = panel.recent.iter().map(|i| deck.get(Spot::Recent(*i)).map_or(0, |c| size.row_h(c))).collect();
    let room = foot - y - 2 * u;
    y += u;
    panel.top.1 = scroll(&tall, panel.top.1, sel.checked_sub(pins), room);
    let (before, bottom) = (page.rows.len(), y + room);
    for (i, h) in panel.recent.iter().zip(&tall).skip(panel.top.1) {
        if y + h > bottom {
            break;
        }
        page.rows.push(Row { spot: Spot::Recent(*i), y, h: *h });
        y += h;
    }
    panel.page = (page.rows.len() - before).max(1);
    page
}

/// The first row to show, so that `sel` fits and no room is wasted at the end.
fn scroll(tall: &[i32], top: usize, sel: Option<usize>, room: i32) -> usize {
    let used = |from: usize, to: usize| tall[from..to].iter().sum::<i32>();
    let mut top = top.min(tall.len().saturating_sub(1));
    if let Some(sel) = sel.filter(|s| *s < tall.len()) {
        top = top.min(sel);
        while top < sel && used(top, sel + 1) > room {
            top += 1;
        }
    }
    while top > 0 && used(top - 1, tall.len()) <= room {
        top -= 1;
    }
    top
}

/// Keeps the look view from scrolling past its last line.
pub fn clamp_look(panel: &mut Panel, inside: &Inside) {
    let lines = if let Inside::Lines(lines) = inside { lines.len() } else { 0 };
    panel.look_top = panel.look_top.min(lines.saturating_sub(panel.page));
}

pub fn hit(page: &Page, panel: &Panel, size: &Size, x: i32, y: i32) -> Option<Hit> {
    if let Some(row) = page.rows.iter().find(|r| (r.y..r.y + r.h).contains(&y)) {
        return (size.cw..size.w - size.cw).contains(&x).then_some(Hit::Card(row.spot));
    }
    if !(page.h - size.footer() + 1..page.h - size.unit()).contains(&y) {
        return None;
    }
    if panel.armed.is_some() || panel.note.is_some() {
        return None;
    }
    let mut at = size.right();
    for (label, key) in hints(panel).into_iter().rev() {
        let left = at - label.len() as i32 * size.cw;
        if (left..at).contains(&x) {
            return Some(Hit::Key(key));
        }
        at = left - 2 * size.cw;
    }
    None
}

/// What the other keys do right now. Also buttons.
fn hints(panel: &Panel) -> Vec<(&'static str, Key)> {
    let mut out = Vec::new();
    match panel.selected() {
        None => return out,
        Some(_) if panel.look => out.push(("left back", Key::Left)),
        Some(_) if panel.search.is_none() => out.push(("space look", Key::Char(' ', ' '))),
        Some(_) => out.push(("right look", Key::Right)),
    }
    out.push(match panel.selected() {
        Some(Spot::Pin(_)) => ("tab unpin", Key::Tab),
        _ => ("tab pin", Key::Tab),
    });
    out.push(("del remove", Key::Delete));
    out
}

pub fn draw(c: &mut Canvas, page: &Page, panel: &Panel, deck: &Deck, size: &Size, now: u64, inside: &Inside) -> Vec<Foreign> {
    let mut pen = Pen { c, size, foreign: Vec::new() };
    let (u, cw, ch) = (size.unit(), size.cw, size.ch);
    let (left, right, foot) = (2 * cw, size.right(), page.h - size.footer());

    pen.c.fill(0, 0, size.w, page.h, FAINT);
    pen.c.fill(1, 1, size.w - 2, page.h - 2, BLACK);

    pen.text(left, 3 * u, right, "chad", BONE);
    let all = deck.pins.len() + deck.recent.len();
    let count = match (&panel.search, all) {
        (Some(_), _) => format!("{} of {all}", panel.pins.len() + panel.recent.len()),
        (_, 1) => "1 card".into(),
        _ => format!("{all} cards"),
    };
    pen.text(right - count.len() as i32 * cw, 3 * u, right, &count, DIM);
    pen.ruler(size.header() - 1);

    for row in &page.rows {
        if let Some(card) = deck.get(row.spot) {
            pen.card(row, card, panel, now);
        }
    }
    if let Some(y) = page.rule {
        pen.c.fill(left, y, right - left, 1, FAINT);
    }
    if page.rows.is_empty() {
        let words = if panel.search.is_some() { "no card has that" } else { "nothing here yet, copy something" };
        pen.text(size.text_x(), page.rule.unwrap_or(size.header()) + 1 + ch, right, words, DIM);
    } else if panel.look {
        let row = page.rows[0];
        pen.inside(row.y + row.h + 3 * u, foot - 2 * u, inside, panel);
    }

    pen.c.fill(left, foot, right - left, 1, FAINT);
    pen.prompt(foot + 1 + 2 * u, panel, deck);
    pen.foreign
}

struct Pen<'a> {
    c: &'a mut Canvas,
    size: &'a Size,
    foreign: Vec<Foreign>,
}

impl Pen<'_> {
    fn text(&mut self, x: i32, y: i32, right: i32, text: &str, color: u8) -> i32 {
        self.size.text(self.c, x, y, right, text, color)
    }

    /// Any text at all, cut with an ellipsis when it is too long. Returns where it ended.
    fn line(&mut self, mut x: i32, y: i32, right: i32, text: &str, [color, dim, back]: [u8; 3]) -> i32 {
        let (cw, h) = (self.size.cw, self.size.ch);
        let Some(cells) = cells(text) else {
            self.foreign.push(Foreign { x, y, w: right - x, h, text: text.into(), color, back, right_to_left: right_to_left(text) });
            return right;
        };
        let room = (right - x) / cw;
        let long = cells.iter().map(|c| c.width).sum::<i32>() > room;
        let end = x + (if long { room - 1 } else { room }) * cw;
        for cell in cells {
            let w = cell.width * cw;
            if x + w > end {
                break;
            }
            if cell.known {
                self.text(x, y, right, cell.c.encode_utf8(&mut [0; 4]), if cell.c == BREAK { dim } else { color });
            } else {
                self.foreign.push(Foreign { x, y, w, h, text: cell.c.into(), color, back, right_to_left: false });
            }
            x += w;
        }
        if long { self.text(x, y, right, "\u{2026}", dim) } else { x }
    }

    /// A tick for every column of text, longer at five and ten.
    fn ruler(&mut self, y: i32) {
        let (left, right, tick) = (2 * self.size.cw, self.size.right(), self.size.zoom());
        self.c.fill(left, y, right - left, 1, FAINT);
        for (i, x) in (self.size.text_x()..right).step_by(self.size.cw as usize).enumerate() {
            let (tall, color) = match i % 10 {
                0 => (6, DIM),
                5 => (4, FAINT),
                _ => (2, FAINT),
            };
            self.c.fill(x, y - tall * tick, tick, tall * tick, color);
        }
    }

    fn card(&mut self, row: &Row, card: &Card, panel: &Panel, now: u64) {
        let size = self.size;
        let (u, cw, ch) = (size.unit(), size.cw, size.ch);
        let picked = panel.selected() == Some(row.spot);
        let pin = matches!(row.spot, Spot::Pin(_)) && !panel.look;
        if picked {
            let cut = if pin { 2 * u } else { 3 * u };
            self.c.fill(cw, row.y, size.w - 2 * cw, row.h, BONE);
            for i in 0..cut {
                self.c.fill(cw, row.y + i, cut - i, 1, BLACK);
            }
        }
        let [ink, dim, back] = if picked { [BLACK, MID, BONE] } else { [BONE, DIM, BLACK] };

        let (label, color) = match row.spot {
            Spot::Pin(_) if card.slot as usize <= KEYS => (format!("F{}", card.slot), if picked { ink } else { RED }),
            Spot::Recent(i) if i < 9 && panel.search.is_none() => ((i + 1).to_string(), ink),
            _ => (String::new(), ink),
        };
        let label_x = 5 * cw - label.len() as i32 * cw;

        let holes = stamp(&card.head.line);
        let (x, text_x, right) = (size.stamp_x(), size.text_x(), size.right());
        if pin {
            let step = size.zoom();
            self.text(label_x, row.y + ch / 8, right, &label, color);
            self.stamp(x, row.y + (row.h - 12 * step) / 2, step, &holes, if picked { ink } else { DIM }, None);
            self.line(text_x, row.y + ch / 8, right, &card.head.line, [ink, dim, back]);
            return;
        }

        let y = row.y + u + ch / 8;
        self.text(label_x, y, right, &label, color);
        self.stamp(x, row.y + u, size.pitch(), &holes, ink, Some(if picked { TAN } else { SOOT }));
        let mut text_x = text_x;
        let thumb = &card.head.thumb;
        if thumb.w > 0 && !panel.look {
            let (zoom, top) = (size.zoom(), row.y + u + 1);
            let (w, h) = (thumb.w as i32 * zoom, thumb.h as i32 * zoom);
            self.c.fill(text_x - 1, top - 1, w + 2, h + 2, if picked { BLACK } else { FAINT });
            self.c.bits(text_x, top, thumb, zoom, BONE, BLACK);
            text_x += THUMB.0 as i32 * zoom + 2 * cw;
        }
        self.line(text_x, y, right, &card.head.line, [ink, dim, back]);
        self.line(text_x, y + ch + ch / 16, right, &about(card, now), [dim, dim, back]);
    }

    /// The holes. `step` is how far apart the rows are, `blank` is what an unpunched spot looks like.
    fn stamp(&mut self, x: i32, y: i32, step: i32, holes: &[u16; COLUMNS], ink: u8, blank: Option<u8>) {
        let pitch = self.size.pitch();
        let gap = |n: i32| (n - (n / 3).max(1)).max(1);
        for (i, column) in holes.iter().enumerate() {
            for row in 0..12 {
                let punched = column & (0x800 >> row) != 0;
                if let Some(color) = if punched { Some(ink) } else { blank } {
                    self.c.fill(x + i as i32 * pitch, y + row * step, gap(pitch), gap(step), color);
                }
            }
        }
    }

    fn inside(&mut self, top: i32, bottom: i32, inside: &Inside, panel: &Panel) {
        let (left, right, ch) = (2 * self.size.cw, self.size.right(), self.size.ch);
        match inside {
            Inside::Loading => {}
            Inside::Lines(lines) => {
                for (i, line) in lines.iter().skip(panel.look_top).take(((bottom - top) / ch).max(0) as usize).enumerate() {
                    self.line(left, top + i as i32 * ch, right, line, [BONE, DIM, BLACK]);
                }
            }
            Inside::Picture(bits) => {
                let (w, h) = (bits.w as i32, bits.h as i32);
                self.c.bits((self.size.w - w) / 2, top + (bottom - top - h) / 2, bits, 1, BONE, BLACK);
            }
        }
    }

    fn prompt(&mut self, y: i32, panel: &Panel, deck: &Deck) {
        let (cw, right) = (self.size.cw, self.size.right());
        let typed = panel.search.as_deref().unwrap_or("");
        let end = self.line(2 * cw, y, right, "/", [DIM; 3]) + cw;
        let end = if typed.is_empty() { end } else { self.line(end, y, right - cw, typed, [BONE, DIM, BLACK]) };
        self.c.fill(end, y, cw, self.size.ch, BONE);

        let (words, color) = match (panel.armed, &panel.note) {
            (Some(Armed::RemovePin), _) => ("del again removes this pin".into(), RED),
            (Some(Armed::Clear), _) => (format!("shift+del again clears {} cards", deck.recent.len()), RED),
            (None, Some(note)) => (note.clone(), RED),
            (None, None) => (hints(panel).iter().map(|h| h.0).collect::<Vec<_>>().join("  "), MID),
        };
        let x = right - words.len() as i32 * cw;
        if x > end + 2 * cw {
            self.text(x, y, right, &words, color);
        }
    }
}

pub fn age(now: u64, at: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    match (minutes, minutes / 60, minutes / 1440) {
        (0, ..) => "now".into(),
        (m, 0, _) => format!("{m}m"),
        (_, h, 0) => format!("{h}h"),
        (.., d @ 1..14) => format!("{d}d"),
        (.., d @ 14..365) => format!("{}w", d / 7),
        (.., d) => format!("{}y", d / 365),
    }
}

/// The second line of a card.
pub fn about(card: &Card, now: u64) -> String {
    let head = &card.head;
    let size = match head.kind {
        Kind::Text if head.lines > 1 => format!("{} lines", head.lines),
        Kind::Text if head.size > 200 => format!("{} characters", head.size),
        Kind::Text | Kind::Image => String::new(),
        // the search text is the path in lower case, which is good enough here
        Kind::Files => head.hay.split_once(' ').map_or(&*head.hay, |h| h.0).rsplit_once('\\').map_or(String::new(), |p| p.0.into()),
    };
    [head.from.clone(), age(now, card.at), size].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clip::{Body, Head},
        deck::{tests::{Temp, Toy, add, open}, write},
    };

    const DPI: [u32; 7] = [96, 120, 144, 168, 192, 240, 288];

    fn deck(t: &Temp, pins: usize, recent: usize) -> Deck {
        let mut d = open(t);
        for i in 0..pins {
            add(&mut d, t, &format!("pin {i}"), i as u64 + 1);
            d.pin(0).unwrap();
        }
        for i in 0..recent {
            if i % 5 == 4 {
                let head = Head::image((1920, 1080 + i as u32), &[i as u8], Bits::new(142, 80), "paint");
                let card = write(&t.0, &Toy, head, &Body::default(), 1000 + i as u64).unwrap();
                d.insert(card);
            } else {
                add(&mut d, t, &format!("recent {i}"), 1000 + i as u64);
            }
        }
        d
    }

    fn shown(p: &mut Panel, d: &Deck, s: &Size, h: i32) -> Page {
        page(p, d, s, h)
    }

    #[test]
    fn rows_never_overlap_or_leave_the_panel() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        for dpi in DPI {
            let s = Size::new(dpi);
            let h = height(&d, &s, 40 * s.ch);
            assert!(h <= 40 * s.ch);
            let mut p = Panel::open(&d);
            for _ in 0..50 {
                let page = shown(&mut p, &d, &s, h);
                assert_eq!(page.h, h);
                assert!(page.rows.windows(2).all(|w| w[0].y + w[0].h <= w[1].y), "{dpi}");
                assert!(page.rows[0].y > 2 * s.ch && page.rows.iter().all(|r| r.y + r.h <= h - 2 * s.ch), "{dpi}");
                p.key(Key::Down, &d);
            }
        }
    }

    #[test]
    fn the_selected_card_is_always_in_view() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        let s = Size::new(96);
        let h = height(&d, &s, 640);
        let mut p = Panel::open(&d);
        for key in [Key::Down, Key::Up, Key::PageDown, Key::End, Key::Home].iter().flat_map(|k| [*k; 50]) {
            let page = shown(&mut p, &d, &s, h);
            assert!(page.rows.iter().any(|r| Some(r.spot) == p.selected()), "{key:?} {:?}", p.selected());
            p.key(key, &d);
        }
    }

    /// The whole point: a pile of pins must not push the recent clips out.
    #[test]
    fn many_pins_leave_room_for_recent_clips() {
        let t = Temp::new();
        let d = deck(&t, 40, 30);
        let s = Size::new(96);
        let h = height(&d, &s, 640);
        let mut p = Panel::open(&d);
        let page = shown(&mut p, &d, &s, h);
        let pins = page.rows.iter().filter(|r| matches!(r.spot, Spot::Pin(_))).count();
        assert_eq!(pins, 10);
        assert!(page.rows.len() - pins >= 5, "{}", page.rows.len() - pins);
        assert_eq!(page.rows[0].spot, Spot::Pin(0));
        assert_eq!(page.rows[10].spot, Spot::Recent(0));
    }

    #[test]
    fn it_is_only_as_tall_as_it_needs_to_be() {
        let s = Size::new(96);
        let (a, b) = (Temp::new(), Temp::new());
        let (empty, few) = (deck(&a, 0, 0), deck(&b, 1, 2));
        let h = height(&empty, &s, 640);
        assert!(h < height(&few, &s, 640) && height(&few, &s, 640) < 640);
        assert!(shown(&mut Panel::open(&empty), &empty, &s, h).rows.is_empty());
    }

    #[test]
    fn a_short_screen_still_shows_something() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        let s = Size::new(96);
        let h = height(&d, &s, 400);
        let mut p = Panel::open(&d);
        let page = shown(&mut p, &d, &s, h);
        assert!(h <= 400);
        assert!(page.rows.iter().filter(|r| matches!(r.spot, Spot::Recent(_))).count() >= 2);
    }

    #[test]
    fn a_click_lands_on_the_card_under_it() {
        let t = Temp::new();
        let d = deck(&t, 3, 6);
        let s = Size::new(120);
        let h = height(&d, &s, 40 * s.ch);
        let mut p = Panel::open(&d);
        let page = shown(&mut p, &d, &s, h);
        for r in &page.rows {
            assert_eq!(hit(&page, &p, &s, s.w / 2, r.y), Some(Hit::Card(r.spot)));
            assert_eq!(hit(&page, &p, &s, s.w / 2, r.y + r.h - 1), Some(Hit::Card(r.spot)));
        }
        assert_eq!(hit(&page, &p, &s, s.w / 2, 2), None);
        assert_eq!(hit(&page, &p, &s, s.w / 2, h - 1), None);
    }

    #[test]
    fn the_hints_can_be_clicked() {
        let t = Temp::new();
        let d = deck(&t, 1, 1);
        let s = Size::new(96);
        let h = height(&d, &s, 640);
        let mut p = Panel::open(&d);
        let page = shown(&mut p, &d, &s, h);
        let keys: Vec<Key> = (0..s.w).filter_map(|x| match hit(&page, &p, &s, x, h - s.ch) { Some(Hit::Key(k)) => Some(k), _ => None }).collect();
        for k in [Key::Char(' ', ' '), Key::Tab, Key::Delete] {
            assert!(keys.contains(&k), "{k:?}");
        }
    }

    #[test]
    fn draws_every_kind_of_clip_at_every_scale() {
        let t = Temp::new();
        let mut d = deck(&t, 3, 6);
        for (i, text) in ["\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}", "\u{4e2d}\u{6587} mixed", &"long ".repeat(100), "\u{1f600}"].iter().enumerate() {
            add(&mut d, &t, text, 5000 + i as u64);
        }
        for dpi in DPI {
            let s = Size::new(dpi);
            let h = height(&d, &s, 40 * s.ch);
            let mut p = Panel::open(&d);
            let page = shown(&mut p, &d, &s, h);
            let mut c = Canvas::new(s.w, h);
            let foreign = draw(&mut c, &page, &p, &d, &s, 9000, &Inside::Loading);
            assert!(foreign.iter().any(|f| f.right_to_left && f.text.starts_with('\u{645}')));
            assert!(foreign.iter().any(|f| f.text == "\u{4e2d}" && f.w == 2 * s.cw));
            assert!(foreign.iter().all(|f| f.x > 0 && f.x + f.w <= s.w - s.cw && f.y + f.h <= h), "{dpi}");
            assert!(c.px.iter().all(|p| (*p as usize) < COLORS.len()));
        }
    }

    #[test]
    fn the_selected_card_is_light_and_has_its_corner_cut() {
        let t = Temp::new();
        let d = deck(&t, 0, 3);
        let s = Size::new(96);
        let h = height(&d, &s, 640);
        let mut p = Panel::open(&d);
        let page = shown(&mut p, &d, &s, h);
        let mut c = Canvas::new(s.w, h);
        draw(&mut c, &page, &p, &d, &s, 9000, &Inside::Loading);
        let at = |x: i32, y: i32| c.px[(y * c.stride + x) as usize];
        let (first, second) = (page.rows[0], page.rows[1]);
        assert_eq!(at(s.w / 2, first.y), BONE);
        assert_eq!(at(s.cw, first.y), BLACK);
        assert_eq!(at(s.cw, first.y + first.h - 1), BONE);
        assert_eq!(at(s.w - s.cw - 1, second.y + 1), BLACK);
    }

    #[test]
    fn looking_inside_stops_at_the_last_line() {
        let mut p = Panel::default();
        (p.look_top, p.page) = (usize::MAX, 10);
        clamp_look(&mut p, &Inside::Lines(vec![String::new(); 25]));
        assert_eq!(p.look_top, 15);
        clamp_look(&mut p, &Inside::Lines(vec![String::new(); 3]));
        assert_eq!(p.look_top, 0);
    }

    #[test]
    fn ages_read_like_a_person_would_say_them() {
        let min = 60_000;
        for (ms, want) in [(0, "now"), (44_000, "now"), (2 * min, "2m"), (59 * min, "59m"), (60 * min, "1h"), (23 * 60 * min, "23h"), (24 * 60 * min, "1d"), (13 * 1440 * min, "13d"), (14 * 1440 * min, "2w"), (400 * 1440 * min, "1y")] {
            assert_eq!(age(10_000_000_000_000 + ms, 10_000_000_000_000), want, "{ms}");
        }
        assert_eq!(age(5, 1000), "now");
    }

    #[test]
    fn the_second_line_says_only_what_is_worth_saying() {
        let card = |head| Card { head, at: 0, slot: 0, bytes: 0 };
        assert_eq!(about(&card(Head::text("hi", "firefox").unwrap()), 0), "firefox  now");
        assert_eq!(about(&card(Head::text("a\nb\nc", "code").unwrap()), 120_000), "code  2m  3 lines");
        assert_eq!(about(&card(Head::text(&"x".repeat(3412), "").unwrap()), 0), "now  3412 characters");
        assert_eq!(about(&card(Head::image((9, 9), &[0; 99], Bits::default(), "paint")), 0), "paint  now");
        assert_eq!(about(&card(Head::files(&["C:\\dir\\a.txt".into()], "explorer").unwrap()), 0), "explorer  now  c:\\dir");
    }
}
