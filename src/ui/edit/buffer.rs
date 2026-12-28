//! The text behind a field: what it is, how it changes, and how it was before.

use super::{Field, Sel};
use crate::{
    clock::now,
    reactive::{Scope, Signal, effect, scope, signal, untrack},
    text::Rope,
};
use std::{cell::{Cell, RefCell}, ops::Range, rc::{Rc, Weak}, time::{Duration, Instant}};

/// One place where text was replaced.
#[derive(Clone)]
pub(super) struct Change {
    pub at: usize,
    pub old: Rope,
    pub new: Rope,
}
impl Change {
    fn back(&self) -> Change {
        Change { at: self.at, old: self.new.clone(), new: self.old.clone() }
    }
}

/// What one press of undo takes back. Every change counts from the text after the one before it.
struct Step {
    changes: Vec<Change>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    /// Names the text it led to.
    id: u64,
}

/// Changes of the same kind that follow each other can become one step.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Type,
    Erase,
    Other,
}

#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    open: Option<(Kind, Instant)>,
    next: u64,
    /// The text that is on the disk.
    saved: u64,
    /// The text that undoing everything leads to.
    first: u64,
}

/// As many steps can be undone. A log that is written with `replace` all day would keep every line of it otherwise.
const STEPS: usize = 10_000;

impl History {
    /// Names the text of now.
    fn id(&self) -> u64 {
        self.undo.last().map_or(self.first, |s| s.id)
    }
}

struct Inner {
    rope: RefCell<Rope>,
    version: Signal<u64>,
    past: RefCell<History>,
    views: RefCell<Vec<Weak<Field>>>,
    bound: Cell<Option<Signal<String>>>,
    _scope: Scope,
}

/// The text of an editor. Copies are handles to the same text, so two editors can show it side by side, each with its
/// own cursor. It lives as long as something holds it.
#[derive(Clone)]
pub struct TextBuffer(Rc<Inner>);

impl From<Rope> for TextBuffer {
    fn from(r: Rope) -> TextBuffer {
        let (version, s) = scope(|| signal(0));
        TextBuffer(Rc::new(Inner { rope: RefCell::new(r), version, past: Default::default(), views: Default::default(), bound: Cell::new(None), _scope: s }))
    }
}
impl From<&str> for TextBuffer {
    fn from(s: &str) -> TextBuffer {
        Rope::from(s).into()
    }
}
impl From<String> for TextBuffer {
    fn from(s: String) -> TextBuffer {
        Rope::from(s).into()
    }
}
impl From<&TextBuffer> for TextBuffer {
    fn from(b: &TextBuffer) -> TextBuffer {
        b.clone()
    }
}
/// Keeps the signal and the text the same, whichever of them changes.
impl From<Signal<String>> for TextBuffer {
    fn from(s: Signal<String>) -> TextBuffer {
        let b = TextBuffer::from(s.peek());
        b.0.bound.set(Some(s));
        let weak = Rc::downgrade(&b.0);
        effect(move || s.with(|new| {
            let Some(b) = weak.upgrade().map(TextBuffer) else { return };
            if *b.0.rope.borrow() != **new {
                untrack(|| b.set(new));
            }
        }));
        b
    }
}

