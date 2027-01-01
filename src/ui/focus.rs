//! Where the keyboard goes: Tab order, arrow keys inside groups, dialogs that keep focus, focus that
//! survives its element, and the ring that shows it.

use super::{shortcut::Shortcut, *};
use crate::{clock, input::*};
use std::time::{Duration, Instant};

/// How arrow keys move through a group. Tab enters and leaves it as one stop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrows {
    /// Left and right, round and round.
    Row,
    /// Up and down, round and round.
    Column,
    /// All four, one after the other.
    Any,
    /// To whatever is nearest in that direction: tables and grids.
    Grid,
}

/// What an element has to do with the keyboard.
#[derive(Default)]
pub(crate) struct Keys {
    group: Option<Arrows>,
    /// The member of the group Tab goes back to.
    last: Option<NodeId>,
    pub skip_tab: bool,
    keep_focus: bool,
    no_ring: bool,
    /// Last scroll asked for by `reveal`, while it may still be on its way.
    goal: Option<([f32; 2], Instant)>,
    pub shortcuts: Vec<Shortcut>,
}

impl Keys {
    pub fn shown(&self) -> String {
        self.shortcuts.first().map(|s| s.shown()).unwrap_or_default()
    }
}

/// An element that keeps focus inside while it is shown.
pub(crate) struct Scope {
    /// NONE once it is gone.
    node: NodeId,
    /// While open: its window, and what had focus before.
    open: Option<(WindowId, NodeId)>,
    /// Lies above all others, like a guided tour. The last ones of the list.
    above: bool,
}

/// Focus whose element went away: where it was, and what it was in.
#[derive(Clone, Copy)]
pub(crate) struct Lost {
    near: NodeId,
    rect: Rect,
}

/// How keyboard focus is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FocusRing {
    /// Of the ring.
    pub color: Color,
    /// How thick it is.
    pub width: f32,
    /// Free space between the element and the ring.
    pub gap: f32,
}
impl Default for FocusRing {
    fn default() -> Self {
        FocusRing { color: rgb(0x3B8CFF), width: 2.0, gap: 2.0 }
    }
}

/// The ring is a layer of its own, so it moves with what it surrounds and lies above its neighbours.
#[derive(Default)]
pub(crate) struct Ring {
    pub style: FocusRing,
    layer: Option<LayerId>,
    /// The element whose layer it hangs on, and what is drawn there now.
    pub host: Option<NodeId>,
    drawn: Option<(NodeId, Rect, [f32; 4], f32, FocusRing)>,
}

/// How the ring around the focused element looks from now on.
pub fn set_focus_ring(r: FocusRing) {
    ui(|u| u.ring.style = r);
}

impl El {
    /// Has focus as soon as it appears.
    pub fn autofocus(self) -> El {
        ui(|u| u.focus_later(self.0));
        self
    }
    /// Arrow keys move between the elements inside, and Tab treats them as one. Toolbars, tab lists,
    /// menus, radio groups, trees (by their role) and virtual lists do this by themselves.
    pub fn arrow_keys(self, a: Arrows) -> El {
        self.ext(|e| e.keys.group = Some(a))
    }
    /// While the element is shown, focus stays inside; afterwards it goes back to where it was.
    /// For dialogs, menus and popups. With `modal` in its semantics, shortcuts outside rest too.
    pub fn focus_scope(self) -> El {
        self.scope_at(false)
    }
    /// A scope that is `above` keeps the focus from those that open beneath it.
    pub(crate) fn scope_at(self, above: bool) -> El {
        ui(|u| {
            let at = u.scopes.iter().rposition(|s| above || !s.above).map_or(0, |i| i + 1);
            u.scopes.insert(at, Scope { node: self.0, open: None, above });
        });
        self
    }
    /// Can be focused with a click or from code, but Tab passes by.
    pub fn skip_tab(self) -> El {
        self.ext(|e| e.keys.skip_tab = true)
    }
    /// Pressing it leaves focus where it is, as the buttons of a text editor should.
    pub fn keep_focus(self) -> El {
        self.ext(|e| e.keys.keep_focus = true)
    }
    /// Turn the ring off for elements that show focus themselves.
    pub fn focus_ring(self, on: bool) -> El {
        self.ext(|e| e.keys.no_ring = !on)
    }
    /// Scrolls everything around the element so it can be seen.
    pub fn reveal(self) -> El {
        ui(|u| u.reveal(self.0));
        self
    }
}

impl Ext {
    /// Everything that can be clicked can be used with the keyboard.
    pub fn takes_focus(&self) -> bool {
        (self.focusable || self.on_click.is_some()) && !self.semantics.disabled && !self.semantics.hidden
    }
    pub fn keeps_focus(&self) -> bool {
        self.keys.keep_focus
    }
}

