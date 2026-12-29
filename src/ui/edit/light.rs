//! Highlighting. The app says how to colour one line, given what the line before it left open. Lines in view are
//! done before they are painted; what a line far down begins with is worked out on another thread.

use super::*;
use std::{collections::BTreeMap, sync::Arc};

/// How a line of an editor looks.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct LineLook {
    /// Styles of its parts, in order.
    pub spans: Vec<SpanRun>,
    /// Where it wraps, the text goes on below this byte of the line, as in lists. Below 0: the text up to there stands
    /// outside, to the left of all others, as the marks of headings do.
    pub hang: i32,
    /// Behind the line, as wide as the text. Lines with the same one below each other are one block with round corners.
    pub block: Option<Color>,
    /// A bar at the start of the line, as next to a quotation.
    pub bar: Option<Color>,
    /// A thin line across the middle of it.
    pub rule: Option<Color>,
    /// Drawings in the place of text.
    pub signs: Vec<Sign>,
}
/// An [`icon`](crate::icon) in an editor, in the place of text whose span keeps room for it with [`SpanStyle::object`].
#[derive(Clone, PartialEq, Debug)]
pub struct Sign {
    /// Where that span starts in the line.
    pub at: usize,
    /// As for `icon`.
    pub icon: &'static str,
    /// Of the drawing.
    pub color: Color,
}

/// Colours one line at a time: gets the state the line before left behind (0 at the start) and the line, adds the
/// styles in order, and returns the state for the next line, such as "inside a comment".
#[derive(Clone)]
pub struct Highlight(Arc<Rule>);
type Rule = dyn Fn(u64, &str, Option<usize>, &mut LineLook) -> u64 + Send + Sync;

impl Highlight {
    /// `f` colours one line. It gets what it returned for the line before (0 for the first one) and the line, and adds
    /// spans.
    pub fn new(f: impl Fn(u64, &str, &mut Vec<SpanRun>) -> u64 + Send + Sync + 'static) -> Highlight {
        Highlight(Arc::new(move |state, line, _, look: &mut LineLook| f(state, line, &mut look.spans)))
    }
    /// The same for whole lines: `f` also learns where in the line the cursor is, if it is there, so that it can show around
    /// it what is hidden elsewhere, such as the marks of Markdown. What it returns must not depend on that.
    pub fn lines(f: impl Fn(u64, &str, Option<usize>, &mut LineLook) -> u64 + Send + Sync + 'static) -> Highlight {
        Highlight(Arc::new(f))
    }
}

/// Between two lines whose state is remembered.
const STEP: usize = 64;
/// Lines done in one go on the other thread.
const CHUNK: usize = 40_000;
/// Up to this many lines are gone through at once rather than guessing.
const NEAR: usize = 2000;
/// How far below what is seen things are found out in advance. The rest of a long text may never be looked at.
const AHEAD: usize = 4000;
/// Nobody reads further than this in one line.
const LONG: usize = 20_000;

/// A coloured line: the states before and after, where a cursor was in it, and what is not in the document.
struct Done {
    states: (u64, u64),
    here: Option<usize>,
    look: LineLook,
}

pub(super) struct Lights {
    rule: Highlight,
    /// What a line begins with, for every 64th or so, in order.
    points: Vec<(usize, u64)>,
    /// Lines that changed since: what comes after the first of them is not certain.
    open: Vec<usize>,
    /// Lines that are coloured.
    done: BTreeMap<usize, Done>,
    guessed: bool,
    /// One change since the last look, with everything around it known.
    alone: bool,
    busy: bool,
}

impl Lights {
    pub fn new(rule: Highlight) -> Lights {
        Lights { rule, points: vec![(0, 0)], open: vec![0], done: BTreeMap::new(), guessed: false, alone: false, busy: false }
    }

