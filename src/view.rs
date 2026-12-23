//! Lays the panel out and says what goes where. It looks like a menu in Windows 11.

use crate::{
    clip::Kind,
    deck::{Card, Deck, Spot},
    image::{Image, fit},
    panel::{Armed, Key, Panel},
    place::Rect,
    text::right_to_left,
};
use std::borrow::Cow;

/// Pins with a function key. An XT keyboard had ten.
pub const KEYS: usize = 10;

/// On the button that pastes a text without its formatting.
const PLAIN: &str = "Aa";

/// Colours as 0xRRGGBB, the ones Windows has for its own menus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub back: u32,
    /// Between the groups and around everything.
    pub line: u32,
    pub ink: u32,
    pub dim: u32,
    /// Behind the selected row, and what is written on that.
    pub pick: u32,
    pub picked: u32,
    pub alert: u32,
}

pub const DARK: Theme = Theme { back: 0x2c2c2c, line: 0x454545, ink: 0xffffff, dim: 0x9d9d9d, pick: 0x3d3d3d, picked: 0xffffff, alert: 0xff99a4 };
pub const LIGHT: Theme = Theme { back: 0xf9f9f9, line: 0xd6d6d6, ink: 0x1a1a1a, dim: 0x6e6e6e, pick: 0xeaeaea, picked: 0x1a1a1a, alert: 0xc42b1c };

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Face {
    Text,
    Small,
    /// For looking inside, most of what gets copied in there is code.
    Mono,
    /// The icons Windows has as a font.
    Glyph,
}

impl Face {
    /// For a line inside a clip. The code font has no Arabic, and what Windows takes
    /// instead comes out tiny.
    pub fn inside(right_to_left: bool) -> Face {
        if right_to_left { Face::Text } else { Face::Mono }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Middle,
}

/// Something to draw. Text goes on top of everything else.
#[derive(Clone, Debug, PartialEq)]
pub enum Item<'a> {
    Fill(Rect, u32),
    Round(Rect, f32, u32),
    Picture(Rect, f32, &'a Image),
    Text { at: Rect, face: Face, color: u32, side: Side, text: Cow<'a, str> },
}

/// How wide a text comes out.
pub type Ruler<'a> = dyn Fn(Face, &str) -> i32 + 'a;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    dpi: i32,
    pub w: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub spot: Spot,
    pub at: Rect,
    /// The button for pasting without formatting. Only text has one.
    pub plain: Option<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub h: i32,
    pub rows: Vec<Row>,
    /// The lines between the groups.
    lines: Vec<i32>,
    /// Scroll bars, for whatever has more than fits.
    bars: Vec<Rect>,
    /// What the other keys do right now. Also buttons.
    hints: Vec<(Rect, &'static str, Key)>,
}

/// The inside of a clip, for the look key.
pub enum Inside {
    Loading,
    Lines(Vec<String>),
    Picture(Image),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Card(Spot),
    /// The plain text button of that card.
    Plain(Spot),
    Key(Key),
}

pub struct View<'a> {
    pub deck: &'a Deck,
    pub panel: &'a Panel,
    pub size: &'a Size,
    pub theme: &'a Theme,
    pub inside: &'a Inside,
    /// What is under the mouse. Buttons light up.
    pub hot: Option<Hit>,
    pub now: u64,
    pub ruler: &'a Ruler<'a>,
    /// The cards are not there yet.
    pub loading: bool,
}

impl Size {
    pub fn new(dpi: u32) -> Size {
        let size = Size { dpi: dpi as i32, w: 0 };
        Size { w: size.px(400), ..size }
    }

    /// What is `n` pixels at 100 percent.
    pub fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }

    /// Room for the inside of a clip.
    pub fn inside(&self, h: i32) -> Rect {
        let top = self.edge() + self.row() + self.split() + self.px(4);
        Rect { left: self.side(), top, right: self.w - self.side(), bottom: (h - self.foot() - self.px(2)).max(top) }
    }

    /// How tall a picture is in the list.
    pub fn thumb(&self) -> i32 {
        self.px(46)
    }

    fn edge(&self) -> i32 {
        self.px(4)
    }

    /// Left of the icons and right of the keys.
    fn side(&self) -> i32 {
        self.px(14)
    }

    /// Left of the text.
    fn text(&self) -> i32 {
        self.px(42)
    }

    fn row(&self) -> i32 {
        self.px(30)
    }

    fn row_h(&self, card: &Card) -> i32 {
        if card.head.thumb.is_some() { self.thumb() + self.px(10) } else { self.row() }
    }

    /// The plain text button in a row, left of its key.
    fn plain(&self, row: Rect, ruler: &Ruler) -> Rect {
        let (w, h) = (ruler(Face::Text, PLAIN) + 2 * self.px(6), self.px(24));
        Rect::new(self.w - self.text() - w, row.top + (row.h() - h) / 2, w, h)
    }

    /// Room for a line between two groups.
    fn split(&self) -> i32 {
        self.px(9)
    }

    fn foot(&self) -> i32 {
        self.px(41)
    }

    /// Pins shown at once. The first three recent clips get their room before the pins do.
    fn pins_shown(&self, deck: &Deck, h: i32) -> usize {
        let split = if deck.recent.is_empty() { 0 } else { self.split() };
        let recent: i32 = deck.recent.iter().take(3).map(|c| self.row_h(c)).sum();
        let left = h - self.edge() - self.foot() - split - recent;
        deck.pins.len().min(KEYS).min((left / self.row()).max(1) as usize)
    }

    /// From one line to the next in there.
    pub fn line(&self) -> i32 {
        self.px(18)
    }
}

/// How tall the panel wants to be, with `room` as the limit.
pub fn height(deck: &Deck, look: bool, size: &Size, room: i32) -> i32 {
    let mut h = size.edge() + size.foot();
    h += size.pins_shown(deck, room) as i32 * size.row();
    h += match (deck.pins.is_empty(), deck.recent.is_empty()) {
        (true, true) => 3 * size.row(),
        (false, false) => size.split(),
        _ => 0,
    };
    for row in deck.recent.iter().take(9).map(|c| size.row_h(c)) {
        if h + row > room {
            break;
        }
        h += row;
    }
    if look { h.max(size.px(340)) } else { h }.min(room)
}

