//! Finding text. Long texts are searched on another thread, on a copy that costs nothing.

use super::{buffer::Kind, *};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

/// What to look for.
#[derive(Clone, PartialEq, Debug, Default)]
#[must_use]
pub struct Find {
    text: String,
    case: bool,
    words: bool,
}

impl Find {
    /// Looks for this text, whatever the case of its letters.
    pub fn new(text: impl Into<String>) -> Find {
        Find { text: text.into(), case: false, words: false }
    }
    /// Capital and small letters are different. Off at first.
    pub fn case(self, on: bool) -> Find {
        Find { case: on, ..self }
    }
    /// Only whole words.
    pub fn words(self, on: bool) -> Find {
        Find { words: on, ..self }
    }

    fn search(&self, rope: &Rope, from: usize, mut hit: impl FnMut(Range<usize>) -> bool) {
        if self.text.is_empty() {
            return;
        }
        let mut from = from;
        while rope.byte(from).is_some_and(|b| b & 0xC0 == 0x80) {
            from += 1;
        }
        let ascii_ci = !self.case && self.text.is_ascii();
        let what = if self.case {
            self.text.clone()
        } else if ascii_ci {
            self.text.to_ascii_lowercase()
        } else {
            self.text.chars().map(low).collect()
        };
        let finder = Finder::new(what.as_bytes(), ascii_ci);
        let need_fold = !self.case && !ascii_ci;
        let wlen = what.len();
        let mut low_buf = String::new();
        let mut tail = String::new();
        let mut bridge = String::new();
        let mut tail_at = from;
        let mut last = from;
        let words = self.words;

        let mut scan = |buf: &str, base: usize, limit: usize| -> bool {
            let hay: &[u8] = if need_fold {
                low_buf.clear();
                low_buf.extend(buf.chars().map(low));
                debug_assert_eq!(low_buf.len(), buf.len());
                low_buf.as_bytes()
            } else {
                buf.as_bytes()
            };
            let mut i = 0;
            while let Some(k) = finder.next(hay, i) {
                if k >= limit {
                    break;
                }
                let end = k + wlen;
                let r = base + k..base + end;
                i = k + 1;
                if r.start < last || words && !whole_in(buf, k, end, rope, &r) {
                    continue;
                }
                last = r.end;
                if !hit(r) {
                    return false;
                }
            }
            true
        };

        for (at, p) in rope.pieces_in(from..rope.len()) {
            if wlen <= 1 {
                if !scan(p, at, p.len()) {
                    return;
                }
                continue;
            }
            if p.len() < wlen {
                if tail.is_empty() {
                    tail_at = at;
                }
                tail.push_str(p);
                if !scan(&tail, tail_at, tail.len()) {
                    return;
                }
                let mut keep = tail.len().saturating_sub(wlen - 1);
                while !tail.is_char_boundary(keep) {
                    keep += 1;
                }
                tail.drain(..keep);
                tail_at += keep;
                continue;
            }
            if !tail.is_empty() {
                let mut take = (wlen - 1).min(p.len());
                while take < p.len() && !p.is_char_boundary(take) {
                    take += 1;
                }
                bridge.clear();
                bridge.push_str(&tail);
                bridge.push_str(&p[..take]);
                if !scan(&bridge, tail_at, tail.len()) {
                    return;
                }
            }
            if !scan(p, at, p.len()) {
                return;
            }
            let mut keep = p.len().saturating_sub(wlen - 1);
            while !p.is_char_boundary(keep) {
                keep += 1;
            }
            tail.clear();
            tail.push_str(&p[keep..]);
            tail_at = at + keep;
        }
    }
    /// Every place where it is, from the start. They do not overlap.
    pub fn all(&self, rope: &Rope) -> Vec<Range<usize>> {
        let mut out = vec![];
        self.search(rope, 0, |r| { out.push(r); true });
        out
    }
    /// The first one that starts at `from` or after.
    pub fn next(&self, rope: &Rope, from: usize) -> Option<Range<usize>> {
        let mut out = None;
        self.search(rope, from, |r| { out = Some(r); false });
        out
    }
}