impl El {
    /// Gives the focus to a row of a virtual list, however far away. The row is built and scrolled to first.
    pub fn focus_row(self, row: usize) {
        call(ui(|u| {
            u.want_row = Some((self.0, row));
            u.show_row(self.0, row);
            u.focus_wanted_row()
        }));
    }
}

/// Brings focus up to date with what is on screen: new scopes, autofocus, elements that went away.
pub(crate) fn settle_focus() {
    if ui(|u| u.focus_is_settled()) {
        return;
    }
    let calls = ui(|u| u.settle_focus());
    call(calls);
}

/// Asks an element to do something on behalf of assistive technology.
pub fn assist(el: El, what: Assist) -> bool {
    let Some((win, s, click, focus)) = ui(|u| {
        let n = u.nodes.get(el.0 as usize).filter(|n| n.live)?;
        let (click, focus) = n.ext.as_ref().map_or((None, false), |e| (e.on_click.clone(), e.takes_focus()));
        Some((u.window_of(el.0)?.id, u.meaning(el.0), click, focus))
    }) else {
        return false;
    };
    if s.disabled {
        return false;
    }
    if deliver(el.0, &Event::Assist(what.clone())) {
        return true;
    }
    let key = |key| {
        let k = |down| Event::Key(KeyEvent { key, text: None, mods: Mods::default(), down, repeat: false });
        let used = deliver(el.0, &k(true));
        deliver(el.0, &k(false));
        used
    };
    match what {
        Assist::Click => match click {
            Some(f) => {
                f();
                true
            }
            None => {
                // Something that only listens to the pointer.
                let b = el.bounds();
                let (x, y) = (b.w / 2.0, b.h / 2.0);
                let p = PointerEvent { x, y, wx: b.x + x, wy: b.y + y, button: PointerButton::Left, clicks: 1, mods: Mods::default() };
                deliver(el.0, &Event::Down(p.clone())) && deliver(el.0, &Event::Up(p))
            }
        },
        Assist::Focus if focus => {
            call(ui(|u| {
                u.win(win).unwrap().by_key = true;
                u.focus(win, el.0)
            }));
            true
        }
        Assist::Increment => key(Key::Up) || key(Key::Right),
        Assist::Decrement => key(Key::Down) || key(Key::Left),
        Assist::Expand | Assist::Collapse if s.expanded.is_some() => {
            if s.expanded != Some(what == Assist::Expand) {
                if let Some(f) = click {
                    f()
                }
            }
            true
        }
        Assist::ScrollIntoView => {
            ui(|u| u.reveal(el.0));
            true
        }
        _ => false,
    }
}

/// What unhandled keys do for focus: Tab, arrows in groups, first letters in lists. Returns whether it was used.
pub(crate) fn navigate(win: WindowId, k: &KeyEvent) -> bool {
    if k.key == Key::Tab && !k.mods.ctrl && !k.mods.alt && !k.mods.meta {
        call(ui(|u| u.move_focus(win, k.mods.shift)));
        return true;
    }
    if k.mods != Mods::default() {
        return false;
    }
    let Some(now) = ui(|u| u.win(win).map(|w| w.focus)).filter(|f| *f != NONE) else { return false };
    // Left and right close and open parts of a tree.
    let open = ui(|u| u.n(now).ext.as_ref().filter(|e| e.semantics.role == Role::TreeItem).and_then(|e| e.semantics.expanded));
    match (k.key, open) {
        (Key::Right, Some(false)) => return assist(El(now), Assist::Expand),
        (Key::Left, Some(true)) => return assist(El(now), Assist::Collapse),
        _ => {}
    }
    let (used, calls, click) = ui(|u| {
        let Some(group) = u.group_of(now) else { return (false, vec![], None) };
        if let Some(used) = u.move_in_list(group, now, k.key) {
            return used;
        }
        let Some(to) = u.next_in_group(group, now, k) else { return (false, vec![], None) };
        // Choosing by moving, as people expect of radio buttons and tabs.
        let follows = u.n(group).ext.as_ref().is_some_and(|e| matches!(e.semantics.role, Role::RadioGroup | Role::TabList));
        let click = u.n(to).ext.as_ref().filter(|_| follows && to != now).and_then(|e| e.on_click.clone());
        (true, u.focus(win, to), click)
    });
    call(calls);
    if let Some(f) = click {
        f()
    }
    used
}

impl Ui {
    // ---- Asking about elements ----