/// Where everything goes. Scrolls the panel so the selected row is among the shown ones.
pub fn page(panel: &mut Panel, deck: &Deck, size: &Size, h: i32, ruler: &Ruler) -> Page {
    let (mut y, foot, half) = (size.edge(), h - size.foot(), size.split() / 2);
    let mut page = Page { h, rows: Vec::new(), lines: vec![foot + half], bars: Vec::new(), hints: hints(panel, size, h, ruler) };

    if let (true, Some(spot)) = (panel.look, panel.selected()) {
        page.rows.push(Row { spot, at: Rect::new(0, y, size.w, size.row()), plain: None });
        page.lines.push(y + size.row() + half);
        panel.page = (size.inside(h).h() / size.line()).max(1) as usize;
        return page;
    }

    let row = |spot: Spot, y: i32, h: i32| {
        let at = Rect::new(0, y, size.w, h);
        let text = deck.get(spot).is_some_and(|c| c.head.kind == Kind::Text);
        Row { spot, at, plain: text.then(|| size.plain(at, ruler)) }
    };
    let (pins, sel) = (panel.pins.len(), panel.sel);
    if pins > 0 {
        let shown = size.pins_shown(deck, h).min(pins);
        let top = &mut panel.top.0;
        if sel < pins {
            *top = (*top).clamp((sel + 1).saturating_sub(shown), sel);
        }
        *top = (*top).min(pins - shown);
        let tall = |rows: usize| rows as i32 * size.row();
        page.bars.extend(bar(size, (y, y + tall(shown)), tall(*top), tall(shown), tall(pins)));
        for i in &panel.pins[*top..*top + shown] {
            page.rows.push(row(Spot::Pin(*i), y, size.row()));
            y += size.row();
        }
        if !panel.recent.is_empty() {
            page.lines.push(y + half);
            y += size.split();
        }
    }

    let tall: Vec<i32> = panel.recent.iter().map(|i| deck.get(Spot::Recent(*i)).map_or(0, |c| size.row_h(c))).collect();
    panel.top.1 = scroll(&tall, panel.top.1, sel.checked_sub(pins), foot - y);
    let (before, start) = (page.rows.len(), y);
    for (i, h) in panel.recent.iter().zip(&tall).skip(panel.top.1) {
        if y + h > foot {
            break;
        }
        page.rows.push(row(Spot::Recent(*i), y, *h));
        y += h;
    }
    page.bars.extend(bar(size, (start, foot), tall[..panel.top.1].iter().sum(), y - start, tall.iter().sum()));
    panel.page = (page.rows.len() - before).max(1);
    page
}

/// A thin bar on the right. `above` is what is hidden over the `shown` part of `all`, in pixels.
fn bar(size: &Size, (top, bottom): (i32, i32), above: i32, shown: i32, all: i32) -> Option<Rect> {
    let room = bottom - top - size.px(4);
    if shown >= all || room <= 0 {
        return None;
    }
    let part = |n: i32, of: i32| (room as i64 * n as i64 / of as i64) as i32;
    let long = part(bottom - top, all).clamp(size.px(16).min(room), room);
    let down = part(above.min(all - shown), all - shown) * (room - long) / room;
    Some(Rect::new(size.w - size.edge(), top + size.px(2) + down, size.px(2), long))
}