impl TextBuffer {
    /// The text, kept up to date in effects and closures that read it. A copy costs nothing.
    pub fn text(&self) -> Rope {
        self.0.version.get();
        self.peek()
    }
    /// The text as it is now.
    pub fn peek(&self) -> Rope {
        self.0.rope.borrow().clone()
    }
    /// Another text. What was the same at the start and end stays, and cursors in it as well. Clears what could be undone.
    pub fn set(&self, text: &str) {
        let old = self.peek();
        let old = old.get(0..old.len());
        let a = old.bytes().zip(text.bytes()).take_while(|b| b.0 == b.1).count();
        let a = crate::text::floor_char(&old, a);
        let b = old[a..].bytes().rev().zip(text[a..].bytes().rev()).take_while(|b| b.0 == b.1).count();
        let mut end = old.len() - b;
        while !old.is_char_boundary(end) {
            end += 1;
        }
        let new = &text[a..text.len() - (old.len() - end)];
        let next = self.0.past.borrow().next + 1;
        *self.0.past.borrow_mut() = History { next, saved: u64::MAX, ..Default::default() };
        if a < end || !new.is_empty() {
            self.apply(&Change { at: a, old: old[a..end].into(), new: new.into() });
            self.tell();
        }
    }
    /// Replaces a part, as if it had been typed: it can be undone. The range has to start and end between characters.
    #[track_caller]
    pub fn replace(&self, range: Range<usize>, with: &str) {
        self.edit(vec![(range, with.into())], Kind::Other, vec![], None);
    }
    /// Takes back the last change. False: there is none.
    pub fn undo(&self) -> bool {
        self.back(true).is_some()
    }
    /// Does again what was taken back. False: there is nothing.
    pub fn redo(&self) -> bool {
        self.back(false).is_some()
    }
    /// Whether there is something to take back.
    pub fn can_undo(&self) -> bool {
        self.0.version.get();
        !self.0.past.borrow().undo.is_empty()
    }
    /// Whether something was taken back.
    pub fn can_redo(&self) -> bool {
        self.0.version.get();
        !self.0.past.borrow().redo.is_empty()
    }
    /// Remembers the text of now as the one that is saved.
    pub fn mark_saved(&self) {
        {
            let mut p = self.0.past.borrow_mut();
            p.saved = p.id();
            p.open = None;
        }
        self.tell();
    }
    /// Whether it differs from what was last saved, or from the start.
    pub fn is_modified(&self) -> bool {
        self.0.version.get();
        let p = self.0.past.borrow();
        p.saved != p.id()
    }

    pub(super) fn attach(&self, f: &Rc<Field>) {
        let mut v = self.0.views.borrow_mut();
        v.retain(|v| v.strong_count() > 0);
        v.push(Rc::downgrade(f));
    }

    fn apply(&self, c: &Change) {
        let rope = {
            let mut r = self.0.rope.borrow_mut();
            r.replace(c.at..c.at + c.old.len(), c.new.clone());
            r.clone()
        };
        self.for_views(|v| v.changed(c, &rope));
    }
    /// Lets everybody know, once all changes are in.
    fn tell(&self) {
        if let Some(s) = self.0.bound.get().filter(|s| s.alive()) {
            let now = self.peek();
            // Whoever changes the text in an effect does not want to hear of it there.
            if untrack(|| s.with(|s| now != **s)) {
                s.set(now.to_string());
            }
        }
        self.0.version.update(|v| *v += 1);
        self.for_views(|v| v.told());
    }
    fn for_views(&self, mut f: impl FnMut(&Field)) {
        let single = {
            let v = self.0.views.borrow();
            (v.len() <= 1).then(|| v.first().and_then(Weak::upgrade))
        };
        match single {
            Some(Some(v)) => f(&v),
            Some(None) => {}
            None => self.views().iter().for_each(|v| f(v)),
        }
    }
    fn views(&self) -> Vec<Rc<Field>> {
        self.0.views.borrow().iter().filter_map(Weak::upgrade).collect()
    }

