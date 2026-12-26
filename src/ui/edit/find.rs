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
        let fold = |s: &str| -> String { if self.case { s.to_string() } else { s.chars().map(low).collect() } };
        let what = fold(&self.text);
        let finder = Finder::new(what.as_bytes());
        // Piece by piece, with enough of the one before to find what lies across.
        let mut had = String::new();
        let mut had_at = from;
        let mut last = from;
        for (at, p) in rope.pieces_in(from..rope.len()) {
            if had.is_empty() {
                had_at = at;
            }
            had.push_str(p);
            let mut i = 0;
            // Letters whose small form has another length would move everything behind them.
            let low = fold(&had);
            debug_assert_eq!(low.len(), had.len());
            while let Some(k) = finder.next(low.as_bytes(), i) {
                let r = had_at + k..had_at + k + what.len();
                i = k + 1;
                if r.start < last || self.words && !whole(rope, &r) {
                    continue;
                }
                last = r.end;
                if !hit(r) {
                    return;
                }
            }
            let mut keep = had.len().saturating_sub(what.len());
            while !had.is_char_boundary(keep) {
                keep += 1;
            }
            had.drain(..keep);
            had_at += keep;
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
}
impl<'a> Finder<'a> {
    fn new(what: &'a [u8]) -> Self {
        let common = |b: u8| b" etaoinsrhldcumfpgwybvkxjqz".iter().position(|c| *c == b).map_or(0, |p| 30 - p);
        Finder { what, rare: (0..what.len()).min_by_key(|i| common(what[*i])).unwrap_or(0) }
    }
    fn next(&self, s: &[u8], from: usize) -> Option<usize> {
        let mut i = from + self.rare;
        while i < s.len() {
            i += position(&s[i..], self.what[self.rare])?;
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

fn whole(rope: &Rope, r: &Range<usize>) -> bool {
    let line = rope.line_start(rope.line_of(r.start));
    let near = rope.floor(r.start.saturating_sub(8).max(line))..rope.floor((r.end + 8).min(rope.len()));
    let s = rope.get(near.clone());
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    !word(s[..r.start - near.start].chars().next_back()) && !word(s[r.end - near.start..].chars().next())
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
            out.push_str(&rope.get(at..r.start));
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
    }
}