fn hints(panel: &Panel, size: &Size, h: i32, ruler: &Ruler) -> Vec<(Rect, &'static str, Key)> {
    let Some(spot) = panel.selected().filter(|_| panel.armed.is_none() && panel.note.is_none()) else { return Vec::new() };
    let look = match panel.search {
        _ if panel.look => ("Left back", Key::Left),
        None => ("Space look", Key::Char(' ', ' ')),
        // space is part of what gets typed
        Some(_) => ("Right look", Key::Right),
    };
    let pin = if matches!(spot, Spot::Pin(_)) { "Tab unpin" } else { "Tab pin" };
    let pad = size.px(6);
    let mut right = size.w - size.side() + pad;
    let place = |(label, key)| {
        let w = ruler(Face::Small, label) + 2 * pad;
        right -= w;
        (Rect::new(right, h - size.px(32), w, size.px(24)), label, key)
    };
    [("Del remove", Key::Delete), (pin, Key::Tab), look].map(place).into()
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

pub fn hit(page: &Page, x: i32, y: i32) -> Option<Hit> {
    let row = page.rows.iter().find(|r| r.at.has(x, y)).map(|r| match r.plain {
        Some(plain) if plain.has(x, y) => Hit::Plain(r.spot),
        _ => Hit::Card(r.spot),
    });
    row.or_else(|| page.hints.iter().find(|h| h.0.has(x, y)).map(|h| Hit::Key(h.2)))
}

impl<'a> View<'a> {
    pub fn draw(&self, page: &Page) -> Vec<Item<'a>> {
        let (size, theme) = (self.size, self.theme);
        let mut out = vec![Item::Fill(Rect::new(0, 0, size.w, page.h), theme.back)];
        out.extend(page.lines.iter().map(|y| Item::Fill(Rect::new(0, *y, size.w, size.px(1)), theme.line)));
        for row in &page.rows {
            if let Some(card) = self.deck.get(row.spot) {
                if self.panel.look { self.title(&mut out, row.at, card) } else { self.card(&mut out, row, card) }
            }
        }
        if page.rows.is_empty() {
            let words = match self.panel.search {
                _ if self.loading => "Reading your clips",
                Some(_) => "Nothing found",
                None => "Nothing here yet. Copy something.",
            };
            let at = Rect { left: size.side(), top: size.edge(), right: size.w - size.side(), bottom: page.h - size.foot() };
            out.push(text(at, Face::Text, theme.dim, Side::Middle, words));
        } else if self.panel.look {
            self.inside(&mut out, size.inside(page.h));
        }
        page.bars.iter().for_each(|at| self.bar(&mut out, *at));
        self.foot(&mut out, page);
        // Windows 11 draws the same line in the same place, but not without a graphics card
        let (w, h, one) = (size.w, page.h, size.px(1));
        let sides = [(0, 0, w, one), (0, h - one, w, one), (0, 0, one, h), (w - one, 0, one, h)];
        out.extend(sides.map(|(x, y, w, h)| Item::Fill(Rect::new(x, y, w, h), theme.line)));
        out
    }

    /// The colours for letters, on the selection or next to it.
    fn letters(&self, picked: bool) -> (u32, u32) {
        let Theme { ink, dim, picked: on_it, .. } = *self.theme;
        // a contrast theme brings its own, and there nothing is grey
        if picked && on_it != ink { (on_it, on_it) } else { (ink, dim) }
    }

    fn card(&self, out: &mut Vec<Item<'a>>, row: &Row, card: &'a Card) {
        let (size, theme, at) = (self.size, self.theme, row.at);
        let picked = self.panel.selected() == Some(row.spot);
        let (ink, dim) = self.letters(picked);
        if picked {
            let at = Rect { left: size.edge(), top: at.top + size.px(1), right: size.w - size.edge(), bottom: at.bottom - size.px(1) };
            out.push(Item::Round(at, size.px(4) as f32, theme.pick));
        }
        self.icon(out, at, card, dim);
        let (end, right) = (size.w - size.text(), size.w - size.side());
        let key = match row.spot {
            Spot::Pin(_) if card.slot as usize <= KEYS => format!("F{}", card.slot),
            Spot::Recent(i) if i < 9 && self.panel.search.is_none() => (i + 1).to_string(),
            _ => String::new(),
        };
        if !key.is_empty() {
            out.push(text(Rect { left: end, right, ..at }, Face::Small, dim, Side::Right, key));
        }
        let hovered = matches!(self.hot, Some(Hit::Card(s) | Hit::Plain(s)) if s == row.spot);
        let end = row.plain.filter(|_| hovered).map_or(end, |at| {
            let hot = self.hot == Some(Hit::Plain(row.spot));
            if hot {
                let side = size.px(24);
                let square = Rect::new(at.left + (at.w() - side) / 2, at.top + (at.h() - side) / 2, side, side);
                let background = if picked { theme.pick } else { theme.back };
                out.push(Item::Round(square, size.px(5) as f32, crate::image::mix(background, ink, 26)));
            }
            out.push(text(at, Face::Text, if hot { ink } else { dim }, Side::Middle, PLAIN));
            at.left - size.px(8)
        });
        let line = Rect { left: size.text(), right: end, ..at };
        let Some(thumb) = &card.head.thumb else {
            return out.push(text(line, Face::Text, ink, Side::Left, &*card.head.line));
        };
        let tall = size.thumb();
        let (w, h) = fit((thumb.w, thumb.h), (3 * tall as u32, tall as u32));
        let (w, h) = (w as i32, h as i32);
        out.push(Item::Picture(Rect::new(line.left, at.top + (at.h() - h) / 2, w, h), size.px(3) as f32, thumb));
        let left = line.left + w.max(tall) + size.px(10);
        out.push(text(Rect { left, ..line }, Face::Small, dim, Side::Left, &*card.head.line));
    }

    /// The icon of the program, or a sign for what kind of clip it is.
    fn icon(&self, out: &mut Vec<Item<'a>>, row: Rect, card: &'a Card, color: u32) {
        let (size, side) = (self.size, self.size.px(16));
        let at = Rect::new(size.side(), row.top + (row.h() - side) / 2, side, side);
        if let Some(icon) = &card.head.icon {
            return out.push(Item::Picture(at, 0.0, icon));
        }
        let link = ["http://", "https://"].iter().any(|start| card.head.line.starts_with(start));
        let sign = match card.head.kind {
            Kind::Text if link => "\u{e71b}",
            Kind::Text => "\u{e8a5}",
            Kind::Image => "\u{e8b9}",
            Kind::Files => "\u{e8b7}",
        };
        let more = size.px(2);
        let at = Rect { left: at.left - more, top: at.top - more, right: at.right + more, bottom: at.bottom + more };
        out.push(text(at, Face::Glyph, color, Side::Middle, sign));
    }

    /// The first line when looking inside.
    fn title(&self, out: &mut Vec<Item<'a>>, at: Rect, card: &'a Card) {
        self.icon(out, at, card, self.theme.dim);
        let name = match card.head.kind {
            _ if !card.head.from.is_empty() => &card.head.from,
            Kind::Text => "Text",
            Kind::Image => "Picture",
            Kind::Files => "Files",
        };
        let (about, right) = (about(card, self.now), self.size.w - self.size.side());
        let middle = (right - (self.ruler)(Face::Small, &about) - self.size.px(12)).max(self.size.text());
        out.push(text(Rect { left: self.size.text(), right: middle, ..at }, Face::Text, self.theme.ink, Side::Left, name));
        out.push(text(Rect { left: middle, right, ..at }, Face::Small, self.theme.dim, Side::Right, about));
    }

    fn inside(&self, out: &mut Vec<Item<'a>>, at: Rect) {
        match self.inside {
            Inside::Loading => {}
            Inside::Lines(lines) => {
                let (tall, first, shown) = (self.size.line(), self.panel.look_top, self.panel.page);
                for (i, line) in lines.iter().skip(first).take(shown).enumerate() {
                    let at = Rect::new(at.left, at.top + i as i32 * tall, at.w(), tall);
                    let right = right_to_left(line);
                    let side = if right { Side::Right } else { Side::Left };
                    out.push(text(at, Face::inside(right), self.theme.ink, side, &**line));
                }
                let px = |lines: usize| lines as i32 * tall;
                if let Some(bar) = bar(self.size, (at.top, at.bottom), px(first), px(shown), px(lines.len())) {
                    self.bar(out, bar);
                }
            }
            Inside::Picture(image) => {
                let (w, h) = fit((image.w, image.h), (at.w().max(1) as u32, at.h().max(1) as u32));
                let (w, h) = (w as i32, h as i32);
                out.push(Item::Picture(Rect::new(at.left + (at.w() - w) / 2, at.top + (at.h() - h) / 2, w, h), 0.0, image));
            }
        }
    }

    fn bar(&self, out: &mut Vec<Item<'a>>, at: Rect) {
        out.push(Item::Round(at, at.w() as f32 / 2.0, self.theme.dim));
    }

    /// What is being typed, and what the other keys do. A note is more important than both.
    fn foot(&self, out: &mut Vec<Item<'a>>, page: &Page) {
        let (size, theme, panel) = (self.size, self.theme, self.panel);
        let (left, right, top) = (size.side(), size.w - size.side(), page.h - size.px(32));
        let line = |left: i32, right: i32| Rect { left, top, right, bottom: top + size.px(24) };

        let mut end = right;
        for (at, label, key) in &page.hints {
            let hot = self.hot == Some(Hit::Key(*key));
            if hot {
                out.push(Item::Round(*at, size.px(4) as f32, theme.pick));
            }
            out.push(text(*at, Face::Small, self.letters(hot).1, Side::Middle, *label));
            end = end.min(at.left);
        }
        let note: Option<Cow<'a, str>> = match (panel.armed, &panel.note) {
            (Some(Armed::RemovePin), _) => Some("Del again removes this pin".into()),
            (Some(Armed::Clear), _) if self.deck.recent.len() == 1 => Some("Shift+Del again clears 1 clip".into()),
            (Some(Armed::Clear), _) => Some(format!("Shift+Del again clears {} clips", self.deck.recent.len()).into()),
            (None, note) => note.as_deref().map(Cow::from),
        };
        let Some(typed) = &panel.search else {
            return out.push(match note {
                Some(note) => text(line(left, right), Face::Small, theme.alert, Side::Left, note),
                None => text(line(left, end), Face::Small, theme.dim, Side::Left, "Type to find"),
            });
        };
        if let Some(note) = note {
            end = (right - (self.ruler)(Face::Small, &note)).max((left + right) / 2);
            out.push(text(line(end, right), Face::Small, theme.alert, Side::Right, note));
        }
        // of a long one the end counts
        let (mut typed, end) = (typed.as_str(), end - size.px(12));
        while (self.ruler)(Face::Text, typed) > end - left - size.px(4) {
            typed = &typed[typed.chars().next().map_or(0, char::len_utf8)..];
        }
        let cursor = left + (self.ruler)(Face::Text, typed) + size.px(1);
        out.push(text(line(left, end), Face::Text, theme.ink, Side::Left, typed));
        out.push(Item::Fill(Rect::new(cursor, top + size.px(4), size.px(1), size.px(16)), theme.ink));
    }
}

