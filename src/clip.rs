//! One clip. The head is what the panel needs and stays in memory. The body is
//! what goes back on the clipboard and stays on disk until it is asked for.

use crate::image::Image;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Image,
    Files,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub kind: Kind,
    /// Program it was copied from.
    pub from: String,
    /// The one line shown in the list.
    pub line: String,
    /// What search looks through, lower case.
    pub hay: String,
    /// Characters for text, bytes for everything else.
    pub size: u64,
    /// Lines of text, or how many files.
    pub lines: u32,
    pub pixels: (u32, u32),
    pub hash: u64,
    /// The icon of that program.
    pub icon: Option<Arc<Image>>,
    /// A small version of a picture.
    pub thumb: Option<Arc<Image>>,
}

/// Standard formats go by number. The rest go by name, their numbers change at every boot.
#[derive(Clone, Debug, PartialEq)]
pub enum Format {
    Number(u32),
    Name(String),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Body(pub Vec<(Format, Vec<u8>)>);

const LINE: usize = 200;
const HAY: usize = 2000;

impl Head {
    /// Nothing for text that is only blanks.
    pub fn text(text: &str, from: &str) -> Option<Head> {
        let line = flatten(text, LINE);
        if line.is_empty() {
            return None;
        }
        Some(Head {
            kind: Kind::Text,
            from: from.into(),
            line,
            hay: flatten(text, HAY).to_lowercase(),
            size: text.chars().count() as u64,
            lines: text.lines().count() as u32,
            pixels: (0, 0),
            hash: hash(text.as_bytes()),
            icon: None,
            thumb: None,
        })
    }

    pub fn files(paths: &[String], from: &str) -> Option<Head> {
        let name = |path: &String| match path.rsplit(['\\', '/']).next() {
            Some("") | None => path.clone(),
            Some(name) => name.to_string(),
        };
        let line = match paths {
            [] => return None,
            [one] => name(one),
            many => format!("{} files: {}", many.len(), many.iter().take(20).map(name).collect::<Vec<_>>().join(", ")),
        };
        let all = paths.join("\n");
        Some(Head {
            kind: Kind::Files,
            from: from.into(),
            line: flatten(&line, LINE),
            hay: flatten(&all, HAY).to_lowercase(),
            size: all.len() as u64,
            lines: paths.len() as u32,
            pixels: (0, 0),
            hash: hash(all.as_bytes()),
            icon: None,
            thumb: None,
        })
    }

    pub fn image(pixels: (u32, u32), data: &[u8], thumb: Option<Image>, from: &str) -> Head {
        let line = match pixels {
            (0, _) => "Picture".into(),
            (w, h) => format!("{w} x {h}"),
        };
        Head {
            kind: Kind::Image,
            from: from.into(),
            hay: format!("picture image {line}").to_lowercase(),
            line,
            size: data.len() as u64,
            lines: 1,
            pixels,
            hash: hash(data),
            icon: None,
            thumb: thumb.map(Arc::new),
        }
    }

    /// Every word has to be in there somewhere.
    pub fn matches(&self, words: &str) -> bool {
        let from = self.from.to_lowercase();
        words.to_lowercase().split_whitespace().all(|w| self.hay.contains(w) || from.contains(w))
    }

