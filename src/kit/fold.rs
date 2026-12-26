//! What opens and closes in place: disclosures, accordions, trees.

use super::*;
use crate::{input::*, reactive::{Scope, scope}, scene::Cursor, task::after};
use std::{cell::RefCell, collections::{HashMap, HashSet}, hash::Hash, time::Duration};

/// What lies below `el`, and what it is in, glides to its new place for a moment instead of jumping there.
fn smooth(el: El) {
    let spring = theme().moves.slide.calm();
    let ids = ui(|u| {
        let (mut out, mut id) = (vec![], el.0);
        while id != NONE && u.scrolls(id) == [false; 2] {
            let p = u.n(id).parent;
            if p == NONE {
                break;
            }
            let kids = &u.n(p).children;
            let at = kids.iter().position(|k| *k == id).unwrap_or(0);
            out.extend(kids[at..].iter().copied().filter(|k| u.n(*k).st.in_flow()));
            id = p;
        }
        out.retain(|i| u.n(*i).layer.as_ref().is_none_or(|l| l.1.glide.is_none()));
        for i in &out {
            u.ensure_layer(*i);
            u.nodes[*i as usize].layer.as_mut().unwrap().1.glide = Some(spring);
            u.dirty_props.insert(*i);
        }
        out
    });
    after(Duration::from_secs_f32(spring.seconds()), move || ui(|u| for i in ids {
        if u.n(i).live {
            if let Some(l) = &mut u.nodes[i as usize].layer {
                l.1.glide = l.1.glide.filter(|g| *g != spring);
                u.dirty_props.insert(i);
            }
        }
    }));
}

/// Shows `inside` while `open` is true. It opens downwards, and what is below moves along.
pub(super) fn body(open: Signal<bool>, inside: El) -> El {
    let el = col().clip();
    let mut first = true;
    effect(move || {
        let on = open.get();
        if !std::mem::take(&mut first) {
            smooth(el);
        }
        el.h(if on { Len::Auto } else { Len::Px(0.0) });
        // What cannot be seen cannot be reached with the keyboard either.
        inside.opacity(if on { 1.0 } else { 0.0 }).spring(theme().moves.slide.calm()).semantics(|s| s.hidden = !on);
    });
    el.child(inside)
}
fn turning(open: impl Fn() -> bool + 'static) -> El {
    let i = glyph(icons::RIGHT, |t| t.dim).spring(theme().moves.slide.calm());
    // Points to where the text starts while closed.
    i.rotate(move || if open() { 90.0 } else if theme().rtl { 180.0 } else { 0.0 })
}
/// The name of a group that can be closed.
pub(super) fn head(name: &str, open: Signal<bool>) -> El {
    let el = row().align(Align::Center).cursor(Cursor::Arrow).role(Role::Button);
    let now = control(el, |t, _| t.dim);
    fit(el, |t| Room { h: t.size.control[0].into(), pad: [10.0, 0.0, 6.0, 0.0], gap: 4.0, ..Default::default() });
    wear(el, |t| Face { radius: t.radius.small, ..Face::NONE });
    el.expanded(open).on_click(move || open.update(|o| *o = !*o)).children([
        nav::caption(name), turning(move || open.get()).size(13.0, 13.0).opacity(move || if now.get().state.hover || !open.get() { 1.0 } else { 0.0 }), col().grow(),
    ])
}

/// A line that shows more when it is clicked: `disclosure("Advanced", open, col().children([..]))`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn disclosure(name: impl Into<String>, open: Signal<bool>, inside: El) -> El {
    let el = row().align(Align::Center).cursor(Cursor::Arrow).role(Role::Button);
    let now = control(el, |t, _| t.ink);
    fit(el, |t| Room { h: (t.size.control[1] + 4.0).into(), pad: [6.0, 0.0, 8.0, 0.0], gap: 6.0, ..Default::default() });
    wear(el, move |t| Face { radius: t.radius.control.min(8.0), scale: 1.0, ..t.face(Part::Button(Kind::Quiet), now.get().state) });
    el.expanded(open).on_click(move || open.update(|o| *o = !*o)).children([turning(move || open.get()), inked(typed(text(name.into()), |t| t.text.label), |t| t.ink).grow()]);
    let inside = fit(col(), |_| Room { pad: [28.0, 4.0, 8.0, 12.0], ..Default::default() }).child(inside);
    col().children([el, body(open, inside)])
}

/// Several of them in one card, of which at most one is open: `accordion(open, [("Shipping", words), ("Returns", words)])`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn accordion<S: Into<String>>(open: Signal<Option<usize>>, parts: impl IntoIterator<Item = (S, El)>) -> El {
    let el = wear(col().clip(), |t| t.face(Part::Card, State::default()));
    el.children(parts.into_iter().enumerate().flat_map(|(i, (name, inside))| {
        let own = signal(open.peek() == Some(i));
        effect(move || own.set(open.get() == Some(i)));
        effect(move || {
            let on = own.get();
            untrack(|| if on { open.set(Some(i)) } else if open.get() == Some(i) { open.set(None) });
        });
        let part = col().pad(8.0, 5.0).child(disclosure(name, own, inside));
        (i > 0).then(divider).into_iter().chain([part])
    }))
}