/// A small letter that takes as many bytes as the capital one, or the letter itself.
fn low(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
        _ => c,
    }
}

/// Looks for bytes with the rarest of them first: most text is skipped without a second look.
struct Finder<'a> {
    what: &'a [u8],
    rare: usize,
    ascii_ci: bool,
}
impl<'a> Finder<'a> {
    fn new(what: &'a [u8], ascii_ci: bool) -> Self {
        let common = |b: u8| b" etaoinsrhldcumfpgwybvkxjqz".iter().position(|c| *c == b).map_or(0, |p| 30 - p);
        Finder { what, rare: (0..what.len()).min_by_key(|i| common(what[*i])).unwrap_or(0), ascii_ci }
    }
    fn next(&self, s: &[u8], from: usize) -> Option<usize> {
        let mut i = from + self.rare;
        let b = self.what[self.rare];
        if self.ascii_ci {
            let letter = b.is_ascii_lowercase();
            while i < s.len() {
                i += if letter { position_ci(&s[i..], b)? } else { position(&s[i..], b)? };
                let start = i - self.rare;
                let end = start + self.what.len();
                if end <= s.len() && s[start..end].eq_ignore_ascii_case(self.what) {
                    return Some(start);
                }
                i += 1;
            }
            return None;
        }
        while i < s.len() {
            i += position(&s[i..], b)?;
            let start = i - self.rare;
            if s[start..].starts_with(self.what) {
                return Some(start);
            }
            i += 1;
        }
        None
    }
}
/// The first place of a byte, sixteen at a time.
fn position(s: &[u8], b: u8) -> Option<usize> {
    let (blocks, rest) = s.as_chunks::<16>();
    for (i, c) in blocks.iter().enumerate() {
        if c.iter().fold(false, |f, x| f | (*x == b)) {
            return c.iter().position(|x| *x == b).map(|p| i * 16 + p);
        }
    }
    rest.iter().position(|x| *x == b).map(|p| s.len() - rest.len() + p)
}
/// The first place of an ASCII lowercase letter in either case, sixteen bytes at a time.
fn position_ci(s: &[u8], lo: u8) -> Option<usize> {
    let (blocks, rest) = s.as_chunks::<16>();
    for (i, c) in blocks.iter().enumerate() {
        if c.iter().fold(false, |f, x| f | ((*x | 0x20) == lo)) {
            return c.iter().position(|x| (*x | 0x20) == lo).map(|p| i * 16 + p);
        }
    }
    rest.iter().position(|x| (*x | 0x20) == lo).map(|p| s.len() - rest.len() + p)
}

fn is_word_char(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}
fn whole_in(buf: &str, k: usize, end: usize, rope: &Rope, r: &Range<usize>) -> bool {
    let prev = if k > 0 {
        buf[..k].chars().next_back()
    } else if r.start > 0 {
        rope.get(rope.floor(r.start.saturating_sub(4))..r.start).chars().next_back()
    } else {
        None
    };
    if is_word_char(prev) {
        return false;
    }
    let next = if end < buf.len() {
        buf[end..].chars().next()
    } else if r.end < rope.len() {
        let mut to = (r.end + 4).min(rope.len());
        while to < rope.len() && rope.byte(to).is_some_and(|b| b & 0xC0 == 0x80) {
            to += 1;
        }
        rope.get(r.end..to).chars().next()
    } else {
        None
    };
    !is_word_char(next)
}

/// A search that is running or done.
pub(super) struct Search {
    what: Find,
    stop: Arc<AtomicBool>,
}
impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// How a search is going, for showing "3 of 12".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Finding {
    /// Which one is selected, from 1. 0: none.
    pub now: usize,
    /// How many there are.
    pub count: usize,
    /// Still looking.
    pub busy: bool,
}

impl State {
    /// Those of what was found that touch some bytes, by number. `finds` counts in the buffer, `r` in what is shown.
    pub(super) fn marks_in(&self, r: &Range<usize>) -> Range<usize> {
        let a = self.finds.partition_point(|f| f.end <= r.start);
        a..a.max(self.finds.partition_point(|f| f.start < r.end))
    }
}

/// Up to this size a search is done before the next frame.
const SMALL: usize = 1 << 20;