    /// Replaces ranges that are in order and do not touch. `before` and `after` are the cursors of who does it;
    /// without `after` they stand behind what is new. Returns them and whether anything changed.
    #[track_caller]
    pub(super) fn edit(&self, edits: Vec<(Range<usize>, Rope)>, kind: Kind, before: Vec<Sel>, after: Option<Vec<Sel>>) -> (Vec<Sel>, bool) {
        let rope = self.peek();
        let (mut changes, mut behind, mut moved) = (Vec::with_capacity(edits.len()), Vec::with_capacity(edits.len()), 0isize);
        for (r, new) in edits {
            let old = rope.slice(r.clone());
            let at = (r.start as isize + moved) as usize;
            moved += new.len() as isize - r.len() as isize;
            behind.push(Sel::at(at + new.len()));
            if !(r.is_empty() && new.is_empty()) {
                changes.push(Change { at, old, new });
            }
        }
        let after = after.unwrap_or(behind);
        if changes.is_empty() {
            return (after, false);
        }
        changes.iter().for_each(|c| self.apply(c));
        self.remember(changes, kind, before, after.clone());
        self.tell();
        (after, true)
    }

    fn remember(&self, changes: Vec<Change>, kind: Kind, before: Vec<Sel>, after: Vec<Sel>) {
        let mut p = self.0.past.borrow_mut();
        let p = &mut *p;
        p.redo.clear();
        p.next += 1;
        let joins = p.open.is_some_and(|(k, t)| k == kind && kind != Kind::Other && now() - t < Duration::from_secs(2)) && p.undo.last().is_some_and(|s| s.after == before);
        p.open = Some((kind, now()));
        // A new word is a new step, and so is a line.
        let word = kind == Kind::Type && joins && p.undo.last().is_some_and(|s| {
            let (last, new) = (&s.changes.last().unwrap().new, &changes.last().unwrap().new);
            let space = |r: &Rope, at: usize| r.byte(at).is_some_and(|b| b.is_ascii_whitespace());
            !last.is_empty() && space(last, last.len() - 1) && !space(new, 0) || new.byte(0) == Some(b'\n')
        });
        match p.undo.last_mut().filter(|_| joins && !word) {
            Some(s) => {
                match (&mut s.changes[..], &changes[..]) {
                    // Letter after letter, or one after the other erased, is one change.
                    ([a], [b]) if b.old.is_empty() && b.at == a.at + a.new.len() => a.new.replace(a.new.len()..a.new.len(), b.new.clone()),
                    ([a], [b]) if a.new.is_empty() && b.new.is_empty() && b.at + b.old.len() == a.at => {
                        a.old.replace(0..0, b.old.clone());
                        a.at = b.at;
                    }
                    _ => s.changes.extend(changes),
                }
                (s.after, s.id) = (after, p.next);
            }
            None => p.undo.push(Step { changes, before, after, id: p.next }),
        }
        if p.undo.len() >= STEPS + STEPS / 10 {
            p.first = p.undo.drain(..STEPS / 10).next_back().unwrap().id;
        }
    }
    /// What is typed next can be undone on its own.
    pub(super) fn close_step(&self) {
        self.0.past.borrow_mut().open = None;
    }
    /// The next edit belongs to the step of the last one, whatever it is.
    pub(super) fn amend(&self, edits: Vec<(Range<usize>, Rope)>, after: Vec<Sel>) {
        self.edit(edits, Kind::Other, vec![], Some(after));
        let mut p = self.0.past.borrow_mut();
        if p.undo.len() > 1 {
            let last = p.undo.pop().unwrap();
            let s = p.undo.last_mut().unwrap();
            s.changes.extend(last.changes);
            (s.after, s.id) = (last.after, last.id);
        }
    }

    /// One step back, or forward again. Returns where the cursors were.
    pub(super) fn back(&self, undo: bool) -> Option<Vec<Sel>> {
        let s = {
            let mut p = self.0.past.borrow_mut();
            p.open = None;
            if undo { p.undo.pop() } else { p.redo.pop() }
        }?;
        let sels = if undo {
            s.changes.iter().rev().for_each(|c| self.apply(&c.back()));
            s.before.clone()
        } else {
            s.changes.iter().for_each(|c| self.apply(c));
            s.after.clone()
        };
        let mut p = self.0.past.borrow_mut();
        if undo { p.redo.push(s) } else { p.undo.push(s) }
        drop(p);
        self.tell();
        Some(sels)
    }
}