// ---- Trees ----

/// One line of a tree. Made with [`leaf`] or [`branch`].
#[derive(Clone, PartialEq)]
pub struct Leaf<K> {
    key: K,
    name: String,
    icon: Option<&'static str>,
    note: String,
    opens: bool,
}
/// A line with nothing in it. `key` tells it from all others in the tree.
pub fn leaf<K>(key: K, name: impl Into<String>) -> Leaf<K> {
    Leaf { key, name: name.into(), icon: None, note: String::new(), opens: false }
}
/// A line that can be opened. What is in it is asked for when that happens.
pub fn branch<K>(key: K, name: impl Into<String>) -> Leaf<K> {
    Leaf { opens: true, ..leaf(key, name) }
}
impl<K> Leaf<K> {
    /// An icon in front of the name.
    pub fn icon(self, svg: &'static str) -> Leaf<K> {
        Leaf { icon: Some(svg), ..self }
    }
    /// Something short at the end of the line.
    pub fn note(self, words: impl Into<String>) -> Leaf<K> {
        Leaf { note: words.into(), ..self }
    }
}

/// Which lines of a tree are open and which one is chosen. Keep it to open lines from code.
pub struct Tree<K: 'static> {
    /// The chosen line.
    pub chosen: Signal<Option<K>>,
    /// The open ones.
    pub open: Signal<HashSet<K>>,
}
impl<K> Clone for Tree<K> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<K> Copy for Tree<K> {}
impl<K: Hash + Eq + Clone + 'static> Tree<K> {
    /// All lines closed, nothing chosen.
    pub fn new() -> Tree<K> {
        Tree { chosen: signal(None), open: signal(HashSet::new()) }
    }
    fn turn(self, k: &K, on: bool) {
        self.open.update(|o| _ = if on { o.insert(k.clone()) } else { o.remove(k) });
    }
}
impl<K: Hash + Eq + Clone + 'static> Default for Tree<K> {
    fn default() -> Self {
        Tree::new()
    }
}

/// A line on screen: where it stands among those next to it, and how deep it is in.
struct Line<K> {
    all: Rc<Vec<Leaf<K>>>,
    at: usize,
    depth: usize,
}
impl<K> Line<K> {
    fn leaf(&self) -> &Leaf<K> {
        &self.all[self.at]
    }
}
type Lines<K> = Signal<Rc<Vec<Line<K>>>>;
type Children<K> = Signal<Rc<Vec<Leaf<K>>>>;