    /// `seen`: the lines that will be coloured next.
    pub fn changed(&mut self, first: usize, old: usize, new: usize, seen: &Range<usize>) {
        self.alone = !self.guessed && seen.contains(&first) && self.open.first().is_none_or(|o| *o > seen.end);
        let to = |l: usize| if l >= first + old { l - old + new } else { l };
        self.points.retain(|p| p.0 <= first || p.0 >= first + old);
        let k = self.points.partition_point(|p| p.0 <= first);
        self.open.retain(|p| *p <= first || *p >= first + old);
        if old != new {
            self.points[k..].iter_mut().for_each(|p| p.0 = to(p.0));
            self.open.iter_mut().for_each(|p| if *p > first { *p = to(*p) });
            let after = self.done.split_off(&first);
            self.done.extend(after.into_iter().filter(|d| d.0 >= first + old).map(|(l, s)| (to(l), s)));
        } else {
            (first..first + old).for_each(|l| _ = self.done.remove(&l));
        }
        // What follows in view is looked at again as far as it changes. The rest could go unnoticed.
        let mut end = first + new;
        while self.done.contains_key(&end) {
            end += 1;
        }
        let near = seen.contains(&first);
        self.done.retain(|l, _| *l < first || near && *l < end);
        // Every line that is new may leave something else behind.
        let last = first + new - 1;
        for l in if new > 1 { vec![first, last] } else { vec![first] } {
            if let Err(i) = self.open.binary_search(&l) {
                self.open.insert(i, l);
            }
        }
    }

    fn sure(&self) -> usize {
        self.open.first().copied().unwrap_or(usize::MAX)
    }
    /// What a line begins with. Guessed if that would take too long.
    fn before(&mut self, rope: &Rope, line: usize) -> u64 {
        let known = &self.points[..self.points.partition_point(|p| p.0 <= line.min(self.sure()))];
        let (mut at, mut state) = known.last().copied().unwrap_or((0, 0));
        if line - at > NEAR {
            (at, state) = (line.saturating_sub(STEP), 0);
            self.guessed = true;
        }
        let mut none = LineLook::default();
        for l in rope.lines_from(at).take(line - at) {
            state = self.rule.line(&l, state, None, &mut none);
            none.clear();
        }
        state
    }
}

impl Highlight {
    pub(super) fn line(&self, line: &str, state: u64, here: Option<usize>, out: &mut LineLook) -> u64 {
        self.0(state, &line[..crate::text::floor_char(line, LONG)], here, out)
    }
}
impl LineLook {
    fn clear(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        spans.clear();
        *self = LineLook { spans, ..Default::default() };
    }
}

impl State {
    /// What is behind and next to a line, as far as it is coloured.
    pub(super) fn line_look(&self, line: usize) -> Option<&LineLook> {
        self.light.as_ref()?.done.get(&line).map(|d| &d.look)
    }
    /// Colours lines that are about to be painted. Returns whether some may have another height now.
    pub(super) fn colour(&mut self, lines: Range<usize>) -> bool {
        if self.light.is_none() {
            return false;
        }
        // While something is being selected nothing moves away under the pointer.
        let mut one_here = None;
        let mut many_here = None;
        let tracks_here = self.pressed.is_none();
        if tracks_here && (self.focused || self.in_menu) {
            let place = |s: &Sel| {
                let at = self.out(s.head.byte);
                let l = self.doc.paragraph_of(at);
                (l, at - self.doc.start_of(l))
            };
            if self.sels.len() == 1 {
                one_here = Some(place(&self.sels[0]));
            } else {
                many_here = Some(self.sels.iter().map(place).collect::<Vec<_>>());
            }
        }
        let Some(l) = &mut self.light else { return false };
        let mut moved = false;
        // Shown is one line more or less than the buffer has only while something is composed, which has no line feeds.
        let mut state = None;
        for i in lines.clone() {
            let had = l.done.get(&i);
            let here = if !tracks_here {
                had.and_then(|d| d.here)
            } else if let Some(h) = &many_here {
                h.iter().find(|h| h.0 == i).map(|h| h.1)
            } else {
                one_here.filter(|h| h.0 == i).map(|h| h.1)
            };
            if let Some(d) = had && d.here == here && state.is_none_or(|s| s == d.states.0) {
                state = Some(d.states.1);
                continue;
            }
            let rope = self.doc.rope().clone();
            let before = state.unwrap_or_else(|| l.before(&rope, i));
            let mut look = LineLook::default();
            let after = l.rule.line(&rope.line(i), before, here, &mut look);
            let mut spans = std::mem::take(&mut look.spans);
            // What is being composed keeps its line.
            let line = self.preedit.as_ref().filter(|p| self.doc.paragraph_of(p.at) == i).and_then(|_| self.doc.spans(i).iter().find(|s| s.style == composing()).cloned());
            if let Some(u) = line {
                spans.retain(|s| s.range.end <= u.range.start || s.range.start >= u.range.end);
                spans.insert(spans.partition_point(|s| s.range.start < u.range.start), u);
            }
            self.doc.set_hang(i, look.hang);
            if self.doc.spans(i) != spans {
                self.doc.set_spans(i, spans);
            }
            moved |= self.doc.known(i).is_none();
            l.done.insert(i, Done { states: (before, after), here, look });
            state = Some(after);
            // A change that leaves behind what was there before, as most do, is dealt with.
            if l.alone && l.done.get(&(i + 1)).is_some_and(|d| d.states.0 == after) && l.open.first().is_some_and(|o| lines.contains(o)) {
                l.open.retain(|o| *o > i);
                l.alone = false;
            }
        }
        l.alone = false;
        if l.done.len() > 1000 {
            let near = lines.start.saturating_sub(200)..lines.end + 200;
            l.done.retain(|i, _| near.contains(i));
            self.doc.keep_spans(near);
        }
        moved
    }
}
pub(super) fn composing() -> SpanStyle {
    SpanStyle { underline: Some(Underline::default()), ..Default::default() }
}

