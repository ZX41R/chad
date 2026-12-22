//! What the panel does with a key. Knows nothing about Windows or pixels.

use crate::deck::{Deck, Spot};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
    Enter,
    /// Paste as plain text.
    ShiftEnter,
    Esc,
    Tab,
    Back,
    Delete,
    /// Throw away everything that is not pinned.
    ShiftDelete,
    /// Move a pin.
    ShiftUp,
    ShiftDown,
    /// F1 is 1.
    Function(u32),
    /// What the key types, and what the same key types on a Latin keyboard.
    Char(char, char),
    /// Win+V again without letting go of Win.
    Walk,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Draw,
    Close,
    Paste { spot: Spot, plain: bool },
    /// Pin it or unpin it.
    Pin(Spot),
    Swap(usize, usize),
    Remove(Spot),
    Clear,
}

/// Something that cannot be taken back, waiting for the same key again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Armed {
    RemovePin,
    Clear,
}

#[derive(Default)]
pub struct Panel {
    pub search: Option<String>,
    /// The same keys on a Latin keyboard, so nobody has to switch layouts to search.
    latin: String,
    /// What is listed, as positions in the deck.
    pub pins: Vec<usize>,
    pub recent: Vec<usize>,
    /// Position in pins followed by recent.
    pub sel: usize,
    /// Showing the whole clip in place of the list.
    pub look: bool,
    /// First line shown there.
    pub look_top: usize,
    pub armed: Option<Armed>,
    /// Something to tell, shown where the hints are.
    pub note: Option<String>,
    /// First row shown of the pins and of the rest.
    pub top: (usize, usize),
    /// Rows that fit, for page up and page down.
    pub page: usize,
}

impl Panel {
    pub fn open(deck: &Deck) -> Panel {
        let mut panel = Panel { page: 5, ..Panel::default() };
        panel.list(deck);
        panel.sel = panel.start();
        panel
    }

    /// The newest clip, or the first pin if there is nothing else.
    fn start(&self) -> usize {
        if self.recent.is_empty() { 0 } else { self.pins.len() }
    }

    pub fn selected(&self) -> Option<Spot> {
        match self.pins.get(self.sel) {
            Some(i) => Some(Spot::Pin(*i)),
            None => self.recent.get(self.sel - self.pins.len()).map(|i| Spot::Recent(*i)),
        }
    }

    /// True when that changed anything.
    pub fn select(&mut self, spot: Spot) -> bool {
        let place = match spot {
            Spot::Pin(i) => self.pins.iter().position(|p| *p == i),
            Spot::Recent(i) => self.recent.iter().position(|r| *r == i).map(|r| r + self.pins.len()),
        };
        place.is_some_and(|place| self.go(place) == Act::Draw)
    }

    pub fn key(&mut self, key: Key, deck: &Deck) -> Act {
        let armed = self.armed.take();
        let act = match key {
            Key::Delete => match self.selected() {
                Some(Spot::Pin(_)) if armed != Some(Armed::RemovePin) => self.arm(Armed::RemovePin),
                Some(spot) => Act::Remove(spot),
                None => Act::Nothing,
            },
            Key::ShiftDelete if deck.recent.is_empty() => Act::Nothing,
            Key::ShiftDelete if armed != Some(Armed::Clear) => self.arm(Armed::Clear),
            Key::ShiftDelete => Act::Clear,
            Key::Esc if armed.is_some() => Act::Draw,
            _ => self.plain_key(key, deck),
        };
        // the question went away, so the panel has to be drawn again
        if act == Act::Nothing && armed.is_some() { Act::Draw } else { act }
    }