    pub fn inside(&self, mut id: NodeId, of: NodeId) -> bool {
        while id != of {
            if id == NONE {
                return false;
            }
            id = self.n(id).parent;
        }
        true
    }
    /// Shown and enabled, with everything around it up to `root`.
    pub fn usable(&self, mut id: NodeId, root: NodeId) -> bool {
        loop {
            let n = self.n(id);
            if !n.live || n.st.away() || n.ext.as_ref().is_some_and(|e| e.semantics.disabled || e.semantics.hidden) {
                return false;
            }
            if id == root {
                return true;
            }
            id = n.parent;
            if id == NONE {
                return false;
            }
        }
    }
    /// All usable elements from `root` down, in reading order.
    pub fn under(&self, root: NodeId) -> Vec<NodeId> {
        let (mut out, mut todo) = (vec![], vec![root]);
        while let Some(i) = todo.pop() {
            let n = self.n(i);
            if !n.st.away() && !n.ext.as_ref().is_some_and(|e| e.semantics.disabled || e.semantics.hidden) {
                out.push(i);
                todo.extend(n.children.iter().rev());
            }
        }
        out
    }
    pub fn is_text_field(&self, id: NodeId) -> bool {
        let Some(e) = self.n(id).ext.as_ref() else { return false };
        if e.edit.is_some() || e.semantics.role == Role::TextInput || e.semantics.text.is_some() {
            return true;
        }
        if e.widget.is_none() {
            return false;
        }
        let m = self.meaning(id);
        m.role == Role::TextInput || m.text.is_some()
    }
    fn takes_focus(&self, id: NodeId) -> bool {
        self.n(id).ext.as_ref().is_some_and(|e| e.takes_focus())
    }
    fn arrows(&self, id: NodeId) -> Option<Arrows> {
        let e = self.n(id).ext.as_ref()?;
        e.keys.group.or(match e.semantics.role {
            Role::Toolbar | Role::TabList | Role::MenuBar => Some(Arrows::Row),
            Role::Menu | Role::Tree | Role::ListBox => Some(Arrows::Column),
            Role::RadioGroup => Some(Arrows::Any),
            _ => e.list.map(|_| Arrows::Column),
        })
    }
    fn group_of(&self, id: NodeId) -> Option<NodeId> {
        let mut p = self.n(id).parent;
        while p != NONE {
            if self.arrows(p).is_some() {
                return Some(p);
            }
            p = self.n(p).parent;
        }
        None
    }
    /// The scope that has the keyboard: the one opened last.
    fn scope(&self, win: WindowId) -> Option<NodeId> {
        self.scopes.iter().rev().find(|s| s.node != NONE && s.open.is_some_and(|o| o.0 == win)).map(|s| s.node)
    }
    /// Something above everything has the keyboard, and `id` is not in it.
    fn kept_from(&self, win: WindowId, id: NodeId) -> bool {
        let top = self.scopes.last().filter(|s| s.above && s.node != NONE && s.open.is_some_and(|o| o.0 == win));
        top.is_some_and(|s| !self.inside(id, s.node))
    }
    pub fn modal(&self, win: WindowId) -> Option<NodeId> {
        self.scope(win).filter(|s| self.n(*s).ext.as_ref().is_some_and(|e| e.semantics.modal))
    }

    /// Where Tab stops below `root`. `also` is included, wherever it is, with false if it is not a stop.
    fn stops(&self, root: NodeId, also: NodeId) -> Vec<(NodeId, bool)> {
        let mut out = vec![];
        self.add_stops(root, also, true, &mut out);
        out
    }
    fn add_stops(&self, id: NodeId, also: NodeId, top: bool, out: &mut Vec<(NodeId, bool)>) {
        let n = self.n(id);
        let e = n.ext.as_deref();
        if n.st.away() || e.is_some_and(|e| e.semantics.hidden || e.semantics.disabled) {
            return;
        }
        let from = out.len();
        if e.is_some_and(|e| e.takes_focus()) {
            out.push((id, !e.unwrap().keys.skip_tab));
        } else if id == also {
            out.push((id, false));
        }
        if !top && self.arrows(id).is_some() {
            let inner = self.members(id);
            if let Some(stop) = self.entry(id, &inner) {
                if also != stop && inner.contains(&also) {
                    out.push((also, false));
                }
                out.push((stop, true));
            }
        } else {
            for &c in &n.children {
                self.add_stops(c, also, false, out);
            }
        }
        // What scrolls but has nothing to focus inside gets focus itself, so the keys can move it.
        if out.len() == from && self.overflows(id) {
            out.push((id, true));
        }
    }
    fn overflows(&self, id: NodeId) -> bool {
        let n = self.n(id);
        n.ext.as_ref().is_some_and(|e| (e.scrolls[0] && e.scroll_size.0 > n.rect.w + 0.5) || (e.scrolls[1] && e.scroll_size.1 > n.rect.h + 0.5))
    }
    /// What the arrow keys of a group reach. An inner group counts as one.
    pub(super) fn members(&self, group: NodeId) -> Vec<NodeId> {
        let mut out = vec![];
        for &c in &self.n(group).children {
            self.add_stops(c, NONE, false, &mut out);
        }
        out.into_iter().map(|s| s.0).collect()
    }
    /// Where Tab enters a group: where it was last, or at what is chosen, or at the start.
    fn entry(&self, group: NodeId, members: &[NodeId]) -> Option<NodeId> {
        let last = self.n(group).ext.as_ref().and_then(|e| e.keys.last).filter(|l| members.contains(l));
        let chosen = || members.iter().copied().find(|m| {
            // Menus begin at the top, whatever has a tick.
            self.n(*m).ext.as_ref().map(|e| &e.semantics).is_some_and(|s| (s.checked == Some(true) || s.selected == Some(true)) && !matches!(s.role, Role::MenuItemCheckbox | Role::MenuItemRadio))
        });
        // In a list, the first row that can be seen.
        let seen = || {
            let e = self.n(group).ext.as_ref().filter(|e| e.list.is_some())?;
            let top = self.bounds(group).y + self.n(group).st.pad[1];
            members.iter().copied().find(|m| self.bounds(*m).y >= top - 0.5).filter(|_| e.scroll_at[1] > 0.0)
        };
        chosen().filter(|_| last.is_none() || self.follows(group)).or(last).or_else(seen).or(members.first().copied())
    }
    fn follows(&self, group: NodeId) -> bool {
        self.n(group).ext.as_ref().is_some_and(|e| matches!(e.semantics.role, Role::RadioGroup | Role::TabList))
    }

