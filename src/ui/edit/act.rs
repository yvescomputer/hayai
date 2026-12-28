//! What happens to a field: keys, pointer, clipboard, input methods.

use super::{buffer::{Change, Kind}, *};
use crate::{app::request, input::*, text::{TextSystem, floor_char}};
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Character,
    Word,
    Line,
}

/// Selecting with the pointer.
pub(super) struct Pressed {
    unit: Unit,
    /// What was picked first: it always stays selected.
    from: Range<usize>,
    /// The cursors that were there before.
    others: Vec<Sel>,
    /// Where the pointer is in the window.
    at: (f32, f32),
    drift: [f32; 2],
}

thread_local! {
    /// The last text that was copied as a whole line: it is pasted as one.
    static LINE: RefCell<String> = const { RefCell::new(String::new()) };
    static OFFER: Cell<Option<crate::task::Timer>> = const { Cell::new(None) };
}

/// Something scrolled: a selection that is being dragged grows with it.
pub(crate) fn scrolled(layer: LayerId) {
    let f = ui(|u| {
        let e = u.n(u.node_of(layer)?).ext.as_ref()?;
        e.edit.as_ref().map(|e| e.0.clone())
    });
    if let Some(f) = f {
        let at = f.st.borrow().pressed.as_ref().filter(|p| p.drift != [0.0; 2]).map(|p| p.at);
        if let Some(at) = at {
            f.drag_to(at);
        }
    }
}

impl State {
    /// Where a movement leads from a cursor.
    pub(super) fn go(&mut self, t: &mut TextSystem, s: &Sel, g: Go) -> (TextPos, Option<f32>) {
        let from = TextPos { byte: self.out(s.head.byte), ..s.head };
        let (all, doc) = (self.doc.len(), &mut self.doc);
        let page = ((self.view[1] / (self.style.size * self.style.line_height * self.scale).round()) as isize - 1).max(1);
        let mut goal = None;
        let mut lines = |doc: &mut Document, n| {
            let (p, x) = doc.vertical(t, from, n, s.goal);
            goal = Some(x);
            p
        };
        let to = match g {
            Go::Left if self.secret => doc.prev_grapheme(from.byte).into(),
            Go::Right if self.secret => doc.next_grapheme(from.byte).into(),
            Go::Left | Go::Right => doc.beside(t, from, g == Go::Right),
            Go::WordLeft | Go::WordRight if self.secret => if g == Go::WordRight { all } else { 0 }.into(),
            Go::WordLeft | Go::WordRight => {
                let i = doc.paragraph_of(from.byte);
                let rtl = doc.layout(t, i).is_rtl(0);
                if (g == Go::WordRight) != rtl { doc.next_word(from.byte) } else { doc.prev_word(from.byte) }.into()
            }
            Go::Up => lines(doc, -1),
            Go::Down => lines(doc, 1),
            Go::PageUp => lines(doc, -page),
            Go::PageDown => lines(doc, page),
            Go::LineStart => {
                let p = doc.line_start(t, from);
                let r = doc.rope().line_range(doc.paragraph_of(from.byte));
                if self.code.is_some() && p.byte == r.start {
                    let line = doc.rope().get(r.clone());
                    let text = r.start + line.len() - line.trim_start().len();
                    if from.byte == text { p } else { text.into() }
                } else {
                    p
                }
            }
            Go::LineEnd => doc.line_end(t, from),
            Go::ParagraphStart => {
                let i = doc.paragraph_of(from.byte);
                let start = doc.start_of(i);
                if start == from.byte && i > 0 { doc.start_of(i - 1) } else { start }.into()
            }
            Go::ParagraphEnd => {
                let i = doc.paragraph_of(from.byte);
                let end = doc.rope().line_range(i).end;
                if end == from.byte && i + 1 < doc.paragraphs() { doc.rope().line_range(i + 1).end } else { end }.into()
            }
            Go::Start => 0.into(),
            Go::End => all.into(),
        };
        (TextPos { byte: self.back(to.byte), ..to }, goal)
    }