impl Editing {
    /// Marks everything that is found, and keeps doing so while the text changes. An empty text ends the search.
    /// Nothing is selected or scrolled to yet; that is what `find_next` does.
    pub fn find(&self, what: Find) {
        let f = &self.0;
        let same = f.st.borrow().finding.as_ref().is_some_and(|s| s.what == what);
        if !same {
            f.search(what);
        }
    }
    /// Selects the next one after the cursor, or the one before it, and goes on from the other end.
    pub fn find_next(&self, back: bool) -> bool {
        let f = &self.0;
        let sel = {
            let st = f.st.borrow();
            let s = st.sels[st.main];
            let n = st.finds.len();
            if n == 0 {
                return false;
            }
            if back {
                st.finds.partition_point(|r| r.start < s.start()).checked_sub(1).unwrap_or(n - 1)
            } else {
                let i = st.finds.partition_point(|r| r.start < s.end().max(s.start() + (!s.is_empty()) as usize));
                if i == n { 0 } else { i }
            }
        };
        f.show_found(sel);
        true
    }
    /// Selects the first one at or after the start of the selection, once the search is done: for searching while
    /// typing, right after `find`.
    pub fn find_here(&self) {
        self.0.show_here();
    }
    /// How the search is going. Kept up to date in effects.
    pub fn finding(&self) -> Finding {
        self.0.moved.get();
        let st = self.0.st.borrow();
        let s = st.sels[st.main];
        let i = st.finds.partition_point(|r| r.start < s.start());
        let now = if st.finds.get(i).is_some_and(|r| *r == s.range()) { i + 1 } else { 0 };
        Finding { now, count: st.finds.len(), busy: st.finding.as_ref().is_some_and(|s| !s.stop.load(Ordering::Relaxed)) }
    }
    /// Puts text in place of the one that is selected and goes to the next.
    pub fn replace_found(&self, with: &str) {
        let r = {
            let st = self.0.st.borrow();
            st.finds.contains(&st.sels[st.main].range()).then(|| st.sels[st.main].range())
        };
        if let Some(r) = r && !self.0.st.borrow().read_only {
            self.0.buffer.close_step();
            self.0.edit(vec![(r, with.into())], Kind::Other, None);
        }
        self.find_next(false);
    }
    /// Replaces all that were found, as one step for undo. Returns how many.
    pub fn replace_all_found(&self, with: &str) -> usize {
        let f = &self.0;
        if f.st.borrow().read_only {
            return 0;
        }
        let r = Rope::from(with);
        let edits: Vec<(Range<usize>, Rope)> = f.st.borrow().finds.iter().map(|m| (m.clone(), r.clone())).collect();
        let n = edits.len();
        if n > 0 {
            f.edit_all(edits);
        }
        n
    }
}

impl Field {
    /// Many edits at once. The cursor stays where it is.
    fn edit_all(&self, edits: Vec<(Range<usize>, Rope)>) {
        self.buffer.close_step();
        let rope = self.buffer.peek();
        let (first, last) = (edits[0].0.start, edits.last().unwrap().0.end);
        // One change over all of them is much less work than thousands.
        let mut out = String::with_capacity(last - first);
        let mut at = first;
        let mut head = self.st.borrow().sels[0].head.byte;
        let was = head;
        for (r, new) in &edits {
            rope.pieces_in(at..r.start).for_each(|(_, p)| out.push_str(p));
            new.pieces().for_each(|p| out.push_str(p));
            at = r.end;
            if r.end <= was {
                head = head + new.len() - r.len();
            }
        }
        self.edit(vec![(first..last, out.into())], Kind::Other, Some(vec![Sel::at(head)]));
    }

    fn show_here(&self) {
        let i = {
            let st = &mut *self.st.borrow_mut();
            st.find_here = st.finding.as_ref().is_some_and(|s| !s.stop.load(Ordering::Relaxed));
            if st.find_here || st.finds.is_empty() {
                return;
            }
            let s = st.sels[st.main];
            st.finds.partition_point(|r| r.start < s.start()) % st.finds.len()
        };
        self.show_found(i);
    }
    fn show_found(&self, i: usize) {
        let Some(r) = self.st.borrow().finds.get(i).cloned() else { return };
        self.pick(vec![Sel::new(r.start, r.end)], 0, Some(Reveal { at: None, glide: true, middle: true }));
        let st = &mut *self.st.borrow_mut();
        (st.found, st.finds_look) = (Some(i), st.finds_look + 1);
    }