    // ---- Moving ----

    fn active_focus(&self, id: NodeId) -> bool {
        let n = self.n(id);
        !n.st.away() && !n.ext.as_ref().is_some_and(|e| e.semantics.hidden || e.semantics.disabled)
    }

    /// First (or last when `back`) Tab stop in `id`, and whether `add_stops` would emit anything in it.
    fn first_stop_in(&self, id: NodeId, top: bool, back: bool) -> (Option<NodeId>, bool) {
        if !self.active_focus(id) {
            return (None, false);
        }
        let e = self.n(id).ext.as_deref();
        let own = e.is_some_and(|e| e.takes_focus());
        let own_tab = own && !e.unwrap().keys.skip_tab;
        if !back && own_tab {
            return (Some(id), true);
        }
        let mut any = own;
        if !top && self.arrows(id).is_some() {
            let inner = self.members(id);
            if let Some(stop) = self.entry(id, &inner) {
                return (Some(stop), true);
            }
        } else if !back {
            for &c in &self.n(id).children {
                let (found, a) = self.first_stop_in(c, false, false);
                any |= a;
                if found.is_some() {
                    return (found, true);
                }
            }
        } else {
            for &c in self.n(id).children.iter().rev() {
                let (found, a) = self.first_stop_in(c, false, true);
                any |= a;
                if found.is_some() {
                    return (found, true);
                }
            }
        }
        if back && own_tab {
            return (Some(id), true);
        }
        if !any && self.overflows(id) {
            return (Some(id), true);
        }
        (None, any)
    }

    /// Next (or previous when `back`) Tab stop from `now` below `root`, matching `stops(root, now)`.
    pub(crate) fn next_stop(&self, root: NodeId, now: NodeId, back: bool) -> Option<NodeId> {
        if now == NONE || !self.usable(now, root) {
            return self.first_stop_in(root, true, back).0;
        }
        // An outer non-root arrows group collapses its descendants to one Tab stop.
        let mut group = None;
        let mut p = if now == root { NONE } else { self.n(now).parent };
        while p != NONE && p != root {
            if self.arrows(p).is_some() {
                group = Some(p);
            }
            p = self.n(p).parent;
        }
        let start = if let Some(g) = group {
            let inner = self.members(g);
            let entry = self.entry(g, &inner);
            let Some(stop) = entry.filter(|_| inner.contains(&now)) else {
                return self.first_stop_in(root, true, back).0;
            };
            if !back && stop != now {
                return Some(stop);
            }
            if back && self.n(g).ext.as_ref().is_some_and(|e| e.takes_focus() && !e.keys.skip_tab) {
                return Some(g);
            }
            g
        } else {
            if !back {
                if now != root && self.arrows(now).is_some() {
                    if let Some(s) = self.entry(now, &self.members(now)) {
                        return Some(s);
                    }
                } else {
                    for &c in &self.n(now).children {
                        if let Some(s) = self.first_stop_in(c, false, false).0 {
                            return Some(s);
                        }
                    }
                }
            }
            now
        };
        let mut cur = start;
        while cur != root {
            let p = self.n(cur).parent;
            let kids = &self.n(p).children;
            if let Some(pos) = kids.iter().position(|&c| c == cur) {
                if !back {
                    for &sib in &kids[pos + 1..] {
                        if let Some(s) = self.first_stop_in(sib, false, false).0 {
                            return Some(s);
                        }
                    }
                } else {
                    for &sib in kids[..pos].iter().rev() {
                        if let Some(s) = self.first_stop_in(sib, false, true).0 {
                            return Some(s);
                        }
                    }
                }
            }
            if back && self.n(p).ext.as_ref().is_some_and(|e| e.takes_focus() && !e.keys.skip_tab) {
                return Some(p);
            }
            cur = p;
        }
        self.first_stop_in(root, true, back).0
    }