fn text<'a>(at: Rect, face: Face, color: u32, side: Side, text: impl Into<Cow<'a, str>>) -> Item<'a> {
    Item::Text { at, face, color, side, text: text.into() }
}

pub fn age(now: u64, at: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    match (minutes, minutes / 60, minutes / 1440) {
        (0, ..) => "just now".into(),
        (m, 0, _) => format!("{m} min ago"),
        (_, h, 0) => format!("{h} h ago"),
        (.., 1) => "yesterday".into(),
        (.., d @ 2..14) => format!("{d} days ago"),
        (.., d @ 14..365) => format!("{} weeks ago", d / 7),
        (.., d @ 365..730) => format!("{} year ago", d / 365),
        (.., d) => format!("{} years ago", d / 365),
    }
}

/// What there is to say about a clip apart from what is in it.
pub fn about(card: &Card, now: u64) -> String {
    let head = &card.head;
    let more = match head.kind {
        Kind::Text if head.lines > 1 => format!(", {} lines", head.lines),
        Kind::Text if head.size > 200 => format!(", {} characters", head.size),
        Kind::Image if head.pixels.0 > 0 => format!(", {}", head.line),
        _ => String::new(),
    };
    age(now, card.at) + &more
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clip::{Body, Head},
        deck::{tests::{Temp, Toy, add, open}, write},
    };
    use std::sync::Arc;

    const DPI: [u32; 7] = [96, 120, 144, 168, 192, 240, 288];
    const MIN: u64 = 60_000;

    /// Six pixels for every letter.
    fn six(_: Face, text: &str) -> i32 {
        6 * text.chars().count() as i32
    }

    fn deck(t: &Temp, pins: usize, recent: usize) -> Deck {
        let mut d = open(t);
        for i in 0..pins {
            add(&mut d, t, &format!("pin {i}"), i as u64 + 1);
            d.pin(0).unwrap();
        }
        for i in 0..recent {
            if i % 5 == 4 {
                let thumb = Image { w: 82, h: 46, px: vec![0xff00_0000; 82 * 46] };
                let head = Head::image((1920, 1080 + i as u32), &[i as u8], Some(thumb), "Paint");
                let card = write(&t.0, &Toy, head, &Body::default(), 1000 + i as u64).unwrap();
                d.insert(card);
            } else {
                add(&mut d, t, &format!("recent {i}"), 1000 + i as u64);
            }
        }
        d
    }

    fn view<'a>(deck: &'a Deck, panel: &'a Panel, size: &'a Size, inside: &'a Inside) -> View<'a> {
        View { deck, panel, size, theme: &DARK, inside, hot: None, now: 10 * MIN, ruler: &six, loading: false }
    }

    /// The whole thing the way the app does it.
    fn shot(deck: &Deck, panel: &mut Panel, size: &Size, room: i32, inside: &Inside, see: impl Fn(&Page, &[Item])) {
        let h = height(deck, panel.look, size, room);
        let page = page(panel, deck, size, h, &six);
        see(&page, &view(deck, panel, size, inside).draw(&page));
    }

    fn words<'a>(items: &'a [Item<'_>]) -> Vec<&'a str> {
        items.iter().filter_map(|i| if let Item::Text { face, text, .. } = i { (*face != Face::Glyph).then_some(&**text) } else { None }).collect()
    }

    fn text(items: &[Item], wanted: &str) -> (Rect, u32, Side) {
        items.iter().find_map(|i| match i { Item::Text { at, color, side, text, .. } if text == wanted => Some((*at, *color, *side)), _ => None }).unwrap_or_else(|| panic!("no {wanted:?} in {:?}", words(items)))
    }

    fn place(item: &Item) -> Rect {
        match item {
            Item::Fill(at, _) | Item::Round(at, ..) | Item::Picture(at, ..) | Item::Text { at, .. } => *at,
        }
    }

    #[test]
    fn rows_never_overlap_or_leave_the_panel() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        for dpi in DPI {
            let s = Size::new(dpi);
            let h = height(&d, false, &s, s.px(640));
            assert!(h <= s.px(640));
            let mut p = Panel::open(&d);
            for _ in 0..50 {
                let page = page(&mut p, &d, &s, h, &six);
                assert_eq!(page.h, h);
                assert!(page.rows.windows(2).all(|w| w[0].at.bottom <= w[1].at.top), "{dpi}");
                assert!(page.rows[0].at.top >= 0 && page.rows.iter().all(|r| r.at.bottom <= h - s.px(37)), "{dpi}");
                p.key(Key::Down, &d);
            }
        }
    }

    #[test]
    fn the_selected_card_is_always_in_view() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        let s = Size::new(96);
        let h = height(&d, false, &s, 640);
        let mut p = Panel::open(&d);
        for key in [Key::Down, Key::Up, Key::PageDown, Key::End, Key::Home].iter().flat_map(|k| [*k; 50]) {
            let page = page(&mut p, &d, &s, h, &six);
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
        let mut p = Panel::open(&d);
        let page = page(&mut p, &d, &s, height(&d, false, &s, 640), &six);
        let pins = page.rows.iter().filter(|r| matches!(r.spot, Spot::Pin(_))).count();
        assert_eq!(pins, 10);
        assert!(page.rows.len() - pins >= 5, "{}", page.rows.len() - pins);
        assert_eq!((page.rows[0].spot, page.rows[10].spot), (Spot::Pin(0), Spot::Recent(0)));
    }

    #[test]
    fn it_is_only_as_tall_as_it_needs_to_be() {
        let s = Size::new(96);
        let (a, b, c) = (Temp::new(), Temp::new(), Temp::new());
        let (empty, few, pins) = (deck(&a, 0, 0), deck(&b, 1, 2), deck(&c, 2, 0));
        let tall = |d: &Deck| height(d, false, &s, 640);
        assert!(tall(&empty) < tall(&few) && tall(&few) < 200, "{} {}", tall(&empty), tall(&few));
        let rows = |d: &Deck| page(&mut Panel::open(d), d, &s, tall(d), &six);
        assert!(rows(&empty).rows.is_empty());
        // one line above the hints, one between pins and the rest if there is a rest
        assert_eq!((rows(&few).lines.len(), rows(&pins).lines.len()), (2, 1));
    }

    /// Right after setup there are pins and hardly anything else.
    #[test]
    fn everything_planned_for_is_there_and_nothing_stays_blank() {
        let s = Size::new(96);
        for (pins, recent) in [0, 1, 4, 10, 14].into_iter().flat_map(|p| [0, 1, 2, 5, 12].map(|r| (p, r))).skip(1) {
            let t = Temp::new();
            let d = deck(&t, pins, recent);
            for room in [300, 420, 500, 640, 2000] {
                let h = height(&d, false, &s, room);
                let page = page(&mut Panel::open(&d), &d, &s, h, &six);
                let shown = page.rows.iter().filter(|r| matches!(r.spot, Spot::Pin(_))).count();
                assert!(h <= room && page.rows.last().unwrap().at.bottom == h - s.foot(), "{pins} {recent} {room}: {h}");
                assert!(room < 2000 || (shown, page.rows.len() - shown) == (pins.min(10), recent.min(9)), "{pins} {recent}: {shown}");
            }
        }
    }

    #[test]
    fn a_short_screen_still_shows_something() {
        let t = Temp::new();
        let d = deck(&t, 14, 30);
        let s = Size::new(96);
        let h = height(&d, false, &s, 400);
        let page = page(&mut Panel::open(&d), &d, &s, h, &six);
        assert!(h <= 400);
        assert!(page.rows.iter().filter(|r| matches!(r.spot, Spot::Recent(_))).count() >= 2);
    }

    #[test]
    fn a_click_lands_on_the_card_under_it() {
        let t = Temp::new();
        let d = deck(&t, 3, 6);
        let s = Size::new(120);
        let h = height(&d, false, &s, 900);
        let page = page(&mut Panel::open(&d), &d, &s, h, &six);
        for r in &page.rows {
            assert_eq!(hit(&page, s.w / 2, r.at.top), Some(Hit::Card(r.spot)));
            assert_eq!(hit(&page, s.w / 2, r.at.bottom - 1), Some(Hit::Card(r.spot)));
        }
        assert_eq!((hit(&page, s.w / 2, 1), hit(&page, s.w / 2, h - 1), hit(&page, -5, page.rows[0].at.top)), (None, None, None));
    }

    /// Pins, recent clips and what a search finds, with a picture and files in between.
    #[test]
    fn every_text_and_nothing_else_has_a_plain_text_button() {
        let t = Temp::new();
        let mut d = deck(&t, 2, 5);
        d.insert(write(&t.0, &Toy, Head::files(&["C:\\recent".into()], "").unwrap(), &Body::default(), 5000).unwrap());
        // a picture that is pinned
        d.pin(1).unwrap();
        for (dpi, search) in DPI.into_iter().flat_map(|dpi| [(dpi, false), (dpi, true)]) {
            let s = Size::new(dpi);
            let mut p = Panel::open(&d);
            for c in if search { "recent" } else { "" }.chars() {
                p.key(Key::Char(c, c), &d);
            }
            shot(&d, &mut p, &s, s.px(640), &Inside::Loading, |page, items| {
                let kind = |r: &Row| d.get(r.spot).unwrap().head.kind;
                assert!(page.rows.iter().any(|r| kind(r) == Kind::Files) && page.rows.iter().any(|r| kind(r) == Kind::Text));
                assert!(search || page.rows.iter().any(|r| r.spot == Spot::Pin(2) && kind(r) == Kind::Image));
                assert!(page.rows.iter().all(|r| r.plain.is_some() == (kind(r) == Kind::Text)), "{dpi} {search}");
                assert!(!words(items).contains(&PLAIN));
            });
        }
    }

    #[test]
    fn the_plain_text_button_is_between_the_text_and_the_key() {
        let t = Temp::new();
        let d = deck(&t, 1, 3);
        for dpi in DPI {
            let s = Size::new(dpi);
            let mut panel = Panel::open(&d);
            let page = page(&mut panel, &d, &s, height(&d, false, &s, s.px(640)), &six);
            let idle = view(&d, &panel, &s, &Inside::Loading).draw(&page);
            for (row, (line, key)) in page.rows.iter().zip([("pin 0", "F1"), ("recent 2", "1"), ("recent 1", "2"), ("recent 0", "3")]) {
                let items = &View { hot: Some(Hit::Card(row.spot)), ..view(&d, &panel, &s, &Inside::Loading) }.draw(&page);
                let at = row.plain.unwrap();
                assert_eq!(text(items, PLAIN).0, at);
                assert_eq!(text(&idle, line).0.right, text(items, key).0.left);
                assert!(text(items, line).0.right < at.left && at.right <= text(items, key).0.left, "{dpi} {line}");
                assert!(at.top > row.at.top && at.bottom < row.at.bottom && at.w() == six(Face::Text, PLAIN) + 2 * s.px(6), "{dpi} {line}");
            }
        }
    }

    #[test]
    fn a_click_on_the_plain_text_button_is_not_one_on_the_card() {
        let t = Temp::new();
        let d = deck(&t, 2, 3);
        let s = Size::new(144);
        let page = page(&mut Panel::open(&d), &d, &s, height(&d, false, &s, 900), &six);
        for r in &page.rows {
            let (at, card, plain) = (r.plain.unwrap(), Some(Hit::Card(r.spot)), Some(Hit::Plain(r.spot)));
            assert_eq!([hit(&page, at.left, at.top), hit(&page, at.right - 1, at.bottom - 1)], [plain; 2]);
            assert_eq!([hit(&page, at.left - 1, at.top), hit(&page, at.right, at.top), hit(&page, at.left, at.top - 1), hit(&page, at.left, at.bottom)], [card; 4]);
        }
    }

    #[test]
    fn only_hovering_aa_draws_a_rounded_square() {
        let t = Temp::new();
        let d = deck(&t, 0, 1);
        for dpi in DPI {
            let s = Size::new(dpi);
            let mut p = Panel::open(&d);
            let page = page(&mut p, &d, &s, height(&d, false, &s, s.px(640)), &six);
            let spot = page.rows[0].spot;
            for theme in [DARK, LIGHT] {
                let draw = |hot| View { hot: Some(hot), theme: &theme, ..view(&d, &p, &s, &Inside::Loading) }.draw(&page);
                let row = draw(Hit::Card(spot));
                let hovered = draw(Hit::Plain(spot));
                let glyph = text(&row, PLAIN).0;
                assert_eq!(text(&hovered, PLAIN).0, glyph);
                let square = |item: &Item| matches!(item, Item::Round(at, radius, color)
                    if at.w() == at.h() && at.w() == s.px(24) && *radius > 0.0 && *color != theme.pick
                    && at.has(glyph.left + glyph.w() / 2, glyph.top + glyph.h() / 2));
                assert!(!row.iter().any(square));
                assert_eq!(hovered.iter().filter(|item| square(item)).count(), 1);
            }
        }
    }

    #[test]
    fn only_the_plain_text_button_under_the_mouse_lights_up() {
        let t = Temp::new();
        let d = deck(&t, 1, 2);
        let (mut p, s) = (Panel::open(&d), Size::new(96));
        let page = page(&mut p, &d, &s, height(&d, false, &s, 640), &six);
        for theme in [DARK, LIGHT] {
            let colors = |hot| -> Vec<u32> {
                let items = View { hot, theme: &theme, ..view(&d, &p, &s, &Inside::Loading) }.draw(&page);
                items.iter().filter_map(|i| if let Item::Text { color, text, .. } = i { (text == PLAIN).then_some(*color) } else { None }).collect()
            };
            assert!(colors(None).is_empty());
            assert_eq!(colors(Some(Hit::Card(Spot::Recent(0)))), [theme.dim]);
            assert_eq!(colors(Some(Hit::Plain(Spot::Recent(0)))), [theme.ink]);
        }
    }

    #[test]
    fn looking_inside_has_no_plain_text_button() {
        let t = Temp::new();
        let d = deck(&t, 0, 1);
        let mut p = Panel::open(&d);
        p.key(Key::Right, &d);
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |page, items| {
            assert!(page.rows[0].plain.is_none() && !words(items).contains(&PLAIN));
        });
    }

    #[test]
    fn the_hints_can_be_clicked_where_they_are_drawn() {
        let t = Temp::new();
        let d = deck(&t, 1, 1);
        shot(&d, &mut Panel::open(&d), &Size::new(96), 640, &Inside::Loading, |page, items| {
            for (label, key) in [("Space look", Key::Char(' ', ' ')), ("Tab pin", Key::Tab), ("Del remove", Key::Delete)] {
                let (at, ..) = text(items, label);
                assert_eq!(hit(page, (at.left + at.right) / 2, (at.top + at.bottom) / 2), Some(Hit::Key(key)), "{label}");
            }
        });
    }

    #[test]
    fn nothing_is_ever_drawn_outside() {
        let t = Temp::new();
        let mut d = deck(&t, 12, 20);
        for (i, text) in ["\u{645}\u{631}\u{62d}\u{628}\u{627}", &"long ".repeat(100), "\u{1f600}"].iter().enumerate() {
            add(&mut d, &t, text, 5000 + i as u64);
        }
        let insides = [Inside::Loading, Inside::Lines(vec!["x".repeat(500); 900]), Inside::Picture(Image { w: 9, h: 9, px: vec![0; 81] })];
        for dpi in DPI {
            let s = Size::new(dpi);
            for (room, (inside, look)) in [700, 200, 90].into_iter().flat_map(|room| insides.iter().zip([false, true, true]).map(move |i| (room, i))) {
                let mut p = Panel::open(&d);
                (p.look, p.note) = (look, look.then(|| "a note ".repeat(30)));
                shot(&d, &mut p, &s, s.px(room), inside, |page, items| {
                    let bad = items.iter().find(|i| { let r = place(i); r.left < 0 || r.top < 0 || r.right > s.w || r.bottom > page.h || r.w() < 0 || r.h() < 0 });
                    assert_eq!(bad, None, "{dpi} {room} {look}");
                });
            }
        }
    }

    #[test]
    fn every_row_has_its_key_on_the_right() {
        let t = Temp::new();
        let d = deck(&t, 2, 12);
        let s = Size::new(96);
        shot(&d, &mut Panel::open(&d), &s, 640, &Inside::Loading, |page, items| {
            for (label, row) in ["F1", "F2", "1", "2", "3", "4", "5", "6", "7", "8", "9"].iter().zip(&page.rows) {
                let (at, color, side) = text(items, label);
                assert_eq!((at.top, at.bottom, color, side), (row.at.top, row.at.bottom, DARK.dim, Side::Right), "{label}");
                assert_eq!(at.right, s.w - 14);
            }
        });
        // digits get typed into a search, the function keys still work
        let mut p = Panel::open(&d);
        p.key(Key::Char('n', 'n'), &d);
        shot(&d, &mut p, &s, 640, &Inside::Loading, |_, items| {
            assert!(words(items).contains(&"F1") && !words(items).contains(&"1"));
        });
    }

    #[test]
    fn the_selected_row_and_only_that_one_is_marked() {
        let t = Temp::new();
        let d = deck(&t, 1, 3);
        let mut p = Panel::open(&d);
        p.key(Key::Down, &d);
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |page, items| {
            let marked: Vec<Rect> = items.iter().filter_map(|i| if let Item::Round(at, _, color) = i { (*color == DARK.pick).then_some(*at) } else { None }).collect();
            let row = page.rows[2].at;
            assert_eq!((marked.len(), page.rows[2].spot), (1, Spot::Recent(1)));
            assert!(marked[0].top >= row.top && marked[0].bottom <= row.bottom && marked[0].left > 0);
        });
    }

    /// In a contrast theme the selected row can be yellow with black letters.
    #[test]
    fn the_selected_row_has_its_own_letter_colour() {
        let t = Temp::new();
        let d = deck(&t, 0, 2);
        let (p, size) = (Panel::open(&d), Size::new(96));
        let loud = Theme { back: 0, line: 0xffffff, ink: 0xffffff, dim: 0xffffff, pick: 0xffff00, picked: 0x010101, alert: 0xffffff };
        let page = page(&mut Panel::open(&d), &d, &size, height(&d, false, &size, 640), &six);
        let items = View { theme: &loud, ..view(&d, &p, &size, &Inside::Loading) }.draw(&page);
        assert_eq!((text(&items, "recent 1").1, text(&items, "recent 0").1), (0x010101, 0xffffff));
        // grey stays grey on a normal one
        let items = view(&d, &p, &size, &Inside::Loading).draw(&page);
        assert_eq!((text(&items, "recent 1").1, text(&items, "1").1), (DARK.ink, DARK.dim));
        let items = View { theme: &loud, ..view(&d, &p, &size, &Inside::Loading) }.draw(&page);
        assert_eq!((text(&items, "1").1, text(&items, "2").1), (0x010101, 0xffffff));
    }

    #[test]
    fn a_clip_has_the_icon_of_its_program_or_a_sign_for_what_it_is() {
        let t = Temp::new();
        let mut d = open(&t);
        let icon = Arc::new(Image { w: 16, h: 16, px: vec![0xff00_ff00; 256] });
        let mut put = |head: Head, at| d.insert(write(&t.0, &Toy, head, &Body::default(), at).unwrap());
        put(Head { icon: Some(icon.clone()), ..Head::text("from a program", "Code").unwrap() }, 4);
        put(Head::text("https://example.com", "").unwrap(), 3);
        put(Head::text("plain", "").unwrap(), 2);
        put(Head::files(&["C:\\a".into()], "").unwrap(), 1);
        shot(&d, &mut Panel::open(&d), &Size::new(96), 640, &Inside::Loading, |page, items| {
            let pictures: Vec<Rect> = items.iter().filter_map(|i| if let Item::Picture(at, _, image) = i { (**image == *icon).then_some(*at) } else { None }).collect();
            assert_eq!(pictures, [Rect::new(14, page.rows[0].at.top + 7, 16, 16)]);
            let signs: Vec<&str> = items.iter().filter_map(|i| if let Item::Text { face: Face::Glyph, text, .. } = i { Some(&**text) } else { None }).collect();
            assert!(signs.len() == 3 && signs[0] != signs[1] && signs[1] != signs[2] && signs[0] != signs[2], "{signs:?}");
        });
    }

    #[test]
    fn a_picture_shows_itself_and_its_size() {
        let t = Temp::new();
        let d = deck(&t, 0, 5);
        shot(&d, &mut Panel::open(&d), &Size::new(96), 640, &Inside::Loading, |page, items| {
            let row = page.rows[0].at;
            assert_eq!(row.h(), 56);
            assert!(items.iter().any(|i| matches!(i, Item::Picture(at, _, _) if *at == Rect::new(42, row.top + 5, 82, 46))));
            assert_eq!(text(items, "1920 x 1084").0.left, 42 + 82 + 10);
        });
    }

    /// Windows draws one too, but not on 10, on servers, or without a graphics card.
    #[test]
    fn there_is_a_line_all_around() {
        let t = Temp::new();
        let d = deck(&t, 1, 2);
        for dpi in DPI {
            let s = Size::new(dpi);
            shot(&d, &mut Panel::open(&d), &s, s.px(640), &Inside::Loading, |page, items| {
                let at = |x, y| items.iter().rev().find_map(|i| if let Item::Fill(at, color) = i { at.has(x, y).then_some(*color) } else { None });
                for (x, y) in [(0, 0), (s.w - 1, 0), (0, page.h - 1), (s.w - 1, page.h - 1), (0, page.h / 2), (s.w / 2, 0), (s.w - 1, 40), (s.w / 2, page.h - 1)] {
                    assert_eq!(at(x, y), Some(DARK.line), "{dpi} {x} {y}");
                }
            });
        }
    }

    #[test]
    fn a_scroll_bar_is_there_when_there_is_more() {
        let (a, b) = (Temp::new(), Temp::new());
        let (few, many) = (deck(&a, 3, 4), deck(&b, 3, 60));
        let s = Size::new(96);
        let bars = |d: &Deck, p: &mut Panel| page(p, d, &s, height(d, false, &s, 640), &six).bars;
        assert_eq!(bars(&few, &mut Panel::open(&few)), []);
        let mut p = Panel::open(&many);
        let top = bars(&many, &mut p);
        p.key(Key::End, &many);
        let end = bars(&many, &mut p);
        assert_eq!((top.len(), end.len()), (1, 1));
        assert!(top[0].top < end[0].top && top[0].h() == end[0].h() && top[0].h() >= 16, "{top:?} {end:?}");
    }

    #[test]
    fn what_was_typed_is_at_the_bottom_with_a_cursor_behind_it() {
        let t = Temp::new();
        let d = deck(&t, 1, 3);
        let mut p = Panel::open(&d);
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |_, items| assert_eq!(text(items, "Type to find").1, DARK.dim));
        for c in "rec".chars() {
            p.key(Key::Char(c, c), &d);
        }
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |_, items| {
            let (at, color, _) = text(items, "rec");
            assert_eq!(color, DARK.ink);
            assert!(items.iter().any(|i| matches!(i, Item::Fill(r, c) if *c == DARK.ink && r.left >= at.left + 18 && r.left <= at.left + 20)));
            assert!(!words(items).contains(&"Type to find"));
        });
        // of a long one the end counts
        p.search = Some(format!("{}end", "x".repeat(200)));
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |_, items| {
            assert!(words(items).iter().any(|w| w.ends_with("xend") && w.len() < 60));
        });
    }

    #[test]
    fn a_question_or_a_note_takes_the_place_of_the_hints() {
        let t = Temp::new();
        let d = deck(&t, 1, 3);
        let mut p = Panel::open(&d);
        p.key(Key::ShiftDelete, &d);
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |page, items| {
            assert_eq!(text(items, "Shift+Del again clears 3 clips").1, DARK.alert);
            assert!(!words(items).contains(&"Tab pin") && page.hints.is_empty());
        });
        p.key(Key::Home, &d);
        p.key(Key::Delete, &d);
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |_, items| assert_eq!(text(items, "Del again removes this pin").1, DARK.alert));
        p = Panel::open(&d);
        p.note = Some("Brave Browser is blocking the clipboard".into());
        shot(&d, &mut p, &Size::new(96), 640, &Inside::Loading, |_, items| _ = text(items, "Brave Browser is blocking the clipboard"));
    }

    #[test]
    fn looking_inside_shows_where_it_is_from_and_what_is_in_it() {
        let t = Temp::new();
        let mut d = open(&t);
        d.insert(write(&t.0, &Toy, Head::text("a\nb", "Code").unwrap(), &Body::default(), 8 * MIN).unwrap());
        let mut p = Panel::open(&d);
        let s = Size::new(96);
        let small = height(&d, false, &s, 640);
        p.key(Key::Right, &d);
        let lines = Inside::Lines((0..100).map(|i| format!("line {i}")).collect());
        assert!(height(&d, true, &s, 640) > small + 200, "one clip leaves no room to look at it");
        shot(&d, &mut p, &s, 640, &lines, |page, items| {
            text(items, "Code");
            assert_eq!(text(items, "2 min ago, 2 lines").2, Side::Right);
            let (first, second) = (text(items, "line 0").0, text(items, "line 1").0);
            assert_eq!(second.top - first.top, s.line());
            assert!(first.top > page.rows[0].at.bottom && !words(items).contains(&"line 99"));
            assert!(items.iter().any(|i| matches!(i, Item::Round(at, _, c) if *c == DARK.dim && at.left > s.w - 10)), "no scroll bar");
            assert_eq!((page.rows.len(), text(items, "Left back").1), (1, DARK.dim));
        });
        assert_eq!(p.page as i32, s.inside(height(&d, true, &s, 640)).h() / s.line());
    }

    #[test]
    fn arabic_gets_a_font_that_has_it_and_starts_on_the_right() {
        let t = Temp::new();
        let d = deck(&t, 0, 1);
        let mut p = Panel::open(&d);
        p.key(Key::Right, &d);
        let lines = Inside::Lines(vec!["let x = 1;".into(), "\u{645}\u{631}\u{62d}".into()]);
        shot(&d, &mut p, &Size::new(96), 640, &lines, |_, items| {
            let face = |wanted: &str| items.iter().find_map(|i| if let Item::Text { face, side, text, .. } = i { (text == wanted).then_some((*face, *side)) } else { None });
            assert_eq!(face("let x = 1;"), Some((Face::Mono, Side::Left)));
            assert_eq!(face("\u{645}\u{631}\u{62d}"), Some((Face::Text, Side::Right)));
        });
    }

    #[test]
    fn the_scroll_bar_stays_clear_of_the_selected_row() {
        let t = Temp::new();
        let d = deck(&t, 3, 60);
        for dpi in DPI {
            shot(&d, &mut Panel::open(&d), &Size::new(dpi), 1600, &Inside::Loading, |_, items| {
                let edge = |wanted| items.iter().find_map(|i| if let Item::Round(at, _, c) = i { (*c == wanted).then_some((at.left, at.right)) } else { None }).unwrap();
                assert!(edge(DARK.pick).1 <= edge(DARK.dim).0, "{dpi}");
            });
        }
    }

    #[test]
    fn an_empty_deck_says_so() {
        let t = Temp::new();
        let mut d = open(&t);
        let s = Size::new(96);
        shot(&d, &mut Panel::open(&d), &s, 640, &Inside::Loading, |_, items| _ = text(items, "Nothing here yet. Copy something."));
        // right after the start it does not know yet
        let (p, page) = (Panel::open(&d), page(&mut Panel::open(&d), &d, &s, 135, &six));
        let items = View { loading: true, ..view(&d, &p, &s, &Inside::Loading) }.draw(&page);
        assert_eq!(text(&items, "Reading your clips").1, DARK.dim);
        add(&mut d, &t, "one", 1);
        let mut p = Panel::open(&d);
        p.key(Key::Char('x', 'x'), &d);
        shot(&d, &mut p, &s, 640, &Inside::Loading, |_, items| _ = text(items, "Nothing found"));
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
        const HOUR: u64 = 60 * MIN;
        const DAY: u64 = 24 * HOUR;
        let ages = [(0, "just now"), (44_000, "just now"), (2 * MIN, "2 min ago"), (59 * MIN, "59 min ago"), (HOUR, "1 h ago"), (23 * HOUR, "23 h ago"), (DAY, "yesterday"), (13 * DAY, "13 days ago"), (14 * DAY, "2 weeks ago"), (400 * DAY, "1 year ago"), (800 * DAY, "2 years ago")];
        for (ms, want) in ages {
            assert_eq!(age(10_000_000_000_000 + ms, 10_000_000_000_000), want, "{ms}");
        }
        assert_eq!(age(5, 1000), "just now");
    }

    #[test]
    fn about_says_only_what_is_worth_saying() {
        let card = |head| Card { head, at: 0, slot: 0, bytes: 0 };
        assert_eq!(about(&card(Head::text("hi", "Firefox").unwrap()), 0), "just now");
        assert_eq!(about(&card(Head::text("a\nb\nc", "Code").unwrap()), 2 * MIN), "2 min ago, 3 lines");
        assert_eq!(about(&card(Head::text(&"x".repeat(3412), "").unwrap()), 0), "just now, 3412 characters");
        assert_eq!(about(&card(Head::image((9, 8), &[0; 99], None, "Paint")), 0), "just now, 9 x 8");
    }
}