impl Field {
    /// Goes on finding out what lines begin with, if that is still open and matters for what is seen.
    pub(super) fn go_on(&self) {
        self.st.borrow_mut().go_on(self);
    }
}
impl State {
    pub(super) fn go_on(&mut self, f: &Field) {
        let far = self.seen.end + AHEAD;
        let (rule, start, state, old, stop) = {
            let Some(l) = &mut self.light else { return };
            // No use for it when the text is short.
            if l.busy || l.open.first().is_none_or(|o| *o + NEAR > far) || f.buffer.peek().lines() <= NEAR {
                return;
            }
            l.busy = true;
            let k = l.points.partition_point(|p| p.0 <= l.open[0]).max(1) - 1;
            let (at, state) = l.points[k];
            let old: Vec<(usize, u64)> = l.points[k + 1..].iter().copied().take_while(|p| p.0 <= at + CHUNK).collect();
            // Where the last change was, or later: only then can both come out the same for good.
            let stop = l.open[0];
            (l.rule.clone(), at, state, old, stop)
        };
        let rope = f.buffer.peek();
        let me = f.me.clone();
        let mine = rule.clone();
        crate::task::background(move || {
            let (mut at, mut state, mut new, mut same) = (start, state, vec![], false);
            let end = rope.lines().min(start + CHUNK).min(far.max(stop + 2 * STEP));
            let (mut old, mut none) = (old.into_iter().peekable(), LineLook::default());
            for l in rope.lines_from(start) {
                if at >= end {
                    break;
                }
                state = rule.line(&l, state, None, &mut none);
                none.clear();
                at += 1;
                while old.next_if(|o| o.0 < at).is_some() {}
                if at > stop && old.peek() == Some(&(at, state)) {
                    same = true;
                    break;
                }
                if at.is_multiple_of(STEP) || at == end {
                    new.push((at, state));
                }
            }
            (rope, start, at, new, same)
        }, move |(rope, start, at, new, same)| {
            let quick = same && at <= stop + STEP;
            let mut seen = false;
            let Some(f) = me.upgrade() else { return };
            {
                let st = &mut *f.st.borrow_mut();
                // Another rule may have taken the place of this one.
                let Some(l) = st.light.as_mut().filter(|l| Arc::ptr_eq(&l.rule.0, &mine.0)) else { return };
                l.busy = false;
                if f.buffer.peek().same(&rope) {
                    let (a, b) = (l.points.partition_point(|p| p.0 <= start), l.points.partition_point(|p| p.0 < at + !same as usize));
                    l.points.splice(a..b.max(a), new);
                    l.open.retain(|o| *o >= at);
                    if !same && at < rope.lines() {
                        l.open.insert(0, at);
                        l.open.dedup();
                    }
                    seen = at >= st.seen.start && (std::mem::take(&mut l.guessed) || !quick);
                    if seen {
                        l.done.clear();
                    }
                }
            }
            if seen {
                f.touch();
            }
            f.go_on();
        });
    }
}