    /// Shows other text that is being composed, or none.
    pub(super) fn compose(&mut self, new: Option<Preedit>) {
        self.hold();
        if self.secret {
            self.preedit = new;
            return self.cover_up(None);
        }
        if let Some(old) = self.preedit.take() {
            self.doc.replace(old.at..old.at + old.text.len(), "");
        }
        if let Some(p) = new {
            self.doc.replace(p.at..p.at, &*p.text);
            let i = self.doc.paragraph_of(p.at);
            let from = p.at - self.doc.start_of(i);
            let mut spans = self.doc.spans(i).to_vec();
            let k = spans.partition_point(|s| s.range.start < from);
            spans.insert(k, SpanRun { range: from..from + p.text.len(), style: light::composing() });
            self.doc.set_spans(i, spans);
            self.preedit = Some(p);
        }
    }
    /// Dots for a secret text. `text`: what it is now, if that changed.
    pub(super) fn cover_up(&mut self, text: Option<String>) {
        if let Some(t) = text {
            self.plain = t;
        }
        let mut s = self.plain.clone();
        if let Some(p) = &self.preedit {
            s.insert_str(p.at, &p.text);
        }
        let (mut n, mut at) = (0, 0);
        while at < s.len() {
            at = crate::text::next_grapheme(&s, at);
            n += 1;
        }
        let shown = if self.dotted() { DOT.repeat(n) } else { s.clone() };
        self.shown = s;
        self.doc.replace(0..self.doc.len(), shown);
    }
}

/// In order, within the text, and none over another. Returns which one is the main one now.
fn tidy(sels: &mut Vec<Sel>, main: usize, text: &Rope) -> usize {
    for s in sels.iter_mut() {
        let at = |b: usize| {
            let mut b = b.min(text.len());
            while text.byte(b).is_some_and(|c| c & 0xC0 == 0x80) {
                b -= 1;
            }
            b
        };
        (s.anchor, s.head.byte) = (at(s.anchor), at(s.head.byte));
    }
    if sels.len() == 1 {
        return 0;
    }
    let keep = sels[main.min(sels.len() - 1)];
    sels.sort_by_key(|s| (s.start(), s.end()));
    sels.dedup_by(|b, a| {
        let joins = b.start() < a.end() || b.start() == a.end() && (a.is_empty() || b.is_empty());
        if joins {
            let (from, to) = (a.start(), a.end().max(b.end()));
            *a = Sel { goal: a.goal, ..if a.head.byte < a.anchor || b.head.byte < b.anchor { Sel::new(to, from) } else { Sel::new(from, to) } };
        }
        joins
    });
    sels.iter().position(|s| s.start() <= keep.start() && s.end() >= keep.end()).unwrap_or(0)
}