    fn search(&self, what: Find) {
        let stop = Arc::new(AtomicBool::new(false));
        let rope = self.buffer.peek();
        let empty = what.text.is_empty();
        self.st.borrow_mut().finding = (!empty).then(|| Rc::new(Search { what: what.clone(), stop: stop.clone() }));
        if empty || rope.len() <= SMALL {
            stop.store(true, Ordering::Relaxed);
            return self.found(what.all(&rope));
        }
        let (me, asked) = (self.me.clone(), stop.clone());
        crate::task::background(move || {
            let mut out = vec![];
            what.search(&rope, 0, |r| {
                out.push(r);
                !stop.load(Ordering::Relaxed)
            });
            (rope, out)
        }, move |(rope, out)| {
            let Some(f) = me.upgrade() else { return };
            if asked.load(Ordering::Relaxed) {
                return;
            }
            let what = f.st.borrow().finding.as_ref().filter(|s| Arc::ptr_eq(&s.stop, &asked)).map(|s| s.what.clone());
            let Some(what) = what else { return };
            // The text went on changing meanwhile: once more.
            if !f.buffer.peek().same(&rope) {
                return f.search(what);
            }
            asked.store(true, Ordering::Relaxed);
            f.found(out);
        });
    }
    fn found(&self, r: Vec<Range<usize>>) {
        {
            let st = &mut *self.st.borrow_mut();
            (st.finds, st.found, st.finds_look) = (r, None, st.finds_look + 1);
        }
        self.moved.update(|m| *m += 1);
        self.touch();
        if std::mem::take(&mut self.st.borrow_mut().find_here) {
            self.show_here();
        }
    }
    /// The text changed: what was found may no longer be there, and something new may be.
    pub(super) fn search_again(&self) {
        let what = self.st.borrow().finding.as_ref().map(|s| s.what.clone());
        if let Some(w) = what {
            self.search(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_everything_wherever_the_text_is_cut() {
        let s = "Föö bar foo FOO food. ".repeat(3000);
        let rope = Rope::from(&s[..]);
        let slow = |w: &str| s.to_lowercase().match_indices(w).map(|m| m.0..m.0 + w.len()).collect::<Vec<_>>();
        assert_eq!(Find::new("foo").all(&rope), slow("foo"));
        assert_eq!(Find::new("FÖÖ").all(&rope), slow("föö"));
        assert_eq!(Find::new("bar foo foo food. föö").all(&rope), slow("bar foo foo food. föö"));
        assert_eq!(Find::new("foo").words(true).all(&rope).len(), 6000);
        assert_eq!(Find::new("foo").case(true).all(&rope).len(), 6000);
        assert_eq!(Find::new("FOO").case(true).next(&rope, 100), s[101..].find("FOO").map(|i| i + 101..i + 104));
        assert_eq!(Find::new("nowhere").next(&rope, 0), None);
        assert_eq!(Find::new("aa").all(&"aaaaa".into()), [0..2, 2..4]);
        // Whole-word boundaries right at a 4096-byte piece split, and a pattern longer than one piece.
        let mut s2 = " ".repeat(4093);
        s2.push_str("foo"); // ends at 4096
        s2.push_str("x ");  // next piece starts with word char -> not a whole word
        s2.push_str(&" ".repeat(4094));
        s2.push_str("FOO "); // starts at piece boundary, followed by space -> whole word
        let rope2 = Rope::from(s2.clone());
        let hits = Find::new("foo").words(true).all(&rope2);
        assert_eq!(hits, [s2.find("FOO").unwrap()..s2.find("FOO").unwrap() + 3]);
        let long = "ab".repeat(2500);
        let rope3 = Rope::from(format!("xx{long}yy"));
        assert_eq!(Find::new(&long).all(&rope3), [2..2 + long.len()]);
    }
}