    /// Tab order is the order in the tree.
    pub fn move_focus(&mut self, win: WindowId, back: bool) -> Calls {
        let Some((root, now)) = self.win(win).map(|w| (w.root, w.focus)) else { return vec![] };
        let top = self.scope(win).unwrap_or(root);
        self.next_stop(top, now, back).map_or(vec![], |s| self.focus(win, s))
    }

    fn next_in_group(&self, group: NodeId, now: NodeId, k: &KeyEvent) -> Option<NodeId> {
        let kind = self.arrows(group)?;
        let all = self.members(group);
        let at = all.iter().position(|m| self.inside(now, *m))?;
        let n = all.len();
        let step = |d: usize| Some(all[(at + d) % n]);
        let (sideways, upright) = (kind != Arrows::Column, kind != Arrows::Row);
        match k.key {
            Key::Home => all.first().copied(),
            Key::End => all.last().copied(),
            Key::Left | Key::Right | Key::Up | Key::Down if kind == Arrows::Grid => {
                let r = self.bounds(all[at]);
                let side = matches!(k.key, Key::Left | Key::Right);
                let sign = if matches!(k.key, Key::Left | Key::Up) { -1.0 } else { 1.0 };
                let score = |m: &NodeId| {
                    let b = self.bounds(*m);
                    let (dx, dy) = (b.x + b.w / 2.0 - r.x - r.w / 2.0, b.y + b.h / 2.0 - r.y - r.h / 2.0);
                    // Sideways stays in the row; up and down take the nearest row first.
                    let (along, across, same) = if side { (dx * sign, dy.abs(), dy.abs() < r.h / 2.0) } else { (dy * sign, dx.abs(), dy.abs() >= r.h / 2.0) };
                    (along > 0.5 && same).then_some(along * if side { 1.0 } else { 4.0 } + across)
                };
                Some(all.iter().filter_map(|m| Some((score(m)?, *m))).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(all[at], |m| m.1))
            }
            Key::Right if sideways => step(1),
            Key::Down if upright => step(1),
            Key::Left if sideways => step(n - 1),
            Key::Up if upright => step(n - 1),
            Key::Char(c) if upright => {
                let hit = |i: &usize| self.spoken(all[(at + i) % n]).to_lowercase().starts_with(c);
                (1..=n).find(hit).map(|i| all[(at + i) % n])
            }
            _ => None,
        }
    }

    /// Keys in a virtual list, where most rows do not exist yet.
    fn move_in_list(&mut self, group: NodeId, now: NodeId, key: Key) -> Option<(bool, Calls, Option<Rc<dyn Fn()>>)> {
        let row = self.row_around(now)?;
        let (at, count) = self.row_of(row)?;
        let (at, count) = (at as usize - 1, count as usize);
        // The group may also be something inside of a row.
        self.row_node(group, at).filter(|r| *r == row)?;
        let page = ((self.n(group).rect.h - self.n(group).st.pad[1] - self.n(group).st.pad[3]) / self.n(row).rect.h.max(1.0)).max(1.0) as usize;
        let to = match key {
            Key::Up => at.saturating_sub(1),
            Key::Down => at + 1,
            Key::PageUp => at.saturating_sub(page),
            Key::PageDown => at + page,
            Key::Home => 0,
            Key::End => count,
            _ => return None,
        }.min(count - 1);
        self.want_row = Some((group, to));
        self.show_row(group, to);
        Some((true, self.focus_wanted_row(), None))
    }
    /// Focuses the row asked for as soon as it has been built.
    fn focus_wanted_row(&mut self) -> Calls {
        let Some((list, i)) = self.want_row else { return vec![] };
        let Some(row) = self.row_node(list, i) else { return vec![] };
        self.want_row = None;
        let Some(win) = self.window_of(list).map(|w| w.id) else { return vec![] };
        let to = if self.takes_focus(row) { Some(row) } else { self.stops(row, NONE).first().map(|s| s.0) };
        to.map_or(vec![], |to| self.focus(win, to))
    }