    pub fn same_as(&self, other: &Head) -> bool {
        (self.kind, self.size, self.hash) == (other.kind, other.size, other.hash)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Writer(vec![self.kind as u8]);
        out.bytes(self.from.as_bytes());
        out.bytes(self.line.as_bytes());
        out.bytes(self.hay.as_bytes());
        out.0.extend(self.size.to_le_bytes());
        out.0.extend(self.hash.to_le_bytes());
        [self.lines, self.pixels.0, self.pixels.1].iter().for_each(|n| out.number(*n));
        out.image(&self.icon);
        out.image(&self.thumb);
        out.0
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Head> {
        let mut r = Reader(bytes);
        let head = Head {
            kind: match r.take(1)?[0] {
                0 => Kind::Text,
                1 => Kind::Image,
                2 => Kind::Files,
                _ => return None,
            },
            from: r.string()?,
            line: r.string()?,
            hay: r.string()?,
            size: u64::from_le_bytes(r.take(8)?.try_into().ok()?),
            hash: u64::from_le_bytes(r.take(8)?.try_into().ok()?),
            lines: r.number()?,
            pixels: (r.number()?, r.number()?),
            icon: r.image()?,
            thumb: r.image()?,
        };
        r.0.is_empty().then_some(head)
    }
}

impl Body {
    pub fn get(&self, format: &Format) -> Option<&[u8]> {
        self.0.iter().find(|(f, _)| f == format).map(|(_, data)| data.as_slice())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Writer(Vec::with_capacity(self.0.iter().map(|(_, d)| d.len() + 64).sum()));
        out.number(self.0.len() as u32);
        for (format, data) in &self.0 {
            match format {
                Format::Number(n) => {
                    out.number(*n);
                    out.bytes(&[]);
                }
                Format::Name(name) => {
                    out.number(0);
                    out.bytes(name.as_bytes());
                }
            }
            out.bytes(data);
        }
        out.0
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Body> {
        let mut r = Reader(bytes);
        let mut body = Body::default();
        for _ in 0..r.number()? {
            let (number, name) = (r.number()?, r.string()?);
            let format = if number == 0 { Format::Name(name) } else { Format::Number(number) };
            body.0.push((format, r.bytes()?.to_vec()));
        }
        r.0.is_empty().then_some(body)
    }
}

/// One line and nothing invisible. Two spaces stand for a line break, one for any other gap.
fn flatten(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let (mut count, mut space, mut newline) = (0, false, false);
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => newline = true,
            _ if c.is_whitespace() => space = true,
            _ if hidden(c) => {}
            _ => {
                let gap = match (newline, space) {
                    _ if count == 0 => "",
                    (true, _) => "  ",
                    (_, true) => " ",
                    _ => "",
                };
                for c in gap.chars().chain([c]) {
                    if count == limit {
                        return out;
                    }
                    out.push(c);
                    count += 1;
                }
                (space, newline) = (false, false);
            }
        }
    }
    out
}

/// Control characters, zero width characters and the ones that flip direction.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// FNV-1a. Only used to notice that the same thing was copied again.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

struct Writer(Vec<u8>);

impl Writer {
    fn number(&mut self, n: u32) {
        self.0.extend(n.to_le_bytes());
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u32);
        self.0.extend(bytes);
    }