    fn plain_key(&mut self, key: Key, deck: &Deck) -> Act {
        match key {
            Key::Up => self.go(self.sel.saturating_sub(1)),
            Key::Down => self.go(self.sel + 1),
            Key::PageUp if self.look => self.scroll(self.look_top.saturating_sub(self.page)),
            Key::PageDown if self.look => self.scroll(self.look_top + self.page),
            Key::Home if self.look => self.scroll(0),
            Key::End if self.look => self.scroll(usize::MAX),
            Key::PageUp => self.go(self.sel.saturating_sub(self.page)),
            Key::PageDown => self.go(self.sel + self.page),
            Key::Home => self.go(0),
            Key::End => self.go(usize::MAX),
            Key::Walk if self.recent.is_empty() => Act::Nothing,
            Key::Walk => self.go(match self.sel + 1 {
                next if next <= self.pins.len() || next >= self.pins.len() + self.recent.len() => self.pins.len(),
                next => next,
            }),

            Key::Right => self.set_look(true),
            Key::Left => self.set_look(false),
            Key::Esc if self.look => self.set_look(false),
            Key::Esc if self.search.is_some() => self.set_search(None, deck),
            Key::Esc => Act::Close,

            Key::Enter | Key::ShiftEnter => match self.selected() {
                Some(spot) => Act::Paste { spot, plain: key == Key::ShiftEnter },
                None => Act::Nothing,
            },
            Key::Function(slot) => match deck.pins.iter().position(|c| c.slot == slot) {
                Some(i) => Act::Paste { spot: Spot::Pin(i), plain: false },
                None => Act::Nothing,
            },

            Key::Tab => self.selected().map_or(Act::Nothing, Act::Pin),
            Key::ShiftUp | Key::ShiftDown => match self.selected() {
                Some(Spot::Pin(_)) => {
                    let other = if key == Key::ShiftUp { self.sel.checked_sub(1) } else { Some(self.sel + 1) };
                    match other.and_then(|o| self.pins.get(o)) {
                        Some(other) => Act::Swap(self.pins[self.sel], *other),
                        None => Act::Nothing,
                    }
                }
                _ => Act::Nothing,
            },

            Key::Back => match self.search.take() {
                None => Act::Nothing,
                Some(mut text) => {
                    self.latin.pop();
                    let left = text.pop().is_some() && !text.is_empty();
                    self.set_search(left.then_some(text), deck)
                }
            },
            Key::Char(c, latin) => self.char(c, latin, deck),
            Key::Delete | Key::ShiftDelete => Act::Nothing,
        }
    }

    fn char(&mut self, c: char, latin: char, deck: &Deck) -> Act {
        let mut text = match (self.search.take(), c) {
            (Some(text), _) => text,
            // a French keyboard needs shift for the digit, so the bare key counts too
            (None, _) if let Some(i) = [c, latin].iter().find_map(|c| c.to_digit(10)?.checked_sub(1)) => {
                return match self.recent.get(i as usize) {
                    Some(i) => Act::Paste { spot: Spot::Recent(*i), plain: false },
                    None => Act::Nothing,
                };
            }
            (None, ' ') => return self.set_look(!self.look),
            (None, '/') => return self.set_search(Some(String::new()), deck),
            (None, _) => String::new(),
        };
        text.push(c);
        self.latin.push(latin);
        self.set_search(Some(text), deck)
    }

    /// Notches, down is positive.
    pub fn wheel(&mut self, notches: i32) -> Act {
        let step = |at: usize, by: i32| at.saturating_add_signed(by as isize);
        if self.look {
            return self.scroll(step(self.look_top, notches * 3));
        }
        self.go(step(self.sel, notches))
    }

    /// Call when the deck changed. `keep` is the card that should stay selected.
    pub fn refresh(&mut self, deck: &Deck, keep: Option<u64>) {
        let empty = self.count() == 0;
        self.list(deck);
        let at = |spot: Spot| deck.get(spot).map(|c| c.at);
        let place = keep.and_then(|keep| {
            let pins = self.pins.iter().map(|i| Spot::Pin(*i));
            pins.chain(self.recent.iter().map(|i| Spot::Recent(*i))).position(|spot| at(spot) == Some(keep))
        });
        let other = if empty { self.start() } else { self.sel };
        self.sel = place.unwrap_or(other).min(self.count().saturating_sub(1));
    }

    fn count(&self) -> usize {
        self.pins.len() + self.recent.len()
    }