impl Field {
    pub(crate) fn of(el: El) -> Option<Rc<Field>> {
        ui(|u| u.nodes[el.0 as usize].ext.as_ref()?.edit.as_ref().map(|e| e.0.clone()))
    }
    /// Other font settings.
    pub(crate) fn restyle(&self, el: El, f: impl FnOnce(&mut TextStyle)) -> El {
        f(&mut self.st.borrow_mut().style);
        el.layout(|_| ());
        self.touch();
        el
    }
    pub(crate) fn hint(&self) -> String {
        self.st.borrow().placeholder.clone()
    }
    pub(crate) fn style(&self) -> TextStyle {
        self.st.borrow().style
    }
    /// Whether its elements still exist. The app may hold on to `Editing` for longer.
    pub(super) fn is_in(&self, u: &Ui) -> bool {
        u.nodes.get(self.outer.get() as usize).and_then(|n| n.ext.as_ref()?.edit.as_ref()).is_some_and(|e| std::ptr::eq(&*e.0, self))
    }
    pub(super) fn shown(&self) -> bool {
        ui(|u| self.is_in(u))
    }
    fn win(&self) -> Option<WindowId> {
        ui(|u| u.window_of(self.outer.get()).filter(|_| self.is_in(u)).map(|w| w.id))
    }
    pub(super) fn main(&self) -> usize {
        self.st.borrow().main
    }
    /// For what needs to know where things are.
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut State, &mut TextSystem) -> R) -> R {
        ui(|u| f(&mut self.st.borrow_mut(), &mut u.text))
    }

    // ---- The text changed ----

    /// Follows a change of the buffer, whoever made it.
    pub(super) fn changed(&self, c: &Change, rope: &Rope) {
        let st = &mut *self.st.borrow_mut();
        if st.preedit.is_some() {
            st.compose(None);
        }
        st.hold();
        let (old, new) = (c.old.len(), c.new.len());
        if st.secret {
            let mut t = std::mem::take(&mut st.plain);
            t.replace_range(c.at..c.at + old, &c.new.to_string());
            st.cover_up(Some(t));
        } else {
            let first = st.doc.paragraph_of(c.at);
            st.doc.replace_with_rope(c.at..c.at + old, &c.new, rope.clone());
            let (a, b) = (c.old.lines(), c.new.lines());
            st.lines_changed(first, a, b);
            if let Some((p, _)) = &mut st.anchor && *p > first {
                *p = if *p >= first + a { *p + b - a } else { first + b - 1 };
            }
            if let Some(l) = &mut st.light {
                l.changed(first, a, b, &st.seen);
            }
        }
        let shift = |p: usize| if p <= c.at { p } else if p >= c.at + old { p - old + new } else { c.at + c.new.floor(p - c.at) };
        for s in &mut st.sels {
            (s.anchor, s.head.byte) = (shift(s.anchor), shift(s.head.byte));
        }
        let hit = |r: &Range<usize>| r.start < c.at + old && r.end > c.at;
        st.finds.retain(|r| !hit(r));
        let k = st.finds.partition_point(|r| r.end <= c.at);
        st.finds[k..].iter_mut().for_each(|r| *r = r.start - old + new..r.end - old + new);
        if !st.finds.is_empty() {
            st.finds_look += 1;
        }
        st.found = None;
    }

    /// Replaces text on behalf of the user.
    pub(super) fn edit(&self, edits: Vec<(Range<usize>, Rope)>, kind: Kind, after: Option<Vec<Sel>>) {
        let before = self.st.borrow().sels.clone();
        let (after, changed) = self.buffer.edit(edits, kind, before, after);
        self.put(after, false);
        self.edited(true, changed);
    }
    /// Sets the cursors after an edit.
    fn put(&self, mut sels: Vec<Sel>, glide: bool) {
        let st = &mut *self.st.borrow_mut();
        if sels.is_empty() {
            sels.push(Sel::at(0));
        }
        st.main = tidy(&mut sels, st.main, &self.buffer.peek());
        st.sels = sels;
        (st.reveal, st.awake, st.follow) = (Some(Reveal { at: None, glide, middle: false }), true, true);
    }
    /// What follows every edit: the app may rewrite the text, judge it, and learn of it.
    fn edited(&self, by_hand: bool, settled: bool) {
        let (format, validate, changed) = {
            let h = self.hooks.borrow();
            (h.format.clone().filter(|_| by_hand), h.validate.clone(), h.changed.clone())
        };
        if let Some(f) = format {
            let old = self.buffer.peek().to_string();
            let new = f(&old);
            if new != old {
                let head = self.st.borrow().sels[0].head.byte.min(old.len());
                // The cursor stays behind the same letter or digit.
                let to = if head == old.len() { new.len() } else {
                    let n = old[..head].chars().filter(|c| c.is_alphanumeric()).count();
                    if n == 0 { 0 } else { new.char_indices().filter(|c| c.1.is_alphanumeric()).nth(n - 1).map_or(new.len(), |(i, c)| i + c.len_utf8()) }
                };
                self.buffer.amend(vec![(0..old.len(), new.into())], vec![Sel::at(to)]);
                self.put(vec![Sel::at(to)], false);
            }
        }
        if !settled {
            self.settle();
        }
        if validate.is_some() {
            self.judge();
        }
        self.moved.update(|m| *m += 1);
        if let Some(f) = changed {
            f(&self.buffer.peek());
        }
    }
    /// Asks the app what is wrong with the text.
    pub(super) fn judge(&self) {
        let Some(f) = self.hooks.borrow().validate.clone() else { return };
        let e = f(&self.buffer.peek().to_string());
        if self.error.peek() != e {
            let bad = e.is_some();
            self.error.set(e);
            if self.shown() {
                El(self.outer.get()).semantics(|s| s.invalid = bad);
            }
        }
    }

    /// How many characters may be added in place of what is selected.
    fn room(&self, sels: &[Sel]) -> usize {
        let Some(max) = self.st.borrow().max_len else { return usize::MAX };
        let rope = self.buffer.peek();
        let count = |r: Range<usize>| rope.pieces_in(r).map(|p| p.1.chars().count()).sum::<usize>();
        max.saturating_sub(count(0..rope.len()) - sels.iter().map(|s| count(s.range())).sum::<usize>())
    }
    /// What may be added of a text, at most `room` characters.
    fn clean<'a>(&self, text: &'a str, room: usize) -> std::borrow::Cow<'a, str> {
        let one_line = self.st.borrow().one_line;
        let filter = self.hooks.borrow().filter.clone();
        if filter.is_none() && text.len() <= room {
            let plain = if one_line {
                text.bytes().all(|b| b >= 0x20 && b != 0x7F) && (text.is_ascii() || !text.chars().any(char::is_control))
            } else {
                let no_ctrl = text.bytes().all(|b| b >= 0x20 && b != 0x7F || b == b'\n' || b == b'\t')
                    && (text.is_ascii() || !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t'));
                no_ctrl && (!text.contains('\n') || self.buffer.peek().feed() == "\n")
            };
            if plain {
                return std::borrow::Cow::Borrowed(text);
            }
        }
        let mut s = if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text.to_string() };
        if one_line {
            s = s.trim_end_matches('\n').replace(['\n', '\t'], " ");
        }
        s.retain(|c| (!c.is_control() || c == '\n' || c == '\t') && filter.as_ref().is_none_or(|f| f(c)));
        if s.len() > room && let Some((i, _)) = s.char_indices().nth(room) {
            // Half a character is none.
            let mut at = 0;
            while at < s.len() && crate::text::next_grapheme(&s, at) <= i {
                at = crate::text::next_grapheme(&s, at);
            }
            s.truncate(at);
        }
        // Lines end as the others do.
        let feed = self.buffer.peek().feed();
        if feed != "\n" && s.contains('\n') { s.replace('\n', feed).into() } else { s.into() }
    }
    /// Puts text in place of what is selected, at every cursor.
    pub(super) fn insert(&self, text: &str, kind: Kind) {
        if self.st.borrow().read_only {
            return;
        }
        let sels = self.st.borrow().sels.clone();
        let s = self.clean(text, self.room(&sels) / sels.len());
        if s.is_empty() && !text.is_empty() {
            return;
        }
        let r = Rope::from(s);
        self.edit(sels.iter().map(|s| (s.range(), r.clone())).collect(), kind, None);
    }
    fn paste(&self, text: &str) {
        let (sels, one_line, code, read_only) = {
            let st = self.st.borrow();
            (st.sels.clone(), st.one_line, st.code.is_some(), st.read_only)
        };
        self.buffer.close_step();
        if sels.len() > 1 && !one_line && !read_only {
            let rows: Vec<&str> = text.lines().collect();
            if rows.len() == sels.len() {
                // A line for each cursor.
                let mut room = self.room(&sels);
                let edits = sels.iter().zip(rows).map(|(s, r)| {
                    let r = self.clean(r, room);
                    room = room.saturating_sub(r.chars().count());
                    (s.range(), r.into())
                }).collect();
                return self.edit(edits, Kind::Other, None);
            }
        }
        if code && !read_only && self.room(&sels) == usize::MAX && sels.iter().all(Sel::is_empty) && LINE.with(|l| !text.is_empty() && *l.borrow() == text) {
            let rope = self.buffer.peek();
            let mut starts: Vec<usize> = sels.iter().map(|s| rope.line_start(rope.line_of(s.head.byte))).collect();
            starts.dedup();
            let after = sels.iter().map(|s| Sel::at(s.head.byte + text.len() * starts.iter().filter(|x| **x <= s.head.byte).count())).collect();
            return self.edit(starts.iter().map(|s| (*s..*s, text.into())).collect(), Kind::Other, Some(after));
        }
        self.insert(text, Kind::Other);
    }
    fn erase(&self, go: Go) {
        let sels = self.st.borrow().sels.clone();
        let rope = self.buffer.peek();
        let mut ranges: Vec<Range<usize>> = sels.iter().map(|s| {
            if !s.is_empty() {
                return s.range();
            }
            let at = s.head.byte;
            // Forward and back in the text, whatever its direction on screen.
            let to = match go {
                Go::Left => self.code_back(&rope, at).unwrap_or_else(|| rope.prev_grapheme(at)),
                Go::Right => rope.next_grapheme(at),
                Go::WordLeft if self.st.borrow().secret => 0,
                Go::WordRight if self.st.borrow().secret => rope.len(),
                Go::WordLeft => rope.prev_word(at),
                Go::WordRight => rope.next_word(at),
                _ => {
                    let to = self.with(|st, t| st.go(t, s, go)).0.byte;
                    if to == at && go == Go::LineStart { rope.prev_grapheme(at) } else if to == at && go == Go::LineEnd { rope.next_grapheme(at) } else { to }
                }
            };
            let end = if go == Go::Left { self.closes_after(&rope, at) } else { at };
            at.min(to)..end.max(to)
        }).collect();
        ranges.sort_by_key(|r| r.start);
        ranges.dedup_by(|b, a| b.start <= a.end && { a.end = a.end.max(b.end); true });
        ranges.retain(|r| !r.is_empty());
        if !ranges.is_empty() {
            let kind = if matches!(go, Go::Left | Go::Right) && sels.iter().all(Sel::is_empty) { Kind::Erase } else { Kind::Other };
            self.edit(ranges.into_iter().map(|r| (r, Rope::default())).collect(), kind, None);
        }
    }

    // ---- Cursors ----

    /// Selects something else.
    pub(super) fn pick(&self, mut sels: Vec<Sel>, main: usize, reveal: Option<Reveal>) {
        {
            let st = &mut *self.st.borrow_mut();
            let main = tidy(&mut sels, main, &self.buffer.peek());
            st.awake = true;
            if reveal.is_some() {
                (st.reveal, st.follow) = (reveal, true);
            }
            if (&sels, main) == (&st.sels, st.main) {
                drop(sels);
            } else {
                (st.sels, st.main) = (sels, main);
                self.buffer.close_step();
            }
        }
        self.moved.update(|m| *m += 1);
        ui(|u| {
            u.mark_meaning(self.outer.get());
            touch(u, self.inner.get());
        });
    }
    fn step_to(&self, go: Go, select: bool) {
        let (sels, main) = self.with(|st, t| {
            let sels = st.sels.clone().iter().map(|s| {
                if !select && !s.is_empty() && matches!(go, Go::Left | Go::Right) {
                    // To the edge of what was selected, without a step.
                    let i = st.doc.paragraph_of(st.out(s.head.byte));
                    let rtl = !st.secret && st.doc.layout(t, i).is_rtl(0);
                    return Sel::at(if (go == Go::Right) != rtl { s.end() } else { s.start() });
                }
                let (head, goal) = st.go(t, s, go);
                Sel { anchor: if select { s.anchor } else { head.byte }, head, goal }
            }).collect();
            (sels, st.main)
        });
        let glide = matches!(go, Go::PageUp | Go::PageDown | Go::Start | Go::End);
        self.pick(sels, main, Some(Reveal { at: None, glide, middle: false }));
        if select {
            self.offer(true);
        }
    }
    /// The text of all selections.
    pub(super) fn selected(&self) -> String {
        let (st, rope) = (self.st.borrow(), self.buffer.peek());
        st.sels.iter().filter(|s| !s.is_empty()).map(|s| rope.get(s.range())).collect::<Vec<_>>().join("\n")
    }
    /// On Linux the middle button pastes what was selected last.
    fn offer(&self, later: bool) {
        let size: usize = self.st.borrow().sels.iter().map(|s| s.range().len()).sum();
        if !cfg!(target_os = "linux") || size == 0 || size > 1 << 20 || self.st.borrow().secret {
            return;
        }
        if !later {
            return request(Request::CopySelection(self.selected()));
        }
        if let Some(t) = OFFER.take() {
            t.stop();
        }
        let me = self.me.clone();
        OFFER.set(Some(crate::task::after(Duration::from_millis(250), move || {
            if let Some(f) = me.upgrade().filter(|f| f.shown()) {
                f.offer(false);
            }
        })));
    }

    // ---- Commands ----

    /// Does something. False if that has no meaning here, so that others can have the key.
    pub(super) fn run(&self, c: EditCommand) -> bool {
        use EditCommand::*;
        let (one_line, read_only, secret) = {
            let mut st = self.st.borrow_mut();
            if st.preedit.is_some() && !matches!(c, Move(_) | Select(_)) {
                st.compose(None);
            }
            (st.one_line, st.read_only, st.secret)
        };
        let step = self.hooks.borrow().step.clone();
        match c {
            Move(g @ (Go::Up | Go::Down | Go::PageUp | Go::PageDown)) if step.is_some() && !read_only => {
                step.unwrap()(match g { Go::Up => 1.0, Go::Down => -1.0, Go::PageUp => 10.0, _ => -10.0 });
            }
            Select(g @ (Go::Up | Go::Down)) if step.is_some() && !read_only => step.unwrap()(if g == Go::Up { 10.0 } else { -10.0 }),
            Move(g @ (Go::Up | Go::Down | Go::PageUp | Go::PageDown)) if one_line => {
                if !MAC {
                    return false;
                }
                self.step_to(if matches!(g, Go::Up | Go::PageUp) { Go::Start } else { Go::End }, false);
            }
            Move(g) => self.step_to(g, false),
            Select(g) => self.step_to(g, true),
            SelectAll => {
                let all = self.buffer.peek().len();
                self.pick(vec![Sel::new(0, all)], 0, None);
                self.offer(true);
            }
            Calm => {
                let st = self.st.borrow();
                let s = st.sels[st.main];
                if st.sels.len() == 1 && (s.is_empty() || st.code.is_none()) {
                    return false;
                }
                let one = if st.sels.len() > 1 { s } else { Sel::at(s.head.byte) };
                drop(st);
                self.pick(vec![one], 0, None);
            }
            Copy | Cut => {
                if secret {
                    return true;
                }
                let mut text = self.selected();
                if text.is_empty() {
                    let Some(line) = self.whole_lines() else { return true };
                    text = line;
                    LINE.with(|l| l.borrow_mut().clone_from(&text));
                }
                request(Request::CopyText(text));
                if c == Cut && !read_only {
                    self.buffer.close_step();
                    if self.selected().is_empty() { _ = self.edit_code(DeleteLines) } else { self.erase(Go::Left) }
                    self.buffer.close_step();
                }
            }
            _ if read_only => return matches!(c, Paste | Undo | Redo) || self.edit_code(c),
            Paste => if let Some(w) = self.win() {
                request(if ui(|u| u.pastes(self.outer.get())) { Request::Paste(w) } else { Request::PasteText(w) })
            },
            Undo | Redo => if let Some(s) = self.buffer.back(c == Undo) {
                self.put(s, true);
                self.edited(false, true);
            },
            Delete(g) => self.erase(g),
            Enter => {
                let submit = self.hooks.borrow().submit.clone();
                match submit {
                    Some(f) => f(&self.buffer.peek()),
                    None if one_line => return false,
                    None => return self.run(NewLine),
                }
            }
            NewLine if one_line => return false,
            NewLine => if !self.edit_code(NewLine) { self.insert("\n", Kind::Type) },
            _ => return self.edit_code(c),
        }
        true
    }

    fn key(&self, k: &KeyEvent) -> bool {
        if !k.down {
            return false;
        }
        let code = self.st.borrow().code.is_some();
        let let_out = std::mem::replace(&mut self.st.borrow_mut().let_out, k.key == Key::Escape);
        if let Some(c) = command(MAC, code, k) {
            return self.run(c);
        }
        let none = k.mods == Mods { shift: k.mods.shift, ..Mods::default() };
        if k.key == Key::Tab && code && none && !let_out && !self.st.borrow().read_only {
            return self.edit_code(if k.mods.shift { EditCommand::Outdent } else { EditCommand::Indent });
        }
        match &k.text {
            Some(t) if !t.is_empty() && !t.chars().any(char::is_control) => {
                if self.st.borrow().read_only {
                    return false;
                }
                if !self.type_code(t) {
                    self.insert(t, Kind::Type);
                }
                true
            }
            _ => false,
        }
    }

    // ---- Pointer ----

    /// The place under a point of the window, and the character that is there.
    pub(super) fn under(&self, (wx, wy): (f32, f32)) -> (TextPos, usize) {
        ui(|u| {
            let (x, y) = u.from_window(self.outer.get(), wx, wy);
            let st = &mut *self.st.borrow_mut();
            let (x, y) = st.point(u, self.inner.get(), x, y);
            let p = st.doc.hit(&mut u.text, x, y);
            let c = st.doc.caret(&mut u.text, p).main.x;
            let i = st.doc.paragraph_of(p.byte);
            let rtl = st.doc.layout(&mut u.text, i).is_rtl(0);
            let before = if rtl { c < x } else { c > x };
            let on = if before && p.byte > st.doc.start_of(i) { st.doc.prev_grapheme(p.byte) } else { p.byte };
            (TextPos { byte: st.back(p.byte), ..p }, st.back(on))
        })
    }
    fn unit(&self, unit: Unit, at: usize) -> Range<usize> {
        let rope = self.buffer.peek();
        match unit {
            Unit::Character => at..at,
            _ if self.st.borrow().secret => 0..rope.len(),
            Unit::Word => rope.word_at(at),
            Unit::Line => {
                let l = rope.line_of(at);
                rope.line_start(l)..rope.line_start(l + 1)
            }
        }
    }
    fn down(&self, e: &PointerEvent) -> bool {
        let at = (e.wx, e.wy);
        let (p, on) = self.under(at);
        self.st.borrow_mut().compose(None);
        let (sels, code) = {
            let st = self.st.borrow();
            (st.sels.clone(), st.code.is_some())
        };
        match e.button {
            PointerButton::Left => {}
            PointerButton::Middle if cfg!(target_os = "linux") && !self.st.borrow().read_only => {
                self.pick(vec![Sel { anchor: p.byte, head: p, goal: None }], 0, None);
                if let Some(w) = self.win() {
                    request(Request::PasteSelection(w));
                }
                return true;
            }
            _ => {
                // A menu is about what is selected, or else about where it opens.
                if !sels.iter().any(|s| s.start() <= on && on < s.end()) {
                    self.pick(vec![Sel { anchor: p.byte, head: p, goal: None }], 0, None);
                }
                return false;
            }
        }
        let numbers = e.x < self.st.borrow().gutter / self.st.borrow().scale;
        let unit = match e.clicks { _ if numbers => Unit::Line, 0 | 1 => Unit::Character, 2 => Unit::Word, _ => Unit::Line };
        let main = sels[self.st.borrow().main];
        let extends = e.mods.shift && e.clicks <= 1;
        let from = if extends { main.anchor..main.anchor } else if unit == Unit::Character { p.byte..p.byte } else { self.unit(unit, on) };
        let others = if e.mods.alt && code { sels } else { vec![] };
        self.st.borrow_mut().pressed = Some(Pressed { unit, from: from.clone(), others: others.clone(), at, drift: [0.0; 2] });
        if extends || unit != Unit::Character {
            self.drag_to(at);
        } else {
            let mut all = others;
            all.push(Sel { anchor: p.byte, head: p, goal: None });
            let main = all.len() - 1;
            self.pick(all, main, None);
        }
        true
    }
    /// Selects up to where the pointer is, and says how fast to scroll.
    fn drag_to(&self, at: (f32, f32)) {
        let (p, on) = self.under(at);
        let Some((unit, from, others)) = self.st.borrow().pressed.as_ref().map(|p| (p.unit, p.from.clone(), p.others.clone())) else { return };
        let sel = if unit == Unit::Character {
            Sel { anchor: from.start, head: p, goal: None }
        } else {
            let to = self.unit(unit, on);
            if to.start < from.start { Sel::new(from.end, to.start) } else { Sel::new(from.start, to.end.max(from.end)) }
        };
        let mut all = others;
        all.push(sel);
        let main = all.len() - 1;
        if self.st.borrow().sels.get(self.st.borrow().main) != Some(&sel) || all.len() > 1 {
            self.pick(all, main, None);
        }
        ui(|u| {
            let inner = self.inner.get();
            let (x, y) = u.from_window(inner, at.0, at.1);
            let r = u.n(inner).rect;
            let over = |v: f32, size: f32| if v < 0.0 { v } else { (v - size).max(0.0) };
            let speed = |d: f32| if d == 0.0 { 0.0 } else { d.signum() * (60.0 + d.abs() * 14.0).min(4000.0) };
            let mut v = [speed(over(x, r.w)), speed(over(y, r.h))];
            let st = &mut *self.st.borrow_mut();
            if st.one_line { v[1] = 0.0 }
            if st.style.wrap { v[0] = 0.0 }
            let Some(p) = &mut st.pressed else { return };
            p.at = at;
            if std::mem::replace(&mut p.drift, v) != v {
                let l = u.n(inner).layer.as_ref().unwrap().0;
                u.ops.push(Op::Drift(l, v.map(|v| v * st.scale)));
            }
        });
    }
    fn up(&self) {
        let p = self.st.borrow_mut().pressed.take();
        if let Some(p) = p {
            if p.drift != [0.0; 2] {
                ui(|u| {
                    let l = u.n(self.inner.get()).layer.as_ref().unwrap().0;
                    u.ops.push(Op::Drift(l, [0.0; 2]));
                });
            }
            self.offer(false);
            // What a line shows only around the cursor waited for this.
            self.touch();
        }
    }

    // ---- Everything else ----

    pub(super) fn event(&self, e: &Event) -> bool {
        match e {
            Event::Key(k) => self.key(k),
            Event::Down(p) => self.down(p),
            Event::Move(p) => {
                let held = self.st.borrow().pressed.is_some();
                if held {
                    self.drag_to((p.wx, p.wy));
                }
                held
            }
            Event::Up(_) | Event::Cancel => {
                self.up();
                false
            }
            Event::Paste(t) => {
                self.paste(t);
                true
            }
            Event::Ime(i) if !self.st.borrow().read_only => {
                self.ime(i);
                true
            }
            Event::DragOver(d) => d.text && !self.st.borrow().read_only,
            Event::DropText(t) => {
                if let Some(at) = ui(|u| u.window_of(self.outer.get()).and_then(|w| w.input.at)) {
                    let p = self.under(at).0;
                    self.pick(vec![Sel { anchor: p.byte, head: p, goal: None }], 0, None);
                    super::super::input::set_focus(self.outer.get());
                }
                self.paste(t);
                true
            }
            Event::Assist(a) => self.assist(a),
            _ => false,
        }
    }
    fn ime(&self, i: &Ime) {
        match i {
            Ime::Preedit { text, cursor } => {
                if !text.is_empty() && self.st.borrow().preedit.is_none() && self.st.borrow().sels.iter().any(|s| !s.is_empty()) {
                    self.erase(Go::Left);
                }
                {
                    let st = &mut *self.st.borrow_mut();
                    let at = st.sels[st.main].head.byte;
                    let text = text.replace('\n', " ");
                    let cursor = floor_char(&text, cursor.map_or(text.len(), |c| c.1));
                    st.compose(Some(Preedit { at, text, cursor }).filter(|p| !p.text.is_empty()));
                    (st.awake, st.follow) = (true, true);
                    st.reveal = Some(Reveal { at: None, glide: false, middle: false });
                }
                self.settle();
            }
            Ime::Commit(t) => {
                self.st.borrow_mut().compose(None);
                self.insert(t, Kind::Type);
                self.settle();
            }
            Ime::DeleteAround { before, after } => {
                self.st.borrow_mut().compose(None);
                let rope = self.buffer.peek();
                let s = self.st.borrow().sels[self.st.borrow().main];
                let edge = |b: usize| {
                    let mut b = b.min(rope.len());
                    while rope.byte(b).is_some_and(|c| c & 0xC0 == 0x80) {
                        b -= 1;
                    }
                    b
                };
                let r = edge(s.start().saturating_sub(*before))..edge(s.end().saturating_add(*after));
                self.edit(vec![(r, Rope::default())], Kind::Other, None);
            }
        }
    }
    fn assist(&self, a: &Assist) -> bool {
        let read_only = self.st.borrow().read_only;
        let step = self.hooks.borrow().step.clone();
        match a {
            Assist::Select { anchor, caret } => {
                // They count in what is shown: dots for a password, and with what is being composed.
                let [anchor, caret] = [*anchor, *caret].map(|b| self.st.borrow().back(b));
                self.pick(vec![Sel::new(anchor, caret)], 0, Some(Reveal { at: None, glide: false, middle: false }))
            }
            _ if read_only => return false,
            Assist::SetText(t) => {
                let all = self.buffer.peek().len();
                self.pick(vec![Sel::new(0, all)], 0, None);
                self.insert(t, Kind::Other);
            }
            Assist::Insert(t) => self.insert(t, Kind::Other),
            Assist::Increment if step.is_some() => step.unwrap()(1.0),
            Assist::Decrement if step.is_some() => step.unwrap()(-1.0),
            _ => return false,
        }
        true
    }
    /// What the right button offers.
    pub(super) fn menu(self: &Rc<Self>) -> Vec<crate::AppMenuItem> {
        let (some, change, secret) = {
            let st = &mut *self.st.borrow_mut();
            st.in_menu = true;
            (st.sels.iter().any(|s| !s.is_empty()), !st.read_only, st.secret)
        };
        let entry = |name: &str, keys: &str, on: bool, c: EditCommand| {
            let f = self.clone();
            item(name, move || {
                // What is pasted goes to where the focus is.
                El(f.outer.get()).focus();
                f.run(c);
            }).keys(keys).disabled(!on)
        };
        vec![
            entry("Cut", "cmd+x", some && change && !secret, EditCommand::Cut),
            entry("Copy", "cmd+c", some && !secret, EditCommand::Copy),
            entry("Paste", "cmd+v", change, EditCommand::Paste),
            separator(),
            entry("Select All", "cmd+a", !self.buffer.peek().is_empty(), EditCommand::SelectAll),
        ]
    }
    /// Selects what is in a field of one line, so that typing replaces it.
    pub(crate) fn ready_to_replace(&self) {
        if self.st.borrow().one_line {
            self.run(EditCommand::SelectAll);
        }
    }
    pub(super) fn focus(&self, _: bool) {
        let outer = self.outer.get();
        let Some((win, focused, active, by_key)) = ui(|u| u.window_of(outer).map(|w| (w.id, w.focus == outer, w.focused, w.by_key))) else { return };
        let (was, one_line) = {
            let st = &mut *self.st.borrow_mut();
            let was = std::mem::replace(&mut st.focused, focused);
            (st.active, st.awake) = (active, true);
            st.in_menu &= !focused;
            if !(focused && active) {
                (st.ime, st.around) = (None, None);
                st.compose(None);
            }
            (was, st.one_line)
        };
        if focused && !was && by_key && one_line {
            self.run(EditCommand::SelectAll);
        }
        if !(focused && active) {
            request(Request::Ime(win, None));
        }
        self.touch();
        if was && !focused {
            self.buffer.close_step();
            let left = self.hooks.borrow().left.clone();
            if let Some(f) = left {
                f();
            }
        }
    }
}