    pub fn focus(&mut self, win: WindowId, id: NodeId) -> Calls {
        let Some(w) = self.win(win) else { return vec![] };
        w.ring = w.by_key;
        w.lost = None;
        let (by_key, active) = (w.by_key, w.focused);
        let old = std::mem::replace(&mut w.focus, id);
        if id != NONE && by_key {
            self.reveal(id);
        }
        if old == id {
            return vec![];
        }
        let mut p = id;
        while p != NONE {
            if self.arrows(p).is_some() && p != id {
                self.nodes[p as usize].ext().keys.last = Some(id);
            }
            p = self.n(p).parent;
        }
        let mut calls = self.focus_calls(old, false);
        calls.extend(self.focus_calls(id, true));
        let inside = |of: NodeId| {
            let up = std::iter::successors(Some(of).filter(|i| *i != NONE), |i| Some(self.n(*i).parent).filter(|p| *p != NONE));
            up.filter_map(|i| Some((i, self.n(i).ext.as_ref()?.key_inside?))).collect::<Vec<_>>()
        };
        let (left, now) = (inside(old), inside(id));
        let left = left.into_iter().filter(|l| now.iter().all(|n| n.0 != l.0)).map(|l| (l.1, false));
        for (s, on) in left.chain(now.iter().map(|n| (n.1, by_key))) {
            calls.push((Rc::new(move |on| s.set(on)), on));
        }
        // A window that is not in use tells nobody until it is.
        if !active {
            calls.clear();
        }
        calls
    }

    /// Scrolls so that `id` can be seen. The padding of a scrolling element stays free: that is where bars lie on top.
    pub fn reveal(&mut self, id: NodeId) {
        let r = self.n(id).rect;
        self.reveal_part(id, Rect { x: 0.0, y: 0.0, ..r });
    }
    /// The same for a part of it.
    pub fn reveal_part(&mut self, id: NodeId, part: Rect) {
        let (x, y) = self.shift(id);
        let (mut x, mut y, w, h) = (x + part.x, y + part.y, part.w, part.h);
        let mut p = self.n(id).parent;
        while p != NONE {
            let n = self.n(p);
            let (sx, sy) = self.shift(p);
            if let Some(e) = n.ext.as_ref().filter(|e| e.scrolls != [false; 2]) {
                let now = e.keys.goal.filter(|g| clock::now() - g.1 < Duration::from_millis(350)).map_or(e.scroll_at, |g| g.0);
                let pad = n.st.pad;
                let fit = |at: f32, from: f32, len: f32, view: f32, before: f32, after: f32, all: f32| {
                    let to = if from < at + before || len > view - before - after { from - before }
                        else if from + len > at + view - after { from + len + after - view }
                        else { at };
                    to.clamp(0.0, (all - view).max(0.0))
                };
                let size = self.list_size(p).unwrap_or(e.scroll_size);
                let to = [
                    if e.scrolls[0] { fit(now[0], x, w, n.rect.w, pad[0], pad[2], size.0) } else { now[0] },
                    if e.scrolls[1] { fit(now[1], y, h, n.rect.h, pad[1], pad[3], size.1) } else { now[1] },
                ];
                if to != now {
                    self.scroll_to.push((p, [e.scrolls[0].then_some(to[0] as f64), e.scrolls[1].then_some(to[1] as f64)], Some(ScrollAim::Position)));
                    self.nodes[p as usize].ext().keys.goal = Some((to, clock::now()));
                }
                (x, y) = (x - to[0], y - to[1]);
            }
            (x, y) = (x + sx, y + sy);
            p = self.n(p).parent;
        }
    }

    // ---- Keeping up with the tree ----

    /// Called before a branch is taken out.
    pub fn losing(&mut self, id: NodeId) {
        let parent = self.n(id).parent;
        for i in 0..self.windows.len() {
            let (focus, lost) = (self.windows[i].focus, self.windows[i].lost);
            if focus != NONE && self.inside(focus, id) {
                self.windows[i].lost = Some(Lost { near: parent, rect: self.bounds(focus) });
            } else if let Some(l) = lost.filter(|l| l.near != NONE && self.inside(l.near, id)) {
                self.windows[i].lost = Some(Lost { near: parent, ..l });
            }
        }
    }
    /// Called once a branch was taken out.
    pub fn forget_focus(&mut self) {
        let nodes = &self.nodes;
        for s in &mut self.scopes {
            if let Some(o) = s.open.as_mut().filter(|o| nodes.is_gone(o.1)) {
                o.1 = NONE;
            }
            if nodes.is_gone(s.node) {
                s.node = NONE;
            }
        }
        self.autofocus.retain(|a| !nodes.is_gone(*a));
        self.want_row = self.want_row.filter(|w| !nodes.is_gone(w.0));
    }

    /// The one asked for last has it in the end.
    pub(super) fn focus_later(&mut self, id: NodeId) {
        self.autofocus.retain(|a| *a != id);
        self.autofocus.push(id);
    }