    fn list(&mut self, deck: &Deck) {
        let hit = |head: &crate::clip::Head| match &self.search {
            None => true,
            Some(text) => head.matches(text) || (*text != self.latin && head.matches(&self.latin)),
        };
        let pick = |cards: &[crate::deck::Card]| (0..cards.len()).filter(|i| hit(&cards[*i].head)).collect();
        (self.pins, self.recent) = (pick(&deck.pins), pick(&deck.recent));
    }

    fn arm(&mut self, what: Armed) -> Act {
        self.armed = Some(what);
        Act::Draw
    }

    fn go(&mut self, place: usize) -> Act {
        let place = place.min(self.count().saturating_sub(1));
        if place == self.sel {
            return Act::Nothing;
        }
        // the question was about the other card
        (self.sel, self.look_top, self.armed) = (place, 0, None);
        Act::Draw
    }

    fn scroll(&mut self, top: usize) -> Act {
        self.look_top = top;
        Act::Draw
    }

    fn set_look(&mut self, look: bool) -> Act {
        if self.look == look || self.count() == 0 {
            return Act::Nothing;
        }
        (self.look, self.look_top) = (look, 0);
        Act::Draw
    }

    fn set_search(&mut self, search: Option<String>, deck: &Deck) -> Act {
        if search.is_none() {
            self.latin.clear();
        }
        self.search = search;
        self.look = false;
        self.list(deck);
        let first_recent = if self.recent.is_empty() { 0 } else { self.pins.len() };
        self.sel = if self.search.is_some() { 0 } else { first_recent };
        self.top = (0, 0);
        Act::Draw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::tests::{Temp, add, open};

    /// Pins P1.. and recents, first one is the newest.
    fn deck(t: &Temp, pins: &[&str], recent: &[&str]) -> Deck {
        let mut d = open(t);
        for (i, p) in pins.iter().enumerate() {
            add(&mut d, t, p, i as u64 + 1);
            d.pin(0).unwrap();
        }
        for (i, r) in recent.iter().rev().enumerate() {
            add(&mut d, t, r, 1000 + i as u64);
        }
        d
    }

    fn typed(p: &mut Panel, d: &Deck, s: &str) {
        for c in s.chars() {
            assert_eq!(p.key(Key::Char(c, c), d), Act::Draw, "{c}");
        }
    }

    const PASTE: fn(Spot) -> Act = |spot| Act::Paste { spot, plain: false };

    #[test]
    fn opens_on_the_newest_clip() {
        let t = Temp::new();
        let p = Panel::open(&deck(&t, &["p1", "p2"], &["r1", "r2"]));
        assert_eq!(p.selected(), Some(Spot::Recent(0)));
    }

    #[test]
    fn opens_on_the_first_pin_when_there_is_nothing_else() {
        let t = Temp::new();
        assert_eq!(Panel::open(&deck(&t, &["p1"], &[])).selected(), Some(Spot::Pin(0)));
    }

    #[test]
    fn an_empty_deck_does_nothing() {
        let t = Temp::new();
        let d = deck(&t, &[], &[]);
        let mut p = Panel::open(&d);
        assert_eq!(p.selected(), None);
        for k in [Key::Enter, Key::Up, Key::Down, Key::PageDown, Key::End, Key::Tab, Key::Delete, Key::ShiftUp, Key::Walk, Key::Function(1), Key::Char('1', '1')] {
            assert!(matches!(p.key(k, &d), Act::Nothing | Act::Draw), "{k:?}");
        }
        assert_eq!(p.key(Key::Esc, &d), Act::Close);
    }

    #[test]
    fn numbers_paste_recent_clips_and_function_keys_paste_pins() {
        let t = Temp::new();
        let d = deck(&t, &["p1", "p2"], &["r1", "r2", "r3"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Char('2', '2'), &d), PASTE(Spot::Recent(1)));
        assert_eq!(p.key(Key::Function(2), &d), PASTE(Spot::Pin(1)));
        assert_eq!(p.key(Key::Char('9', '9'), &d), Act::Nothing);
        assert_eq!(p.key(Key::Function(3), &d), Act::Nothing);
    }

    #[test]
    fn a_function_key_follows_the_slot_not_the_position() {
        let t = Temp::new();
        let mut d = deck(&t, &["p1", "p2", "p3"], &[]);
        d.remove(Spot::Pin(0)).unwrap();
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Function(3), &d), PASTE(Spot::Pin(1)));
        assert_eq!(p.key(Key::Function(1), &d), Act::Nothing);
    }

    #[test]
    fn typing_searches_pins_and_recent_clips() {
        let t = Temp::new();
        let d = deck(&t, &["git push", "ls"], &["cat", "git log", "dog"]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "git");
        assert_eq!((p.pins.clone(), p.recent.clone()), (vec![0], vec![1]));
        assert_eq!(p.selected(), Some(Spot::Pin(0)));
        p.key(Key::Down, &d);
        assert_eq!(p.key(Key::Enter, &d), PASTE(Spot::Recent(1)));
    }

    #[test]
    fn digits_are_text_once_a_search_has_started() {
        let t = Temp::new();
        let d = deck(&t, &[], &["x", "a1", "192.168.1.1"]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "/192");
        assert_eq!(p.search.as_deref(), Some("192"));
        assert_eq!(p.recent, [2]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "a1");
        assert_eq!(p.recent, [1]);
    }

    /// 0x7ffe is a common thing to look for and 0 is nobody's shortcut.
    #[test]
    fn zero_starts_a_search() {
        let t = Temp::new();
        let d = deck(&t, &[], &["x", "0x7ffe"]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "0x");
        assert_eq!(p.recent, [1]);
    }

    #[test]
    fn searching_works_without_switching_the_keyboard() {
        let t = Temp::new();
        let d = deck(&t, &[], &["git push", "\u{645}\u{631}\u{62d}\u{628}\u{627}"]);
        let mut p = Panel::open(&d);
        for (c, l) in [('\u{644}', 'g'), ('\u{647}', 'i'), ('\u{641}', 't')] {
            p.key(Key::Char(c, l), &d);
        }
        assert_eq!((p.recent.clone(), p.search.as_deref()), (vec![0], Some("\u{644}\u{647}\u{641}")));
        let mut p = Panel::open(&d);
        for (c, l) in [('\u{645}', 'l'), ('\u{631}', 'v')] {
            p.key(Key::Char(c, l), &d);
        }
        assert_eq!(p.recent, [1]);
    }

    /// On a French keyboard the 1 key types & and needs shift for the digit.
    #[test]
    fn number_keys_work_on_a_french_keyboard() {
        let t = Temp::new();
        let d = deck(&t, &[], &["r1", "r2"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Char('&', '1'), &d), PASTE(Spot::Recent(0)));
        assert_eq!(p.key(Key::Char('2', '@'), &d), PASTE(Spot::Recent(1)));
        assert_eq!(p.key(Key::Char('\u{e0}', '0'), &d), Act::Draw);
        assert_eq!(p.search.as_deref(), Some("\u{e0}"));
    }

    /// The second del has to mean the pin the question was about.
    #[test]
    fn moving_to_another_card_takes_the_question_back() {
        let t = Temp::new();
        let d = deck(&t, &["p1", "p2"], &[]);
        let mut p = Panel::open(&d);
        assert_eq!((p.key(Key::Delete, &d), p.armed), (Act::Draw, Some(Armed::RemovePin)));
        assert!(p.select(Spot::Pin(1)));
        assert_eq!((p.key(Key::Delete, &d), p.armed), (Act::Draw, Some(Armed::RemovePin)));
        p.wheel(-1);
        assert_eq!(p.key(Key::Delete, &d), Act::Draw);
        assert_eq!(p.key(Key::Delete, &d), Act::Remove(Spot::Pin(0)));
    }

    #[test]
    fn the_wheel_moves_the_selection_or_scrolls_the_look() {
        let t = Temp::new();
        let d = deck(&t, &[], &["r1", "r2", "r3"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.wheel(1), Act::Draw);
        assert_eq!(p.selected(), Some(Spot::Recent(1)));
        assert_eq!((p.wheel(-1), p.wheel(-1)), (Act::Draw, Act::Nothing));
        p.key(Key::Right, &d);
        p.wheel(2);
        assert_eq!((p.look_top, p.selected()), (6, Some(Spot::Recent(0))));
        p.wheel(-5);
        assert_eq!(p.look_top, 0);
    }

    #[test]
    fn backspace_undoes_the_search_one_step_at_a_time() {
        let t = Temp::new();
        let d = deck(&t, &[], &["ab", "ac"]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "ab");
        assert_eq!(p.recent, [0]);
        p.key(Key::Back, &d);
        assert_eq!(p.recent, [0, 1]);
        p.key(Key::Back, &d);
        assert_eq!(p.search, None);
        assert_eq!(p.key(Key::Char('2', '2'), &d), PASTE(Spot::Recent(1)));
        assert_eq!(p.key(Key::Back, &d), Act::Nothing);
    }

    #[test]
    fn escape_leaves_the_look_then_the_search_then_the_panel() {
        let t = Temp::new();
        let d = deck(&t, &[], &["ab"]);
        let mut p = Panel::open(&d);
        typed(&mut p, &d, "a");
        p.key(Key::Right, &d);
        assert!(p.look);
        assert_eq!(p.key(Key::Esc, &d), Act::Draw);
        assert!(!p.look && p.search.is_some());
        assert_eq!(p.key(Key::Esc, &d), Act::Draw);
        assert_eq!(p.search, None);
        assert_eq!(p.key(Key::Esc, &d), Act::Close);
    }

    #[test]
    fn space_looks_inside_unless_a_search_is_going() {
        let t = Temp::new();
        let d = deck(&t, &[], &["a b", "ab"]);
        let mut p = Panel::open(&d);
        p.key(Key::Char(' ', ' '), &d);
        assert!(p.look);
        p.key(Key::Char(' ', ' '), &d);
        assert!(!p.look);
        typed(&mut p, &d, "a b");
        assert!(!p.look);
        assert_eq!(p.recent, [0, 1]);
    }

    #[test]
    fn arrows_run_through_pins_into_recent_and_stop_at_the_ends() {
        let t = Temp::new();
        let d = deck(&t, &["p1"], &["r1", "r2"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Up, &d), Act::Draw);
        assert_eq!(p.selected(), Some(Spot::Pin(0)));
        assert_eq!(p.key(Key::Up, &d), Act::Nothing);
        p.key(Key::End, &d);
        assert_eq!(p.selected(), Some(Spot::Recent(1)));
        assert_eq!(p.key(Key::Down, &d), Act::Nothing);
        p.key(Key::Home, &d);
        assert_eq!(p.selected(), Some(Spot::Pin(0)));
    }

    #[test]
    fn holding_win_and_tapping_v_goes_round_the_recent_clips() {
        let t = Temp::new();
        let d = deck(&t, &["p1"], &["r1", "r2"]);
        let mut p = Panel::open(&d);
        p.key(Key::Walk, &d);
        assert_eq!(p.selected(), Some(Spot::Recent(1)));
        p.key(Key::Walk, &d);
        assert_eq!(p.selected(), Some(Spot::Recent(0)));
    }

    #[test]
    fn shift_enter_pastes_plain() {
        let t = Temp::new();
        let d = deck(&t, &[], &["r1"]);
        assert_eq!(Panel::open(&d).key(Key::ShiftEnter, &d), Act::Paste { spot: Spot::Recent(0), plain: true });
    }

    #[test]
    fn a_pin_needs_delete_twice_and_a_recent_clip_once() {
        let t = Temp::new();
        let d = deck(&t, &["p1"], &["r1"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Delete, &d), Act::Remove(Spot::Recent(0)));
        p.key(Key::Up, &d);
        assert_eq!((p.key(Key::Delete, &d), p.armed), (Act::Draw, Some(Armed::RemovePin)));
        assert_eq!(p.key(Key::Delete, &d), Act::Remove(Spot::Pin(0)));
    }

    #[test]
    fn any_other_key_backs_out() {
        let t = Temp::new();
        let d = deck(&t, &["p1", "p2"], &["r1"]);
        let mut p = Panel::open(&d);
        p.key(Key::Up, &d);
        p.key(Key::Delete, &d);
        p.key(Key::Up, &d);
        assert_eq!(p.armed, None);
        assert_eq!(p.key(Key::Delete, &d), Act::Draw);
        assert_eq!(p.key(Key::Esc, &d), Act::Draw);
        assert_eq!(p.armed, None);
        assert_eq!((p.key(Key::ShiftDelete, &d), p.armed), (Act::Draw, Some(Armed::Clear)));
        assert_eq!(p.key(Key::Delete, &d), Act::Draw);
        assert_eq!(p.armed, Some(Armed::RemovePin));
        p.key(Key::ShiftDelete, &d);
        assert_eq!(p.key(Key::ShiftDelete, &d), Act::Clear);
    }

    #[test]
    fn tab_pins_and_shift_arrows_move_pins() {
        let t = Temp::new();
        let d = deck(&t, &["p1", "p2"], &["r1"]);
        let mut p = Panel::open(&d);
        assert_eq!(p.key(Key::Tab, &d), Act::Pin(Spot::Recent(0)));
        assert_eq!(p.key(Key::ShiftUp, &d), Act::Nothing);
        p.key(Key::Up, &d);
        assert_eq!(p.key(Key::ShiftUp, &d), Act::Swap(1, 0));
        assert_eq!(p.key(Key::ShiftDown, &d), Act::Nothing);
    }

    /// The cards come in from the disk a moment after the start.
    #[test]
    fn an_empty_panel_that_fills_up_starts_where_a_new_one_would() {
        let (a, b) = (Temp::new(), Temp::new());
        let mut p = Panel::open(&open(&a));
        let mut d = open(&b);
        add(&mut d, &b, "pinned", 1);
        d.pin(0).unwrap();
        add(&mut d, &b, "recent", 2);
        p.refresh(&d, None);
        assert_eq!(p.selected(), Some(Spot::Recent(0)));
    }

    #[test]
    fn the_selection_stays_on_its_card_when_a_new_one_arrives() {
        let t = Temp::new();
        let mut d = deck(&t, &["p1"], &["r1", "r2", "r3"]);
        let mut p = Panel::open(&d);
        p.key(Key::Down, &d);
        let keep = d.recent[1].at;
        add(&mut d, &t, "brand new", 9999);
        p.refresh(&d, Some(keep));
        assert_eq!(p.selected(), Some(Spot::Recent(2)));
        assert_eq!(d.recent[2].head.line, "r2");
    }

    #[test]
    fn after_a_removal_the_next_card_is_selected() {
        let t = Temp::new();
        let mut d = deck(&t, &[], &["r1", "r2", "r3"]);
        let mut p = Panel::open(&d);
        p.key(Key::Down, &d);
        d.remove(Spot::Recent(1)).unwrap();
        p.refresh(&d, None);
        assert_eq!(p.selected(), Some(Spot::Recent(1)));
        d.remove(Spot::Recent(1)).unwrap();
        p.refresh(&d, None);
        assert_eq!(p.selected(), Some(Spot::Recent(0)));
    }

    #[test]
    fn looking_scrolls_with_page_keys_and_moves_on_with_arrows() {
        let t = Temp::new();
        let d = deck(&t, &[], &["r1", "r2"]);
        let mut p = Panel::open(&d);
        p.page = 10;
        p.key(Key::Right, &d);
        p.key(Key::PageDown, &d);
        assert_eq!((p.look_top, p.selected()), (10, Some(Spot::Recent(0))));
        p.key(Key::Down, &d);
        assert_eq!((p.look_top, p.look, p.selected()), (0, true, Some(Spot::Recent(1))));
        p.key(Key::Left, &d);
        assert!(!p.look);
    }
}
