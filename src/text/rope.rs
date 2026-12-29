//! Text of any length that can be changed anywhere in no time. Copies share what they have in common, and
//! can be given to other threads: a highlighter or a search works on a copy while typing goes on.

use super::{tree::{Leaf, Tree}, unicode};
use std::{borrow::Cow, fmt, ops::{Add, Range}, sync::Arc};

/// Cutting a text into pieces: about this many bytes each.
const PIECE: usize = 4096;
/// Small neighbours are copied together up to this size.
const SMALL: usize = 512;

/// Part of a buffer that many pieces share.
#[derive(Clone)]
struct Piece {
    buf: Arc<String>,
    from: usize,
    to: usize,
    feeds: usize,
}
impl Piece {
    fn new(buf: Arc<String>, from: usize, to: usize) -> Piece {
        let feeds = feeds(&buf.as_bytes()[from..to]);
        Piece { buf, from, to, feeds }
    }
    fn get(&self) -> &str {
        &self.buf[self.from..self.to]
    }
}

/// How many line feeds there are. In blocks small enough for a byte to count them, which is much quicker.
fn feeds(b: &[u8]) -> usize {
    b.chunks(255).map(|c| c.iter().fold(0u8, |n, b| n + (*b == b'\n') as u8) as usize).sum()
}
/// Where the line after the `n`th line feed starts.
fn after_feed(b: &[u8], n: usize) -> usize {
    let (mut left, mut at) = (n, 0);
    for size in [240, 24] {
        for c in b[at..].chunks(size) {
            let k = feeds(c);
            if k >= left {
                break;
            }
            (left, at) = (left - k, at + c.len());
        }
    }
    at + b[at..].iter().enumerate().filter(|b| *b.1 == b'\n').nth(left - 1).map_or(b.len() - at, |b| b.0 + 1)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Feeds(usize);
impl Add for Feeds {
    type Output = Feeds;
    fn add(self, o: Feeds) -> Feeds {
        Feeds(self.0 + o.0)
    }
}

impl Leaf for Piece {
    type Sum = Feeds;
    fn len(&self) -> usize {
        self.to - self.from
    }
    fn sum(&self) -> Feeds {
        Feeds(self.feeds)
    }
    fn split(&self, at: usize) -> (Self, Self) {
        let at = self.from + at;
        let a = Piece::new(self.buf.clone(), self.from, at);
        let feeds = self.feeds - a.feeds;
        (a, Piece { buf: self.buf.clone(), from: at, to: self.to, feeds })
    }
    fn join(&self, next: &Self) -> Option<Self> {
        let (len, feeds) = (self.len() + next.len(), self.feeds + next.feeds);
        if self.to == next.from && len <= PIECE && Arc::ptr_eq(&self.buf, &next.buf) {
            return Some(Piece { buf: self.buf.clone(), from: self.from, to: next.to, feeds });
        }
        (len <= SMALL).then(|| Piece { buf: Arc::new([self.get(), next.get()].concat()), from: 0, to: len, feeds })
    }
}

/// A text of any length. Cloning is free, editing takes microseconds wherever it happens, and the old version stays
/// as it was. Positions are bytes. Lines end at `\n`; a `\r` before it belongs to the line feed.
#[derive(Clone)]
pub struct Rope(Tree<Piece>);

impl Default for Rope {
    fn default() -> Self {
        Rope(Tree::new([]))
    }
}
impl From<String> for Rope {
    fn from(s: String) -> Rope {
        let all = s.len();
        if all == 0 {
            return Rope::default();
        }
        if all <= PIECE {
            return Rope(Tree::leaf(Piece::new(Arc::new(s), 0, all)));
        }
        let buf = Arc::new(s);
        let cuts: Vec<usize> = (0..=all.div_ceil(PIECE)).map(|i| unicode::floor(&buf, (i * PIECE).min(all))).collect();
        let make = |c: &[usize]| c.windows(2).filter(|w| w[0] < w[1]).map(|w| Piece::new(buf.clone(), w[0], w[1])).collect::<Vec<_>>();
        if all < 4 << 20 {
            return Rope(Tree::new(make(&cuts)));
        }
        // Counting the lines of a hundred megabytes is worth a few threads.
        let part = cuts.len().div_ceil(4);
        let parts = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..4).map(|i| (i * part).min(cuts.len() - 1)..((i + 1) * part + 1).min(cuts.len())).map(|r| {
                let (cuts, make) = (&cuts[r], &make);
                s.spawn(move || make(cuts))
            }).collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect::<Vec<_>>()
        });
        Rope(Tree::new(parts))
    }
}
impl From<&str> for Rope {
    fn from(s: &str) -> Rope {
        s.to_string().into()
    }
}
impl From<&String> for Rope {
    fn from(s: &String) -> Rope {
        s.clone().into()
    }
}
impl From<Cow<'_, str>> for Rope {
    fn from(s: Cow<str>) -> Rope {
        s.into_owned().into()
    }
}
impl fmt::Display for Rope {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.pieces().try_for_each(|p| f.write_str(p))
    }
}
impl fmt::Debug for Rope {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.len() < 200 { write!(f, "{:?}", self.to_string()) } else { write!(f, "Rope({} bytes, {} lines)", self.len(), self.lines()) }
    }
}
impl PartialEq for Rope {
    fn eq(&self, o: &Rope) -> bool {
        self.0.same(&o.0) || self.len() == o.len() && {
            let (mut a, mut b) = (self.pieces(), o.pieces());
            let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
            loop {
                if x.is_empty() {
                    x = a.next().map_or(&[], |p| p.as_bytes());
                }
                if y.is_empty() {
                    y = b.next().map_or(&[], |p| p.as_bytes());
                }
                let n = x.len().min(y.len());
                if n == 0 || x[..n] != y[..n] {
                    break n == 0;
                }
                (x, y) = (&x[n..], &y[n..]);
            }
        }
    }
}
impl PartialEq<str> for Rope {
    fn eq(&self, s: &str) -> bool {
        let mut at = 0;
        self.len() == s.len() && self.pieces().all(|p| {
            at += p.len();
            s.as_bytes()[at - p.len()..at] == *p.as_bytes()
        })
    }
}
impl PartialEq<&str> for Rope {
    fn eq(&self, s: &&str) -> bool {
        *self == **s
    }
}