/// Folders in folders, of any size: only the lines in view exist. `inside` gives what is in a line, and with `None` what is
/// at the top; it is asked when a line is opened, and again when a signal it reads changes.
///
/// ```no_run
/// # use hayai::{*, kit::*};
/// let tree = Tree::new();
/// tree_view(tree, |folder: Option<&String>| match folder {
///     None => vec![branch("src".to_string(), "src"), leaf("readme".into(), "README.md")],
///     Some(f) => (0..1000).map(|i| leaf(format!("{f}/{i}"), format!("{i}.rs"))).collect(),
/// });
/// ```
#[cfg_attr(feature = "dev", track_caller)]
pub fn tree_view<K: Hash + Eq + Clone + 'static>(tree: Tree<K>, inside: impl Fn(Option<&K>) -> Vec<Leaf<K>> + 'static) -> El {
    let lines: Lines<K> = signal(Rc::new(vec![]));
    // What is in the open lines is kept, so opening one asks only for what is new.
    let (known, inside) = (RefCell::new(HashMap::<Option<K>, (Children<K>, Scope)>::new()), Rc::new(inside));
    effect(move || {
        let mut known = known.borrow_mut();
        let mut get = |k: Option<&K>| known.entry(k.cloned()).or_insert_with(|| {
            let (k, f) = (k.cloned(), inside.clone());
            untrack(|| scope(|| {
                let s = signal(Rc::new(vec![]));
                effect(move || {
                    let new = f(k.as_ref());
                    s.update(|v| *v = Rc::new(new));
                });
                s
            }))
        }).0.get();
        fn add<K: Hash + Eq + Clone>(out: &mut Vec<Line<K>>, of: Option<&K>, depth: usize, open: &HashSet<K>, get: &mut dyn FnMut(Option<&K>) -> Rc<Vec<Leaf<K>>>) {
            let all = get(of);
            for at in 0..all.len() {
                out.push(Line { all: all.clone(), at, depth });
                if all[at].opens && open.contains(&all[at].key) {
                    add(out, Some(&all[at].key), depth + 1, open, get);
                }
            }
        }
        let mut out = vec![];
        tree.open.with(|o| add(&mut out, None, 0, o, &mut get));
        tree.open.with(|o| known.retain(|k, _| k.as_ref().is_none_or(|k| o.contains(k))));
        lines.update(|l| *l = Rc::new(out));
    });
    let el = list(move || lines.with(|l| l.len()), theme().size.row.max(26.0), move |i| {
        let el = row().align(Align::Center).role(Role::TreeItem).cursor(Cursor::Arrow);
        let now = control(el, |t, _| t.ink);
        let get = move |f: fn(&Leaf<K>) -> String| lines.with(|l| l.get(i).map_or(String::new(), |l| f(l.leaf())));
        let on = memo(move || lines.with(|l| l.get(i).is_some_and(|l| tree.chosen.with(|c| c.as_ref() == Some(&l.leaf().key)))));
        let opens = memo(move || lines.with(|l| l.get(i).filter(|l| l.leaf().opens).map(|l| tree.open.with(|o| o.contains(&l.leaf().key)))));
        let depth = memo(move || lines.with(|l| l.get(i).map_or(0, |l| l.depth)));
        let face = move |t: &Tokens| t.face(Part::Item, State { on: on.get(), ..now.get().state });
        fit(el, move |_| Room { pad: [6.0 + depth.get() as f32 * 16.0, 0.0, 10.0, 0.0], gap: 6.0, ..Default::default() });
        wear(el, move |t| Face { scale: 1.0, ..face(t) });
        nav::mark(el, on);
        effect(move || {
            let (open, d) = (opens.get(), depth.get());
            el.semantics(|s| (s.expanded, s.level) = (open, d as u8 + 1));
        });
        let flip = move || lines.with(|l| if let Some(l) = l.get(i).filter(|l| l.leaf().opens) { tree.turn(&l.leaf().key, opens.peek() == Some(false)) });
        let choose = move || if let Some(k) = lines.peek().get(i).map(|l| l.leaf().key.clone()) { tree.chosen.set(Some(k)) };
        let turn = row().center().size(16.0, 16.0).shrink(0.0).semantics(|s| s.hidden = true).child(turning(move || opens.get() == Some(true)).size(14.0, 14.0));
        turn.opacity(move || if opens.get().is_some() { 1.0 } else { 0.0 }).on_click(flip);
        let icon_of = memo(move || lines.with(|l| l.get(i).and_then(|l| l.leaf().icon)));
        el.child(turn).child(row().shrink(0.0).swap(icon_of, move |svg| match svg {
            Some(s) => glyph(s, move |t| if on.get() { face(t).ink } else { t.dim }),
            None => col(),
        }));
        el.child(inked(typed(text(move || get(|l| l.name.clone())).one_line(), |t| Words { weight: t.text.body.weight, ..t.text.control }), move |t| face(t).ink).grow());
        el.child(inked(typed(text(move || get(|l| l.note.clone())).one_line().tabular(), |t| t.text.note), move |t| if on.get() { face(t).ink.a(0.7) } else { t.dim }));
        let go = move |to: usize| {
            choose_at(lines, tree, to);
            lists::list_of(el).focus_row(to);
        };
        el.selected(on).on_click(choose).on_double_click(move |p| {
            // The arrow has turned with each of the clicks.
            let b = turn.bounds();
            if p.wx < b.x || p.wx > b.x + b.w {
                flip();
            }
        }).on_event(move |e| match e {
            Event::Assist(a @ (Assist::Expand | Assist::Collapse)) => {
                if opens.peek() == Some(*a == Assist::Collapse) {
                    flip();
                }
                true
            }
            Event::Key(k) if k.down && k.mods == Mods::default() => {
                let n = lines.with(|l| l.len());
                let (fwd, back) = if theme().rtl { (Key::Left, Key::Right) } else { (Key::Right, Key::Left) };
                match k.key {
                    Key::Up => go(i.saturating_sub(1)),
                    Key::Down => go((i + 1).min(n - 1)),
                    Key::Home => go(0),
                    Key::End => go(n - 1),
                    Key::Enter | Key::Space => {
                        choose();
                        flip();
                    }
                    k if k == fwd => match opens.peek() {
                        Some(false) => flip(),
                        Some(true) => go((i + 1).min(n - 1)),
                        None => {}
                    },
                    k if k == back => if opens.peek() == Some(true) { flip() } else {
                        // To the line this one is in.
                        let up = lines.with(|l| (0..i).rev().find(|j| l[*j].depth < l[i].depth));
                        if let Some(up) = up {
                            go(up);
                        }
                    },
                    _ => return false,
                }
                true
            }
            _ => false,
        })
    });
    lists::follow_rows(el, |t| t.size.row.max(26.0));
    el.role(Role::Tree).pad(6.0, 6.0)
}
fn choose_at<K: Clone + 'static>(lines: Lines<K>, tree: Tree<K>, i: usize) {
    if let Some(k) = lines.peek().get(i).map(|l| l.leaf().key.clone()) {
        tree.chosen.update(|c| *c = Some(k));
    }
}