    fn focus_is_settled(&self) -> bool {
        self.scopes.is_empty() && self.autofocus.is_empty() && self.want_row.is_none()
            && self.windows.iter().all(|w| w.lost.is_none() && (w.focus == NONE || self.usable(w.focus, w.root)))
    }

    fn settle_focus(&mut self) -> Calls {
        let mut calls = vec![];
        // Scopes that closed give focus back, the last one first.
        for i in (0..self.scopes.len()).rev() {
            let Scope { node, open, .. } = self.scopes[i];
            let Some((win, back)) = open else { continue };
            let Some((root, focus, lost)) = self.win(win).map(|w| (w.root, w.focus, w.lost)) else {
                self.scopes[i].open = None;
                continue;
            };
            if node != NONE && self.usable(node, root) {
                continue;
            }
            self.scopes[i].open = None;
            // Unless focus has already gone somewhere else.
            if lost.is_some() || focus != NONE && !self.usable(focus, root) {
                if back == NONE || self.usable(back, root) {
                    calls.extend(self.focus(win, back));
                }
            }
        }
        self.scopes.retain(|s| s.node != NONE);
        // Scopes that opened take it.
        for i in 0..self.scopes.len() {
            let Scope { node, open, .. } = self.scopes[i];
            let Some((win, root, focus)) = self.window_of(node).map(|w| (w.id, w.root, w.focus)) else { continue };
            if open.is_some() || !self.usable(node, root) {
                continue;
            }
            self.scopes[i].open = Some((win, focus));
            if self.kept_from(win, node) {
                continue;
            }
            if focus == NONE || !self.inside(focus, node) {
                let first = self.stops(node, NONE).iter().find(|s| s.1).map_or(node, |s| s.0);
                calls.extend(self.focus(win, first));
                // What a dialog asks for can be typed over, as after Tab.
                calls.push((Rc::new(move |_| if let Some(f) = edit::Field::of(El(first)) { f.ready_to_replace() }), true));
            }
        }
        for id in std::mem::take(&mut self.autofocus) {
            match self.window_of(id).map(|w| (w.id, w.root)) {
                Some((win, root)) if self.usable(id, root) => {
                    if !self.kept_from(win, id) {
                        calls.extend(self.focus(win, id));
                    }
                }
                _ => self.autofocus.push(id),
            }
        }
        calls.extend(self.focus_wanted_row());
        for i in 0..self.windows.len() {
            let Win { id, root, focus, mut lost, .. } = self.windows[i];
            if focus != NONE && !self.usable(focus, root) {
                lost = Some(Lost { near: self.n(focus).parent, rect: self.bounds(focus) });
            }
            let Some(l) = lost else { continue };
            self.windows[i].lost = None;
            // The nearest thing in the same place takes over, so a rebuilt list keeps its place.
            let top = self.scope(id).unwrap_or(root);
            let far = |m: &NodeId| {
                let b = self.bounds(*m);
                (b.x + b.w / 2.0 - l.rect.x - l.rect.w / 2.0).hypot(b.y + b.h / 2.0 - l.rect.y - l.rect.h / 2.0)
            };
            let mut near = if l.near != NONE && self.usable(l.near, root) && self.inside(l.near, top) { l.near } else { top };
            let next = loop {
                let found = self.under(near).into_iter().filter(|m| self.takes_focus(*m) && *m != focus).min_by(|a, b| far(a).total_cmp(&far(b)));
                if found.is_some() || near == top {
                    break found;
                }
                near = self.n(near).parent;
            };
            let next = next.unwrap_or(if top == root { NONE } else { top });
            // Not a move the user made: nothing scrolls because of it.
            let by_key = std::mem::take(&mut self.windows[i].by_key);
            calls.extend(self.focus(id, next));
            let w = &mut self.windows[i];
            (w.by_key, w.ring) = (by_key, by_key);
        }
        calls
    }

    // ---- The ring ----

    /// Finds out what gets a ring and marks the layers that gain or lose it. Runs before painting.
    pub fn place_ring(&mut self) {
        let node = self.windows.iter().find(|w| w.focused && w.ring && w.focus != NONE).map(|w| w.focus).filter(|f| {
            self.n(*f).ext.as_ref().is_some_and(|e| !e.keys.no_ring && (e.takes_focus() || e.scrolls != [false; 2]))
        });
        let host = node.map(|n| {
            // On the element's own layer it follows every movement, unless that layer cuts it off.
            let free = self.n(n).layer.as_ref().is_some_and(|l| !l.1.clip && !l.1.needs_group());
            self.layer_node(if free || self.n(n).parent == NONE { n } else { self.n(n).parent })
        }).filter(|h| *h != NONE);
        if host != self.ring.host {
            for h in [self.ring.host, host].into_iter().flatten().filter(|h| self.nodes[*h as usize].layer.is_some()) {
                self.dirty_content.insert(h);
            }
            self.ring.host = host;
        }
        if host.is_none() {
            self.ring.drawn = None;
        }
    }