impl Rope {
    /// Reads a file. What is not UTF-8 in it becomes `U+FFFD`.
    pub fn open(path: impl AsRef<std::path::Path>) -> std::io::Result<Rope> {
        let s = String::from_utf8(std::fs::read(path)?).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(s.into())
    }

    /// Whether it is a copy of the same version. Quick, but two texts that were made apart are never the same.
    pub(crate) fn same(&self, o: &Rope) -> bool {
        self.0.same(&o.0)
    }
    /// Bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Whether there is no text.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// One more than there are line feeds.
    pub fn lines(&self) -> usize {
        self.0.sum().0 + 1
    }
    /// The text in pieces, from the start.
    pub fn pieces(&self) -> impl Iterator<Item = &str> {
        self.0.from(0).map(|p| p.1.get())
    }
    /// The text of a range in pieces, with where each starts.
    pub fn pieces_in(&self, r: Range<usize>) -> impl Iterator<Item = (usize, &str)> {
        self.0.from(r.start).take_while(move |p| p.0 < r.end).map(move |(at, p)| {
            let (a, b) = (r.start.saturating_sub(at), (r.end - at).min(p.len()));
            (at + a, &p.get()[a..b])
        })
    }
    /// The text of a range. Only copied when it is in several pieces.
    pub fn get(&self, r: Range<usize>) -> Cow<'_, str> {
        let r = r.start.min(self.len())..r.end.min(self.len());
        if r.is_empty() {
            return "".into();
        }
        if let Some((at, _, p)) = self.0.at(r.start) && r.end <= at + p.len() {
            return (&p.get()[r.start - at..r.end - at]).into();
        }
        let mut it = self.pieces_in(r.clone()).map(|p| p.1);
        let first = it.next().unwrap_or("");
        if first.len() == r.len() {
            return first.into();
        }
        let mut s = String::with_capacity(r.len());
        s.push_str(first);
        it.for_each(|p| s.push_str(p));
        s.into()
    }
    /// A part of the text, which has to start and end between characters. Nothing is copied.
    #[track_caller]
    pub fn slice(&self, r: Range<usize>) -> Rope {
        self.check(&r);
        Rope(self.0.slice(r))
    }
    #[track_caller]
    fn check(&self, r: &Range<usize>) {
        let between = |at: usize| at == self.len() || self.byte(at).is_some_and(|b| b & 0xC0 != 0x80);
        assert!(r.start <= r.end && between(r.start) && between(r.end), "a range has to start and end between two characters of the text, but {r:?} does not in {} bytes", self.len());
    }
    /// How lines end here: as the first one does.
    pub(crate) fn feed(&self) -> &'static str {
        if self.lines() > 1 && self.line_range(0).end + 2 == self.line_start(1) { "\r\n" } else { "\n" }
    }
    /// Puts something else in place of a range, which has to start and end between characters.
    #[track_caller]
    pub fn replace(&mut self, r: Range<usize>, with: impl Into<Rope>) {
        self.check(&r);
        self.0.replace(r, with.into().0)
    }
    /// The byte at a place. None: past the end.
    pub fn byte(&self, at: usize) -> Option<u8> {
        let (from, _, p) = self.0.at(at).filter(|_| at < self.len())?;
        Some(p.get().as_bytes()[at - from])
    }

    /// Where a line starts, from 0. After the last line: the end.
    pub fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        let Some((at, before, p)) = self.0.find(|_, s| s.0 >= line) else { return self.len() };
        at + after_feed(p.get().as_bytes(), line - before.0)
    }
    /// The line a byte is in.
    pub fn line_of(&self, byte: usize) -> usize {
        let Some((at, before, p)) = self.0.at(byte) else { return 0 };
        before.0 + feeds(&p.get().as_bytes()[..(byte - at).min(p.len())])
    }
    /// The bytes of a line without its line feed.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let (at, before, p, off) = if line == 0 {
            let Some((at, before, p)) = self.0.at(0) else { return 0..0 };
            (at, before.0, p, 0)
        } else {
            let Some((at, before, p)) = self.0.find(|_, s| s.0 >= line) else { return self.len()..self.len() };
            let off = after_feed(p.get().as_bytes(), line - before.0);
            (at, before.0, p, off)
        };
        let start = at + off;
        if line + 1 >= self.lines() {
            return start..self.len();
        }
        if before + p.feeds > line {
            let b = p.get().as_bytes();
            let rel = b[off..].iter().position(|&c| c == b'\n').unwrap();
            let mut end = off + rel;
            if end > off && b[end - 1] == b'\r' {
                end -= 1;
            }
            return start..at + end;
        }
        let mut end = self.line_start(line + 1) - 1;
        if end > start && self.byte(end - 1) == Some(b'\r') {
            end -= 1;
        }
        start..end
    }
    /// A line without its line feed.
    pub fn line(&self, line: usize) -> Cow<'_, str> {
        self.get(self.line_range(line))
    }
    /// All lines from one on: much quicker than one `line` after the other.
    pub fn lines_from(&self, line: usize) -> impl Iterator<Item = Cow<'_, str>> {
        let mut pieces = self.pieces_in(self.line_start(line)..self.len()).map(|p| p.1);
        let mut rest = (line < self.lines()).then(|| pieces.next().unwrap_or(""));
        std::iter::from_fn(move || {
            let mut line = Cow::Borrowed("");
            loop {
                let s = rest?;
                let end = s.find('\n');
                let part = &s[..end.unwrap_or(s.len())];
                if line.is_empty() { line = part.into() } else { line.to_mut().push_str(part) }
                if let Some(e) = end {
                    rest = Some(&s[e + 1..]);
                    if line.ends_with('\r') {
                        match &mut line {
                            Cow::Borrowed(l) => *l = &l[..l.len() - 1],
                            Cow::Owned(l) => _ = l.pop(),
                        }
                    }
                    return Some(line);
                }
                rest = pieces.next();
                if rest.is_none() {
                    return Some(line);
                }
            }
        })
    }

    /// The nearest place between two `char`s at or before a byte, and never inside a line feed.
    pub fn floor(&self, at: usize) -> usize {
        let at = at.min(self.len());
        if at == 0 || at == self.len() {
            return at;
        }
        let Some((from, _, p)) = self.0.at(at) else { return 0 };
        let b = p.get().as_bytes();
        let mut i = at - from;
        while i > 0 && b[i] & 0xC0 == 0x80 {
            i -= 1;
        }
        if b[i] == b'\n' {
            if i > 0 {
                if b[i - 1] == b'\r' {
                    i -= 1;
                }
            } else if from > 0 && self.byte(from - 1) == Some(b'\r') {
                return from - 1;
            }
        }
        from + i
    }
    /// The line a byte is in, and the place in it. Only the part of a very long line that matters for the next word.
    fn around(&self, at: usize) -> (Range<usize>, Cow<'_, str>, usize) {
        const FAR: usize = 2000;
        let at = at.min(self.len());
        let mut l = self.line_range(self.line_of(at));
        let at = at.min(l.end);
        // Not into the middle of a character.
        let whole = |mut i: usize| {
            while i > l.start && i < l.end && self.byte(i).is_some_and(|b| b & 0xC0 == 0x80) {
                i -= 1;
            }
            i
        };
        if l.len() > 3 * FAR {
            l = whole(at.saturating_sub(FAR).max(l.start))..whole((at + FAR).min(l.end));
        }
        let s = self.get(l.clone());
        (l.clone(), s, at - l.start)
    }
    fn place(&self, at: usize) -> (Range<usize>, Cow<'_, str>, usize) {
        let (l, s, i) = self.around(at);
        let i = unicode::floor(&s, i);
        (l, s, i)
    }
    /// The start of the character after `at`, as a reader counts them.
    pub fn next_grapheme(&self, at: usize) -> usize {
        let (l, s, i) = self.place(at);
        if i < s.len() { l.start + unicode::next_grapheme(&s, i) } else { self.line_start(self.line_of(l.start) + 1) }
    }
    /// The start of the character before `at`.
    pub fn prev_grapheme(&self, at: usize) -> usize {
        let (l, s, i) = self.place(at);
        if i > 0 { l.start + unicode::prev_grapheme(&s, i) } else { self.line_of(l.start).checked_sub(1).map_or(0, |i| self.line_range(i).end) }
    }
    /// The end of the word after `at`.
    pub fn next_word(&self, at: usize) -> usize {
        let (l, s, i) = self.place(at);
        if i < s.len() { l.start + unicode::next_word(&s, i) } else { self.next_grapheme(at) }
    }
    /// The start of the word before `at`.
    pub fn prev_word(&self, at: usize) -> usize {
        let (l, s, i) = self.place(at);
        if i > 0 { l.start + unicode::prev_word(&s, i) } else { self.prev_grapheme(at) }
    }
    /// The word, run of spaces or sign around a byte.
    pub fn word_at(&self, at: usize) -> Range<usize> {
        let (l, s, i) = self.place(at);
        let r = unicode::word_at(&s, i);
        l.start + r.start..l.start + r.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_anywhere_agree_with_a_string() {
        let mut s: String = (0..9000).map(|i| ["word ", "line\n", "é", "\r\n", "日本語", "👩‍👩‍👧 "][i * i % 6]).collect();
        let mut t = Rope::from(&s[..]);
        let old = (t.clone(), s.clone());
        let mut r = 1u32;
        let mut next = |n: usize| {
            r = r.wrapping_mul(1664525).wrapping_add(1013904223);
            (r >> 8) as usize % n
        };
        let long = "a long piece\nof text ".repeat(400);
        for k in 0..3000 {
            let a = unicode::floor(&s, next(s.len() + 1));
            // Often where the last edit was, as when typing.
            let a = if k % 3 > 0 { unicode::floor(&s, s.len() / 3 + k) } else { a };
            let b = unicode::floor(&s, (a + [0, 0, 5, 3000][next(4)]).min(s.len())).max(a);
            let with = ["x", "", "\n", "ab\ncd", &long][next(5)];
            t.replace(a..b, with);
            s.replace_range(a..b, with);
            if k % 50 == 0 {
                assert!(t.0.check() < 6);
                assert!(t == *s && t.to_string() == s);
                let starts: Vec<usize> = std::iter::once(0).chain(s.match_indices('\n').map(|m| m.0 + 1)).collect();
                assert_eq!(t.lines(), starts.len());
                for i in (0..starts.len()).step_by(37) {
                    assert_eq!(t.line_start(i), starts[i]);
                    assert_eq!(t.line(i), s[starts[i]..].split('\n').next().map(|l| l.strip_suffix('\r').filter(|_| i + 1 < starts.len()).unwrap_or(l)).unwrap());
                }
                for b in (0..=s.len()).step_by(101) {
                    assert_eq!(t.line_of(b), starts.partition_point(|s| *s <= b) - 1);
                }
                let from = next(starts.len());
                assert!(t.lines_from(from).eq((from..starts.len()).map(|i| t.line(i))) && t.lines_from(starts.len()).next().is_none());
                let (a, b) = (unicode::floor(&s, next(s.len())), s.len());
                assert!(t.slice(a..b) == s[a..b] && t.get(a..b) == s[a..b]);
            }
        }
        assert!(old.0 == *old.1, "copies stay as they were");
        t.replace(0..t.len(), "");
        assert!(t.is_empty() && t.lines() == 1 && t.line(0) == "");
    }

    #[test]
    fn big_texts_are_cut_by_several_threads() {
        let s: String = (0..400_000).map(|i| format!("line {i}, ünicode\n")).collect();
        let t = Rope::from(&s[..]);
        assert!(t == *s && t.lines() == 400_001);
        assert_eq!(t.line(123_456), "line 123456, ünicode");
    }

    #[test]
    fn characters_and_words_go_on_in_the_next_line() {
        let t = Rope::from("one two\r\n👩‍👩‍👧 x");
        assert_eq!((t.next_grapheme(7), t.prev_grapheme(9)), (9, 7));
        assert_eq!((t.next_word(3), t.next_word(7), t.prev_word(9)), (7, 9, 7));
        assert_eq!(t.next_grapheme(9), 9 + "👩‍👩‍👧".len());
        assert_eq!(t.word_at(5), 4..7);
        assert_eq!(t.floor(8), 7);
    }

    #[test]
    fn floor_and_line_range_across_piece_boundaries() {
        // Force a CRLF split right at a piece boundary (4096 bytes).
        let mut s = "a".repeat(PIECE - 1);
        s.push_str("\r\nsecond\r\n");
        s.push_str(&"b".repeat(PIECE));
        s.push_str("\r\nlast");
        let mut t = Rope::from(s.clone());
        assert_eq!(t.floor(PIECE), PIECE - 1);
        assert_eq!(t.line_range(0), 0..PIECE - 1);
        assert_eq!(t.line_range(1), PIECE + 1..PIECE + 7);
        assert_eq!(t.line(1), "second");
        // Single-leaf edits while shared (cloned) and unshared must both keep tree invariants.
        let snap = t.clone();
        for i in 0..40 {
            let at = PIECE + 1 + i;
            t.replace(at..at, "x");
            s.insert(at, 'x');
        }
        assert!(t.0.check() < 6);
        assert!(t == *s && snap != *s);
        // Now unshared edits (unique Arc path) must also keep invariants.
        drop(snap);
        for _ in 0..40 {
            t.replace(PIECE + 1..PIECE + 2, "");
            s.remove(PIECE + 1);
        }
        assert!(t.0.check() < 6);
        assert!(t == *s);
    }
}