    fn image(&mut self, image: &Option<Arc<Image>>) {
        let (w, h, px) = image.as_ref().map_or((0, 0, &[][..]), |i| (i.w, i.h, &i.px));
        [w, h, px.len() as u32 * 4].iter().for_each(|n| self.number(*n));
        self.0.extend(px.iter().flat_map(|p| p.to_le_bytes()));
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn number(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.number()? as usize;
        self.take(n)
    }

    fn image(&mut self) -> Option<Option<Arc<Image>>> {
        let (w, h, px) = (self.number()?, self.number()?, self.bytes()?);
        if w as u64 * h as u64 * 4 != px.len() as u64 {
            return None;
        }
        let px: Vec<u32> = px.chunks_exact(4).map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect();
        Some((!px.is_empty()).then(|| Arc::new(Image { w, h, px })))
    }

    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> String {
        Head::text(text, "").unwrap().line
    }

    #[test]
    fn the_line_starts_at_the_first_word() {
        assert_eq!(line("\r\n\t  hello  \r\n"), "hello");
    }

    #[test]
    fn line_breaks_become_two_spaces_and_blank_lines_are_skipped() {
        assert_eq!(line("fn main() {\r\n\r\n    go();\n}\n"), "fn main() {  go();  }");
    }

    #[test]
    fn runs_of_blanks_become_one_space() {
        assert_eq!(line("a \t  b\u{a0}\u{a0}c"), "a b c");
    }

    /// Characters that flip or hide text would let a clip lie about what it is.
    #[test]
    fn invisible_and_direction_characters_are_dropped() {
        assert_eq!(line("a\u{200b}b\u{202e}c\u{2066}d\u{feff}e\u{0}f"), "abcdef");
    }

    #[test]
    fn the_line_is_short_even_when_the_clip_is_not() {
        let h = Head::text(&"x".repeat(1_000_000), "").unwrap();
        assert_eq!(h.line.chars().count(), 200);
        assert_eq!(h.hay.chars().count(), 2000);
        assert_eq!(h.size, 1_000_000);
    }

    #[test]
    fn blank_text_is_not_a_clip() {
        assert_eq!(Head::text(" \r\n\t\u{200b} ", "x"), None);
        assert_eq!(Head::text("", "x"), None);
    }

    #[test]
    fn lines_are_counted_the_way_an_editor_shows_them() {
        let n = |t| Head::text(t, "").unwrap().lines;
        assert_eq!(n("one"), 1);
        assert_eq!(n("one\n"), 1);
        assert_eq!(n("one\r\ntwo"), 2);
        assert_eq!(n("one\n\nthree\n"), 3);
    }

    #[test]
    fn search_needs_every_word_in_any_order() {
        let h = Head::text("git push --force-with-lease\norigin MAIN", "").unwrap();
        assert!(h.matches(""));
        assert!(h.matches("main push"));
        assert!(h.matches("LEASE origin"));
        assert!(!h.matches("push master"));
    }

    #[test]
    fn the_program_it_came_from_can_be_searched_for() {
        let h = Head::text("git push", "Visual Studio Code").unwrap();
        assert!(h.matches("studio push"));
        assert!(!h.matches("firefox push"));
    }

    #[test]
    fn pictures_show_their_size_and_are_found_by_what_they_are() {
        let h = Head::image((1600, 900), &[1], None, "Paint");
        assert_eq!(h.line, "1600 x 900");
        assert!(h.matches("image") && h.matches("picture 1600") && h.matches("paint"));
        assert_eq!(Head::image((0, 0), &[1], None, "").line, "Picture");
    }

    #[test]
    fn search_ignores_case_outside_ascii_too() {
        assert!(Head::text("\u{c9}COLE \u{41f}\u{420}\u{418}\u{412}\u{415}\u{422}", "").unwrap().matches("\u{e9}cole \u{43f}\u{440}\u{438}"));
    }

    #[test]
    fn one_file_shows_its_name_and_several_show_how_many() {
        let one = Head::files(&["E:\\docs\\report.pdf".into()], "explorer").unwrap();
        assert_eq!((one.line.as_str(), one.lines), ("report.pdf", 1));
        assert!(one.matches("docs report"));
        let two = Head::files(&["C:\\a.txt".into(), "C:\\dir\\b".into()], "explorer").unwrap();
        assert_eq!((two.line.as_str(), two.lines), ("2 files: a.txt, b", 2));
        assert_eq!(Head::files(&["C:\\".into()], "").unwrap().line, "C:\\");
        assert_eq!(Head::files(&[], ""), None);
    }

    #[test]
    fn the_same_text_from_another_program_is_the_same_clip() {
        let a = Head::text("hello", "firefox").unwrap();
        assert!(a.same_as(&Head::text("hello", "code").unwrap()));
        assert!(!a.same_as(&Head::text("hello ", "firefox").unwrap()));
        assert!(!a.same_as(&Head::image((1, 1), b"hello", None, "x")));
    }

    #[test]
    fn heads_and_bodies_survive_a_round_trip() {
        let image = |w, h| Image { w, h, px: (0..w * h).map(|i| i << 20 | 0xff).collect() };
        let mut h = Head::image((1920, 1080), &[1, 2, 3], Some(image(9, 2)), "Snipping Tool");
        assert_eq!(Head::from_bytes(&h.to_bytes()).as_ref(), Some(&h));
        h.icon = Some(Arc::new(image(16, 16)));
        h.hay = "\u{645}".into();
        assert_eq!(Head::from_bytes(&h.to_bytes()), Some(h));
        let b = Body(vec![(Format::Number(13), vec![1, 0]), (Format::Name("HTML Format".into()), vec![]), (Format::Name("\u{e9}".into()), vec![9; 300])]);
        assert_eq!(Body::from_bytes(&b.to_bytes()).as_ref(), Some(&b));
        assert_eq!(b.get(&Format::Number(13)), Some(&[1u8, 0][..]));
        assert_eq!(b.get(&Format::Number(8)), None);
    }

    #[test]
    fn cut_or_mangled_bytes_are_refused_without_a_panic() {
        let h = Head::text("some text here", "x").unwrap().to_bytes();
        let b = Body(vec![(Format::Name("a".into()), vec![7; 40]), (Format::Number(1), vec![1])]).to_bytes();
        for n in 0..h.len() {
            assert_eq!(Head::from_bytes(&h[..n]), None);
        }
        for n in 1..b.len() {
            assert_eq!(Body::from_bytes(&b[..n]), None);
        }
        for bytes in [&h, &b] {
            for i in 0..bytes.len() {
                let mut bad = bytes.clone();
                bad[i] = 0xff;
                let _ = (Head::from_bytes(&bad), Body::from_bytes(&bad));
            }
        }
    }
}