    pub fn ring_layer(&mut self) -> LayerId {
        if self.ring.layer.is_none() {
            self.ring.layer = Some(LayerId(self.next_layer));
            self.next_layer += 1;
        }
        self.ring.layer.unwrap()
    }

    pub fn paint_ring(&mut self, commit: &mut Commit) {
        let Some(host) = self.ring.host else { return };
        let Some((window, scale, id)) = self.window_of(host).map(|w| (w.id, w.scale, w.focus)) else { return };
        if id == NONE {
            return;
        }
        let (n, style) = (self.n(id), self.ring.style);
        let (mut x, mut y, mut p) = (0.0, 0.0, id);
        while p != host && p != NONE {
            (x, y) = (x + self.n(p).rect.x, y + self.n(p).rect.y);
            p = self.n(p).parent;
        }
        let px = |v: f32| (v * scale).round();
        let (width, gap) = (px(style.width).max(1.0), px(style.gap));
        let out = width + gap;
        let mut r = [px(x) - out, px(y) - out, px(x + n.rect.w) + out, px(y + n.rect.h) + out];
        // Inside of what would cut it off.
        let h = self.n(host);
        if host != id && (h.parent == NONE || h.layer.as_ref().is_some_and(|l| l.1.clip)) {
            let scrolls = self.scrolls(host);
            for (i, max) in [px(h.rect.w), px(h.rect.h)].into_iter().enumerate().filter(|(i, _)| !scrolls[*i]) {
                r[i] = r[i].max(0.0);
                r[i + 2] = r[i + 2].min(max);
            }
        }
        let rect = Rect { x: r[0], y: r[1], w: r[2] - r[0], h: r[3] - r[1] };
        let radii = n.radii().map(|v| ((v * scale).max(3.0 * scale) + out).min(rect.w.min(rect.h) / 2.0));
        let now = (id, rect, radii, n.curve(), style);
        if self.ring.drawn == Some(now) {
            return;
        }
        self.ring.drawn = Some(now);
        let mut c = Content::default();
        c.shape(Shape {
            rect: [0.0, 0.0, rect.w, rect.h], radii, smoothing: now.3, border: [style.color.0; 2], border_width: width,
            shadow_color: style.color.a(0.45).0, shadow: [0.0, 0.0, 7.0 * scale, 0.0], ..Default::default()
        });
        let l = self.ring_layer();
        commit.ops.push(Op::Content(l, c));
        commit.ops.push(Op::Props(l, Box::new(Props { window, x: rect.x, y: rect.y, w: rect.w, h: rect.h, ..Default::default() })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestApp;

    #[test]
    fn next_stop_matches_stops_for_every_node() {
        let ids: Rc<RefCell<Vec<NodeId>>> = Rc::default();
        let out = ids.clone();
        let app = TestApp::new(400.0, 400.0, move || {
            let keep = |e: El| {
                out.borrow_mut().push(e.0);
                e
            };
            let b1 = keep(col().size(20.0, 20.0).on_click(|| {}));
            let b2 = keep(col().size(20.0, 20.0).on_click(|| {}).skip_tab());
            let b3 = keep(col().size(20.0, 20.0).on_click(|| {}).disabled(true));
            let b4 = keep(col().size(20.0, 20.0).on_click(|| {}).visible(false));
            let g1a = keep(col().size(20.0, 20.0).on_click(|| {}));
            let g1b = keep(col().size(20.0, 20.0).on_click(|| {}).checked(true));
            let g1 = keep(row().role(Role::RadioGroup).children([g1a, g1b]));
            let g2a = keep(col().size(20.0, 20.0).on_click(|| {}));
            let g2 = keep(row().focusable().arrow_keys(Arrows::Row).child(g2a));
            let sc = keep(col().size(40.0, 40.0).scroll().child(col().size(40.0, 200.0)));
            let b5 = keep(col().size(20.0, 20.0).on_click(|| {}));
            let root = keep(col().children([b1, b2, b3, b4, g1, g2, sc, b5]));
            root
        });
        let _ = &app;
        ui(|u| {
            let root = u.windows[0].root;
            let mut all = ids.borrow().clone();
            all.push(NONE);
            all.push(root);
            for now in all {
                for back in [false, true] {
                    let order = u.stops(root, now);
                    let n = order.len();
                    let at = order.iter().position(|s| s.0 == now).unwrap_or(if back { 0 } else { n.max(1) - 1 });
                    let expected = (1..=n).map(|i| order[(at + if back { n - i } else { i }) % n]).find(|s| s.1).map(|s| s.0);
                    let got = u.next_stop(root, now, back);
                    assert_eq!(got, expected, "now={now} back={back} order={order:?}");
                }
            }
        });
    }
}
