//! Every clip is one file and the file name says where it goes.
//!
//!   deck\0192c3d4e5f6.card      when it was copied, in milliseconds, hex
//!   pins\003-0192c3d4e5f6.card  the same with a slot in front, slot 3 is F3
//!
//! Moving, pinning and sorting are renames, so there is no index to go bad.

use crate::clip::{Body, Head};
use std::{
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub trait Vault: Send + Sync {
    fn lock(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn unlock(&self, locked: &[u8]) -> Option<Vec<u8>>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub head: Head,
    /// When it was copied, unix milliseconds. No two cards share one.
    pub at: u64,
    /// 1 is F1. 0 is not pinned.
    pub slot: u32,
    /// Size of the file.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Pin(usize),
    Recent(usize),
}

/// Something to do on the disk.
#[derive(Debug)]
pub enum Chore {
    Rename(PathBuf, PathBuf),
    Remove(PathBuf),
}

impl Chore {
    pub fn run(&self) -> io::Result<()> {
        match self {
            Chore::Rename(from, to) => fs::rename(from, to),
            Chore::Remove(path) => match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}

pub struct Deck {
    pub pins: Vec<Card>,
    /// Newest first.
    pub recent: Vec<Card>,
    pub max_cards: usize,
    pub max_bytes: u64,
    /// Who does the work on the disk. A disk can take a second to answer, so the panel
    /// has somebody else do it. Without a helper it happens right here.
    pub helper: Option<Box<dyn Fn(Chore)>>,
    dir: PathBuf,
    vault: Arc<dyn Vault>,
}

/// Then the length of the sealed head (u32), the sealed head and the sealed body.
const MAGIC: &[u8; 5] = b"chad\x02";
const START: usize = MAGIC.len() + 4;
const MAX_HEAD: usize = 1 << 20;

/// Writes a file so that it is there in full or not at all, also after a power cut.
pub fn put(path: &Path, data: &[u8]) -> io::Result<()> {
    swap_in(path, data, true)
}

fn swap_in(path: &Path, data: &[u8], flush: bool) -> io::Result<()> {
    let part = path.with_extension("part");
    let mut file = fs::File::create(&part)?;
    file.write_all(data)?;
    if flush {
        // or the new name could make it to the disk before the data does
        file.sync_all()?;
    }
    drop(file);
    fs::rename(&part, path)
}

/// A card on its way to the disk.
pub struct Sealed {
    pub card: Card,
    path: PathBuf,
    file: Vec<u8>,
}

impl Sealed {
    /// Leaves it to Windows when the data really goes to the disk, a slow one takes up to
    /// 300 ms for that and the next paste would have to wait. The price is losing a clip
    /// when the power goes right after the copy.
    pub fn save(&self) -> io::Result<()> {
        swap_in(&self.path, &self.file, false)
    }
}

/// Puts a clip into its own file and waits until it is safe there.
pub fn write(dir: &Path, vault: &dyn Vault, head: Head, body: &Body, at: u64) -> io::Result<Card> {
    let sealed = seal(dir, vault, head, body, at)?;
    put(&sealed.path, &sealed.file)?;
    Ok(sealed.card)
}

/// Everything except the disk. Safe to call from another thread than the deck's.
pub fn seal(dir: &Path, vault: &dyn Vault, head: Head, body: &Body, at: u64) -> io::Result<Sealed> {
    let lock = |plain: &[u8]| vault.lock(plain).ok_or(io::Error::other("could not seal the clip"));
    let (top, rest) = (lock(&head.to_bytes())?, lock(&body.to_bytes())?);
    let file = [MAGIC, &(top.len() as u32).to_le_bytes()[..], &top, &rest].concat();

    let at = free(dir, at);
    Ok(Sealed { card: Card { head, at, slot: 0, bytes: file.len() as u64 }, path: path(dir, 0, at), file })
}

fn path(dir: &Path, slot: u32, at: u64) -> PathBuf {
    match slot {
        0 => dir.join("deck").join(format!("{at:012x}.card")),
        _ => dir.join("pins").join(format!("{slot:03}-{at:012x}.card")),
    }
}

/// Newest first, pins by slot.
fn order(card: &Card) -> (u32, u64) {
    (card.slot, if card.slot == 0 { !card.at } else { card.at })
}

/// The first time from `at` on that no card in the deck has yet.
fn free(dir: &Path, at: u64) -> u64 {
    (at..).find(|at| !path(dir, 0, *at).exists()).unwrap_or(at)
}

/// The part of the file the list needs. The body is not touched.
fn read_head(path: &Path, vault: &dyn Vault) -> Option<(Head, u64)> {
    let mut file = fs::File::open(path).ok()?;
    let mut start = [0; START];
    file.read_exact(&mut start).ok()?;
    let len = u32::from_le_bytes(start[MAGIC.len()..].try_into().unwrap()) as usize;
    if !start.starts_with(MAGIC) || len > MAX_HEAD {
        return None;
    }
    let mut top = vec![0; len];
    file.read_exact(&mut top).ok()?;
    Some((Head::from_bytes(&vault.unlock(&top)?)?, file.metadata().ok()?.len()))
}

/// All cards on the disk, in no order. Takes seconds when the disk is cold. Files that
/// cannot be read are skipped and left where they are.
pub fn read(dir: &Path, vault: &dyn Vault) -> io::Result<Vec<Card>> {
    let mut cards = Vec::new();
    for sub in ["deck", "pins"] {
        for entry in fs::read_dir(dir.join(sub))?.flatten() {
            let (file, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".part") {
                let _ = fs::remove_file(&file);
            }
            let Some((slot, at)) = name.strip_suffix(".card").and_then(|n| parse(n, sub == "pins")) else { continue };
            let Some((head, bytes)) = read_head(&file, vault) else { continue };
            cards.push(Card { head, at, slot, bytes });
        }
    }
    Ok(cards)
}

impl Deck {
    /// Empty until somebody calls `fill`.
    pub fn new(dir: &Path, vault: Arc<dyn Vault>) -> io::Result<Deck> {
        for sub in ["deck", "pins"] {
            fs::create_dir_all(dir.join(sub))?;
        }
        Ok(Deck { pins: Vec::new(), recent: Vec::new(), max_cards: 500, max_bytes: 128 << 20, helper: None, dir: dir.into(), vault })
    }

    pub fn open(dir: &Path, vault: Arc<dyn Vault>) -> io::Result<Deck> {
        let mut deck = Deck::new(dir, vault)?;
        deck.fill(read(dir, &*deck.vault)?)?;
        Ok(deck)
    }

    /// Puts in what `read` found.
    pub fn fill(&mut self, cards: Vec<Card>) -> io::Result<()> {
        for mut card in cards {
            self.share_icon(&mut card.head);
            if card.slot == 0 { &mut self.recent } else { &mut self.pins }.push(card);
        }
        self.recent.sort_unstable_by_key(order);
        self.pins.sort_unstable_by_key(order);
        // a crash in the middle of a swap leaves two in one slot
        for i in 1..self.pins.len() {
            if self.pins[i].slot == self.pins[i - 1].slot {
                let slot = self.free_slot();
                self.rename_pin(i, slot)?;
            }
        }
        self.pins.sort_unstable_by_key(order);
        Ok(())
    }

    pub fn get(&self, spot: Spot) -> Option<&Card> {
        match spot {
            Spot::Pin(i) => self.pins.get(i),
            Spot::Recent(i) => self.recent.get(i),
        }
    }

    /// Where the card is on disk.
    pub fn path(&self, spot: Spot) -> Option<PathBuf> {
        self.get(spot).map(|c| path(&self.dir, c.slot, c.at))
    }

    pub fn body(&self, spot: Spot) -> Option<Body> {
        read_body(&self.path(spot)?, &*self.vault)
    }

    /// Or every card would keep its own copy of the same icon in memory.
    fn share_icon(&self, head: &mut Head) {
        let Some(icon) = &mut head.icon else { return };
        let mut known = self.pins.iter().chain(&self.recent).filter_map(|c| c.head.icon.as_ref());
        if let Some(same) = known.find(|k| **k == *icon) {
            *icon = same.clone();
        }
    }

    /// Puts a card on top. An older copy of the same thing goes, and so does whatever no longer fits.
    pub fn insert(&mut self, mut card: Card) {
        // one giant clip would push out everything else
        if card.bytes > self.max_bytes / 4 {
            let _ = self.chore(Chore::Remove(path(&self.dir, 0, card.at)));
            return;
        }
        for i in (0..self.recent.len()).rev() {
            if self.recent[i].head.same_as(&card.head) && self.recent[i].at != card.at {
                let _ = self.remove(Spot::Recent(i));
            }
        }
        self.share_icon(&mut card.head);
        let place = self.recent.partition_point(|c| c.at > card.at);
        self.recent.insert(place, card);
        while self.recent.len() > 1 && (self.recent.len() > self.max_cards || self.recent.iter().map(|c| c.bytes).sum::<u64>() > self.max_bytes) {
            let last = self.recent.len() - 1;
            if self.remove(Spot::Recent(last)).is_err() {
                self.recent.pop();
            }
        }
    }

    /// For one that never made it to the disk.
    pub fn forget(&mut self, at: u64) {
        self.recent.retain(|c| c.at != at);
        self.pins.retain(|c| c.at != at);
    }

    pub fn touch(&mut self, recent: usize, now: u64) -> io::Result<()> {
        let Some(card) = self.recent.get(recent) else { return Ok(()) };
        let at = self.free_time(now);
        self.chore(Chore::Rename(path(&self.dir, 0, card.at), path(&self.dir, 0, at)))?;
        let mut card = self.recent.remove(recent);
        card.at = at;
        self.insert(card);
        Ok(())
    }

    /// Takes the lowest free slot.
    pub fn pin(&mut self, recent: usize) -> io::Result<()> {
        let Some(card) = self.recent.get(recent) else { return Ok(()) };
        let slot = self.free_slot();
        self.chore(Chore::Rename(path(&self.dir, 0, card.at), path(&self.dir, slot, card.at)))?;
        let mut card = self.recent.remove(recent);
        card.slot = slot;
        self.pins.push(card);
        self.pins.sort_unstable_by_key(order);
        Ok(())
    }

    /// Pins a card that was just written, without it ever counting as a recent one.
    pub fn adopt(&mut self, card: Card) -> io::Result<()> {
        self.recent.push(card);
        self.pin(self.recent.len() - 1).inspect_err(|_| _ = self.recent.pop())
    }

    pub fn unpin(&mut self, pin: usize, now: u64) -> io::Result<()> {
        let Some(card) = self.pins.get(pin) else { return Ok(()) };
        let at = self.free_time(now);
        self.chore(Chore::Rename(path(&self.dir, card.slot, card.at), path(&self.dir, 0, at)))?;
        let mut card = self.pins.remove(pin);
        (card.slot, card.at) = (0, at);
        self.insert(card);
        Ok(())
    }

    /// Two pins trade slots.
    pub fn swap(&mut self, a: usize, b: usize) -> io::Result<()> {
        if a == b || a.max(b) >= self.pins.len() {
            return Ok(());
        }
        let (slot_a, slot_b) = (self.pins[a].slot, self.pins[b].slot);
        self.rename_pin(a, slot_b)?;
        if let Err(e) = self.rename_pin(b, slot_a) {
            self.rename_pin(a, slot_a)?;
            return Err(e);
        }
        self.pins.sort_unstable_by_key(order);
        Ok(())
    }

    pub fn remove(&mut self, spot: Spot) -> io::Result<()> {
        let Some(path) = self.path(spot) else { return Ok(()) };
        self.chore(Chore::Remove(path))?;
        match spot {
            Spot::Pin(i) => self.pins.remove(i),
            Spot::Recent(i) => self.recent.remove(i),
        };
        Ok(())
    }

    pub fn clear(&mut self) -> io::Result<()> {
        let mut result = Ok(());
        for i in (0..self.recent.len()).rev() {
            result = self.remove(Spot::Recent(i)).and(result);
        }
        result
    }

    fn free_slot(&self) -> u32 {
        (1..).find(|slot| self.pins.iter().all(|c| c.slot != *slot)).unwrap()
    }

    fn rename_pin(&mut self, pin: usize, slot: u32) -> io::Result<()> {
        let card = &self.pins[pin];
        self.chore(Chore::Rename(path(&self.dir, card.slot, card.at), path(&self.dir, slot, card.at)))?;
        self.pins[pin].slot = slot;
        Ok(())
    }

    /// The first time from `now` on that no recent card has.
    fn free_time(&self, now: u64) -> u64 {
        (now..).find(|at| self.recent.iter().all(|c| c.at != *at)).unwrap_or(now)
    }

    fn chore(&self, chore: Chore) -> io::Result<()> {
        match &self.helper {
            Some(helper) => {
                helper(chore);
                Ok(())
            }
            None => chore.run(),
        }
    }
}

pub fn read_body(path: &Path, vault: &dyn Vault) -> Option<Body> {
    let file = fs::read(path).ok()?;
    let rest = file.strip_prefix(MAGIC)?;
    let (len, rest) = rest.split_at_checked(4)?;
    let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
    Body::from_bytes(&vault.unlock(rest.get(len..)?)?)
}

/// "0192c3d4e5f6" in the deck, "003-0192c3d4e5f6" for a pin.
fn parse(name: &str, pinned: bool) -> Option<(u32, u64)> {
    let (slot, at) = match pinned {
        true => name.split_once('-').and_then(|(slot, at)| Some((slot.parse().ok().filter(|s| *s > 0)?, at)))?,
        false => (0, name),
    };
    Some((slot, u64::from_str_radix(at, 16).ok()?))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::image::Image;
    use crate::clip::Format;
    use std::{fs, sync::atomic::{AtomicU32, Ordering}};

    /// Scrambles and adds a check byte, enough to notice damage.
    pub struct Toy;

    impl Vault for Toy {
        fn lock(&self, plain: &[u8]) -> Option<Vec<u8>> {
            let mut out: Vec<u8> = plain.iter().map(|b| b ^ 0x5a).collect();
            out.push(plain.iter().fold(7, |a, b| a.wrapping_mul(31).wrapping_add(*b)));
            Some(out)
        }

        fn unlock(&self, locked: &[u8]) -> Option<Vec<u8>> {
            let (check, rest) = locked.split_last()?;
            let plain: Vec<u8> = rest.iter().map(|b| b ^ 0x5a).collect();
            (plain.iter().fold(7u8, |a, b| a.wrapping_mul(31).wrapping_add(*b)) == *check).then_some(plain)
        }
    }

    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new() -> Temp {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("chad-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn open(t: &Temp) -> Deck {
        Deck::open(&t.0, Arc::new(Toy)).unwrap()
    }

    pub fn add(d: &mut Deck, t: &Temp, text: &str, at: u64) {
        let body = Body(vec![(Format::Number(13), text.as_bytes().to_vec())]);
        let card = write(&t.0, &Toy, Head::text(text, "test").unwrap(), &body, at).unwrap();
        d.insert(card);
    }

    fn lines(cards: &[Card]) -> Vec<&str> {
        cards.iter().map(|c| c.head.line.as_str()).collect()
    }

    fn slots(d: &Deck) -> Vec<(u32, &str)> {
        d.pins.iter().map(|c| (c.slot, c.head.line.as_str())).collect()
    }

    fn files(t: &Temp, sub: &str) -> usize {
        fs::read_dir(t.0.join(sub)).unwrap().count()
    }

    /// Reading them can take seconds when the disk is cold, so it happens on another thread.
    #[test]
    fn the_cards_can_come_later() {
        let t = Temp::new();
        let mut d = open(&t);
        for i in 1..=4 {
            add(&mut d, &t, &format!("{i}"), i);
        }
        d.pin(0).unwrap();
        d.pin(1).unwrap();
        let mut later = Deck::new(&t.0, Arc::new(Toy)).unwrap();
        assert!(later.pins.is_empty() && later.recent.is_empty());
        let mut cards = read(&t.0, &Toy).unwrap();
        cards.reverse();
        later.fill(cards).unwrap();
        assert_eq!((&later.pins, &later.recent), (&d.pins, &d.recent));
    }

    #[test]
    fn cards_of_a_program_share_one_icon_in_memory() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, color) in [0xff00_0001, 0xff00_0002, 0xff00_0001].into_iter().enumerate() {
            let icon = Some(Arc::new(Image { w: 2, h: 2, px: vec![color; 4] }));
            let head = Head { icon, ..Head::text(&format!("{i}"), "Code").unwrap() };
            d.insert(write(&t.0, &Toy, head, &Body::default(), i as u64 + 1).unwrap());
        }
        for d in [d, open(&t)] {
            let icons: Vec<_> = d.recent.iter().map(|c| c.head.icon.clone().unwrap()).collect();
            assert!(Arc::ptr_eq(&icons[0], &icons[2]) && !Arc::ptr_eq(&icons[0], &icons[1]));
        }
    }

    #[test]
    fn everything_is_still_there_after_a_restart() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["one", "two", "three"].iter().enumerate() {
            add(&mut d, &t, s, 1000 + i as u64);
        }
        d.pin(1).unwrap();
        let again = open(&t);
        assert_eq!(lines(&again.recent), ["three", "one"]);
        assert_eq!(slots(&again), [(1, "two")]);
        assert_eq!((again.recent, again.pins), (d.recent, d.pins));
    }

    #[test]
    fn the_body_comes_back_exactly() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "keep me", 5);
        assert_eq!(d.body(Spot::Recent(0)).unwrap().get(&Format::Number(13)), Some(&b"keep me"[..]));
        d.pin(0).unwrap();
        assert_eq!(d.body(Spot::Pin(0)).unwrap().get(&Format::Number(13)), Some(&b"keep me"[..]));
        assert_eq!(d.body(Spot::Recent(0)), None);
    }

    #[test]
    fn copying_the_same_thing_again_moves_it_to_the_top() {
        let t = Temp::new();
        let mut d = open(&t);
        for (s, at) in [("a", 1), ("b", 2), ("a", 3)] {
            add(&mut d, &t, s, at);
        }
        assert_eq!(lines(&d.recent), ["a", "b"]);
        assert_eq!(files(&t, "deck"), 2);
        assert_eq!(lines(&open(&t).recent), ["a", "b"]);
    }

    #[test]
    fn two_clips_in_the_same_millisecond_both_survive() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "a", 7);
        add(&mut d, &t, "b", 7);
        assert_eq!(lines(&open(&t).recent), ["b", "a"]);
        assert_eq!(lines(&d.recent), ["b", "a"]);
    }

    #[test]
    fn the_oldest_go_when_there_are_too_many() {
        let t = Temp::new();
        let mut d = open(&t);
        d.max_cards = 3;
        for i in 0..5 {
            add(&mut d, &t, &format!("n{i}"), i);
        }
        assert_eq!(lines(&d.recent), ["n4", "n3", "n2"]);
        assert_eq!(files(&t, "deck"), 3);
    }

    #[test]
    fn the_oldest_go_when_they_take_too_much_room() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, &"a".repeat(1000), 1);
        d.max_bytes = d.recent[0].bytes * 4 + 10;
        for (c, at) in ["b", "c", "d", "e"].iter().zip(2..) {
            add(&mut d, &t, &c.repeat(1000), at);
        }
        assert_eq!(d.recent.len(), 4);
        assert!(d.recent[3].head.line.starts_with('b'));
    }

    #[test]
    fn a_giant_clip_does_not_push_everything_out() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "small", 1);
        d.max_bytes = d.recent[0].bytes * 10;
        add(&mut d, &t, &"x".repeat(5000), 2);
        assert_eq!(lines(&d.recent), ["small"]);
        assert_eq!(files(&t, "deck"), 1);
    }

    #[test]
    fn an_adopted_card_goes_straight_to_the_pins() {
        let t = Temp::new();
        let mut d = open(&t);
        d.max_cards = 1;
        add(&mut d, &t, "newer", 50);
        let card = write(&t.0, &Toy, Head::text("from long ago", "").unwrap(), &Body::default(), 3).unwrap();
        d.adopt(card).unwrap();
        assert_eq!((slots(&d), lines(&d.recent)), (vec![(1, "from long ago")], vec!["newer"]));
        assert_eq!(slots(&open(&t)), slots(&d));
    }

    /// Everything the panel can do to a deck, without waiting for the disk once.
    #[test]
    fn with_a_helper_the_disk_can_catch_up_later() {
        let t = Temp::new();
        let mut d = open(&t);
        for (text, at) in [("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5)] {
            add(&mut d, &t, text, at);
        }
        let chores = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let list = chores.clone();
        d.helper = Some(Box::new(move |chore| list.borrow_mut().push(chore)));
        let before = (files(&t, "deck"), files(&t, "pins"));

        d.pin(0).unwrap();
        d.pin(0).unwrap();
        d.swap(0, 1).unwrap();
        d.touch(2, 50).unwrap();
        d.unpin(0, 60).unwrap();
        d.remove(Spot::Recent(2)).unwrap();
        d.max_cards = 2;
        d.touch(1, 70).unwrap();
        assert_eq!((files(&t, "deck"), files(&t, "pins")), before, "somebody touched the disk");

        chores.borrow().iter().for_each(|chore| chore.run().unwrap());
        let again = open(&t);
        assert_eq!((&again.pins, &again.recent), (&d.pins, &d.recent));
        assert_eq!((slots(&d), lines(&d.recent)), (vec![(2, "e")], vec!["a", "d"]));
    }

    #[test]
    fn removing_what_is_gone_already_is_fine() {
        let t = Temp::new();
        assert!(Chore::Remove(t.0.join("nothing")).run().is_ok());
        assert!(Chore::Rename(t.0.join("nothing"), t.0.join("else")).run().is_err());
    }

    #[test]
    fn pins_do_not_count_and_do_not_get_cleared() {
        let t = Temp::new();
        let mut d = open(&t);
        d.max_cards = 1;
        add(&mut d, &t, "pinned", 1);
        d.pin(0).unwrap();
        add(&mut d, &t, "x", 2);
        add(&mut d, &t, "y", 3);
        d.clear().unwrap();
        assert_eq!((d.recent.len(), files(&t, "deck")), (0, 0));
        assert_eq!(slots(&open(&t)), [(1, "pinned")]);
    }

    #[test]
    fn a_pin_keeps_its_key_when_another_one_goes() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["a", "b", "c", "d"].iter().enumerate() {
            add(&mut d, &t, s, i as u64);
            d.pin(0).unwrap();
        }
        d.remove(Spot::Pin(1)).unwrap();
        assert_eq!(slots(&d), [(1, "a"), (3, "c"), (4, "d")]);
        add(&mut d, &t, "e", 9);
        d.pin(0).unwrap();
        assert_eq!(slots(&d), [(1, "a"), (2, "e"), (3, "c"), (4, "d")]);
        assert_eq!(slots(&open(&t)), slots(&d));
    }

    #[test]
    fn unpinning_puts_it_back_on_top() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "old", 1);
        d.pin(0).unwrap();
        add(&mut d, &t, "new", 2);
        d.unpin(0, 50).unwrap();
        assert_eq!(lines(&d.recent), ["old", "new"]);
        assert_eq!((d.pins.len(), files(&t, "pins")), (0, 0));
        assert_eq!(lines(&open(&t).recent), ["old", "new"]);
    }

    #[test]
    fn pins_can_trade_places() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["a", "b", "c"].iter().enumerate() {
            add(&mut d, &t, s, i as u64);
            d.pin(0).unwrap();
        }
        d.swap(2, 1).unwrap();
        assert_eq!(slots(&d), [(1, "a"), (2, "c"), (3, "b")]);
        assert_eq!(slots(&open(&t)), slots(&d));
        d.swap(0, 7).unwrap();
        assert_eq!(slots(&d), [(1, "a"), (2, "c"), (3, "b")]);
    }

    #[test]
    fn using_a_clip_brings_it_to_the_top() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["a", "b", "c"].iter().enumerate() {
            add(&mut d, &t, s, i as u64);
        }
        d.touch(2, 100).unwrap();
        assert_eq!(lines(&d.recent), ["a", "c", "b"]);
        assert_eq!(d.recent[0].at, 100);
        assert_eq!(lines(&open(&t).recent), ["a", "c", "b"]);
    }

    /// Whatever is wrong with one file, the others load and nothing gets deleted.
    #[test]
    fn a_damaged_file_costs_only_itself() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["a", "b", "c"].iter().enumerate() {
            add(&mut d, &t, s, i as u64);
        }
        let path = |at: u64| t.0.join("deck").join(format!("{at:012x}.card"));
        let whole = fs::read(path(1)).unwrap();
        for bad in [&whole[..0], &whole[..3], &whole[..12], b"not a card at all, just some text that is long enough"] {
            fs::write(path(1), bad).unwrap();
            fs::write(t.0.join("deck").join("notes.txt"), "hi").unwrap();
            fs::write(t.0.join("pins").join("what-is-this.card"), "hi").unwrap();
            let again = open(&t);
            assert_eq!(lines(&again.recent), ["c", "a"]);
            assert_eq!((files(&t, "deck"), files(&t, "pins")), (4, 1));
        }
    }

    #[test]
    fn a_head_length_from_hell_does_not_eat_the_memory() {
        let t = Temp::new();
        let d = open(&t);
        fs::write(t.0.join("deck").join("000000000001.card"), b"chad\x02\xff\xff\xff\xffrest").unwrap();
        assert_eq!(d.recent.len(), 0);
        assert_eq!(open(&t).recent.len(), 0);
    }

    /// A crash in the middle of a swap can leave two files in one slot.
    #[test]
    fn two_pins_in_one_slot_both_survive() {
        let t = Temp::new();
        let mut d = open(&t);
        for (i, s) in ["a", "b"].iter().enumerate() {
            add(&mut d, &t, s, i as u64);
            d.pin(0).unwrap();
        }
        let pins = t.0.join("pins");
        fs::rename(pins.join("002-000000000001.card"), pins.join("001-000000000001.card")).unwrap();
        assert_eq!(slots(&open(&t)), [(1, "a"), (2, "b")]);
        assert_eq!(slots(&open(&t)), [(1, "a"), (2, "b")]);
    }

    #[test]
    fn half_written_files_are_swept_up() {
        let t = Temp::new();
        open(&t);
        fs::write(t.0.join("deck").join("000000000001.part"), "half").unwrap();
        open(&t);
        assert_eq!(files(&t, "deck"), 0);
    }

    #[test]
    fn a_file_that_is_already_gone_counts_as_removed() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "a", 1);
        fs::remove_file(t.0.join("deck").join("000000000001.card")).unwrap();
        d.remove(Spot::Recent(0)).unwrap();
        assert!(d.recent.is_empty());
        d.remove(Spot::Recent(0)).unwrap();
    }

    #[test]
    fn nothing_readable_ends_up_in_the_file() {
        let t = Temp::new();
        let mut d = open(&t);
        add(&mut d, &t, "secret words", 1);
        let raw = fs::read(t.0.join("deck").join("000000000001.card")).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"));
    }
}
