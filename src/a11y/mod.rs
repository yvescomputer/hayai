//! The tree assistive technology sees, kept next to the element tree while something wants it.
//!
//! Nobody listening means `Ui::a11y` is None: no work, no memory, one branch per change. Once somebody
//! listens, changes mark elements (`mark_meaning`), and `sync` works out again only what they touch.
//! The result is a stream of `Update`s in a form every platform can use.

#[cfg(all(feature = "a11y", any(target_os = "macos", target_os = "windows", test)))]
mod adapters;
#[cfg(all(feature = "a11y", target_os = "linux"))]
mod atspi;

#[cfg(all(feature = "a11y", any(target_os = "macos", target_os = "windows")))]
pub(crate) use adapters::Adapter;

use crate::{app::Wake, scene::WindowId, ui::*};
use rustc_hash::{FxHashMap, FxHashSet};

/// Starts listening for assistive technology, once the first picture is out.
pub(crate) fn start(wake: &Wake) {
    #[cfg(all(feature = "a11y", target_os = "linux"))]
    atspi::start();
    #[cfg(all(feature = "a11y", any(target_os = "macos", target_os = "windows")))]
    adapters::start(wake.clone());
    _ = wake;
}

/// The zoom of the app: items count in its pixels, the desktop in its own.
static ZOOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);
pub(crate) fn set_zoomed(z: f32) {
    ZOOM.store(z.to_bits(), std::sync::atomic::Ordering::Relaxed);
}
#[allow(dead_code)]
fn zoomed() -> f32 {
    f32::from_bits(ZOOM.load(std::sync::atomic::Ordering::Relaxed))
}

/// One element as assistive technology sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    /// Stays the same as long as the element exists and is never used again.
    pub id: u32,
    /// The element.
    pub el: El,
    /// The window it is in.
    pub window: WindowId,
    /// None: it is a window.
    pub parent: Option<u32>,
    /// In the order they are read.
    pub children: Vec<u32>,
    /// What it is called.
    pub name: String,
    /// Role, states and values. The name is in `name`, not in `label`.
    pub is: Semantics,
    /// Relative to the parent's content, in logical pixels. `Items::place` adds everything up.
    pub rect: Rect,
    /// How far the content is scrolled.
    pub scroll: [f32; 2],
    /// Nothing inside shows outside of it.
    pub clips: bool,
    /// What can be done with it.
    pub can: Can,
    /// Keyboard shortcut, as shown to people.
    pub keys: String,
}

/// What can be done with an item.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Can {
    /// It can be pressed.
    pub click: bool,
    /// It can take the keyboard.
    pub focus: bool,
    /// Increment, decrement and setting a number.
    pub step: bool,
    /// Its text can be changed.
    pub edit: bool,
    /// It opens and closes.
    pub expand: bool,
}

/// What changed since the last time.
#[derive(Default, Debug)]
pub struct Update {
    /// New and changed items, parents before their new children.
    pub items: Vec<Item>,
    pub gone: Vec<u32>,
    /// The window in use and the item in it that has focus.
    pub active: Option<(u32, u32)>,
    /// The item the arrow keys are at, when the one with focus says so.
    pub lit: Option<u32>,
    /// Messages to read out.
    pub say: Vec<(String, Say)>,
}

/// Items by number, as adapters keep them.
#[derive(Default)]
pub struct Items(pub FxHashMap<u32, Item>);

impl Items {
    /// One of them.
    pub fn get(&self, id: u32) -> Option<&Item> {
        self.0.get(&id)
    }
    /// Where an item is in its window, and the part of that which is not scrolled or cut away.
    pub fn place(&self, id: u32) -> (Rect, Rect) {
        let Some(i) = self.get(id) else { return Default::default() };
        let (mut r, mut seen) = (i.rect, i.rect);
        let mut p = i.parent;
        while let Some(i) = p.and_then(|p| self.get(p)) {
            for r in [&mut r, &mut seen] {
                (r.x, r.y) = (r.x - i.scroll[0], r.y - i.scroll[1]);
            }
            if i.clips {
                let (x0, y0) = (seen.x.max(0.0), seen.y.max(0.0));
                let (x1, y1) = ((seen.x + seen.w).min(i.rect.w), (seen.y + seen.h).min(i.rect.h));
                seen = Rect { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0) };
            }
            for r in [&mut r, &mut seen] {
                (r.x, r.y) = (r.x + i.rect.x, r.y + i.rect.y);
            }
            p = i.parent;
        }
        (r, seen)
    }
    /// The innermost item at a point of a window.
    pub fn at(&self, window: u32, x: f32, y: f32) -> Option<u32> {
        let i = self.get(window)?;
        let inside = |r: Rect| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;
        i.children.iter().rev().find_map(|&c| self.at(c, x, y)).or_else(|| inside(self.place(window).1).then_some(window))
    }
    /// Takes in what changed.
    #[allow(dead_code)]
    pub fn apply(&mut self, u: &Update) {
        for g in &u.gone {
            self.0.remove(g);
        }
        for i in &u.items {
            self.0.insert(i.id, i.clone());
        }
    }
}

/// The app thread's side.
#[derive(Default)]
pub(crate) struct Tree {
    next: u32,
    known: FxHashMap<NodeId, Item>,
    nodes: FxHashMap<u32, NodeId>,
    dirty: FxHashSet<NodeId>,
    scrolled: Vec<NodeId>,
    /// Worked out in this round, and which of them are new.
    round: FxHashSet<NodeId>,
    fresh: FxHashSet<NodeId>,
    active: Option<(u32, u32)>,
    lit: Option<u32>,
    changed: Vec<NodeId>,
    out: Update,
    /// The first update is about what is there already, not about news.
    started: bool,
    sink: Option<Box<dyn FnMut(Update)>>,
}

impl Tree {
    pub fn mark(&mut self, id: NodeId) {
        self.dirty.insert(id);
    }
    pub fn scrolled(&mut self, id: NodeId) {
        self.scrolled.push(id);
    }
    pub fn forget(&mut self, id: NodeId) {
        self.dirty.remove(&id);
        if let Some(i) = self.known.remove(&id) {
            self.nodes.remove(&i.id);
            self.out.gone.push(i.id);
        }
    }
    pub fn say(&mut self, text: String, how: Say) {
        self.out.say.push((text, how));
    }
}

/// The name comes from the text inside.
fn named_by_content(r: Role) -> bool {
    use Role::*;
    matches!(r, Label | Row | Paragraph | Heading | Button | Toggle | Link | Checkbox | Radio | Switch | ListItem | ListBoxOption | TreeItem | Tab | MenuItem
        | MenuItemCheckbox | MenuItemRadio | Tooltip | Cell | ColumnHeader | Alert | Status)
}
/// Text inside is only the name, not worth visiting by itself.
fn swallows_text(r: Role) -> bool {
    use Role::*;
    matches!(r, Button | Toggle | Link | Checkbox | Radio | Switch | ListBoxOption | Tab | MenuItem | MenuItemCheckbox | MenuItemRadio | Slider | SpinButton | Progress
        | Image | Heading | Paragraph | Label | Tooltip | Alert | Status | TextInput)
}

impl Ui {
    /// Starts keeping the tree. `sink` gets everything there is first and changes from then on.
    #[allow(dead_code)]
    pub fn start_a11y(&mut self, sink: impl FnMut(Update) + 'static) {
        let mut t = Tree { sink: Some(Box::new(sink)), next: self.a11y_next, ..Default::default() };
        t.dirty.extend(self.windows.iter().map(|w| w.root));
        self.a11y = Some(Box::new(t));
    }
    #[allow(dead_code)]
    pub fn stop_a11y(&mut self) {
        // Numbers go on where they stopped, so a late request never hits the wrong element.
        if let Some(t) = self.a11y.take() {
            self.a11y_next = t.next;
        }
    }

    /// Everything a window shows, worked out from scratch. The window itself comes first.
    pub fn items(&mut self, win: WindowId) -> Vec<Item> {
        let Some(root) = self.win(win).map(|w| w.root) else { return vec![] };
        let kept = self.a11y.replace(Box::default());
        self.mark_meaning(root);
        let u = self.sync_tree().unwrap_or_default();
        self.a11y = kept;
        u.items
    }

    #[allow(dead_code)]
    pub fn item_node(&self, item: u32) -> Option<NodeId> {
        self.a11y.as_ref()?.nodes.get(&item).copied()
    }

    /// Something about the meaning of an element changed: what it says, what it is, where it is.
    #[inline]
    pub fn mark_meaning(&mut self, id: NodeId) {
        if let Some(t) = &mut self.a11y {
            t.mark(id);
        }
    }

    /// Hands over what changed. Runs after layout.
    #[inline]
    pub fn sync_a11y(&mut self) {
        if self.a11y.is_none() {
            return;
        }
        self.sync_a11y_active();
    }

    #[cold]
    fn sync_a11y_active(&mut self) {
        if let Some(u) = self.sync_tree() {
            let t = self.a11y.as_mut().unwrap();
            if let Some(mut s) = t.sink.take() {
                s(u);
                t.sink = Some(s);
            }
        }
    }

    fn sync_tree(&mut self) -> Option<Update> {
        {
            let t = self.a11y.as_mut()?;
            if t.started && t.dirty.is_empty() && t.scrolled.is_empty() && t.out.gone.is_empty() && t.out.say.is_empty() {
                let (active, lit) = self.in_use(self.a11y.as_ref()?);
                let t = self.a11y.as_mut()?;
                if (active, lit) == (t.active, t.lit) {
                    return None;
                }
                (t.active, t.lit) = (active, lit);
                return Some(Update { active, lit, ..Default::default() });
            }
        }
        let mut t = self.a11y.take()?;
        let mut todo: Vec<(usize, NodeId, WindowId)> = vec![];
        let mut queued = FxHashSet::default();
        let mut chain: Vec<NodeId> = vec![];
        for d in std::mem::take(&mut t.dirty) {
            // The element itself, what lists it, and everything that takes its name from it.
            let (mut id, mut first) = (d, true);
            chain.clear();
            loop {
                let n = self.n(id);
                if let Some(i) = t.known.get(&id).filter(|_| n.live) {
                    if id == d || first || named_by_content(i.is.role) {
                        chain.push(id);
                        first &= id == d;
                    }
                }
                if n.parent == NONE || !n.live {
                    break;
                }
                id = n.parent;
            }
            let Some(window) = self.windows.iter().find(|w| w.root == id).map(|w| w.id) else {
                // Not in a window yet. Whoever adds it marks the place where it goes.
                continue;
            };
            if !t.known.contains_key(&id) {
                chain.push(id);
            }
            for &item_id in &chain {
                if queued.insert(item_id) {
                    todo.push((self.depth(item_id), item_id, window));
                }
            }
        }
        let started = std::mem::replace(&mut t.started, true);
        t.round.clear();
        t.fresh.clear();
        t.changed.clear();
        // Outer elements first: they find out what became part of them.
        todo.sort_unstable_by_key(|e| e.0);
        for (_, id, window) in todo {
            if !t.round.contains(&id) && (t.known.contains_key(&id) || self.n(id).parent == NONE) {
                self.work_out(&mut t, id, window);
            }
        }
        for id in std::mem::take(&mut t.scrolled) {
            let at = self.n(id).ext.as_ref().map_or([0.0; 2], |e| e.scroll_at);
            if let Some(i) = t.known.get_mut(&id).filter(|i| i.scroll != at) {
                i.scroll = at;
                t.changed.push(id);
            }
        }
        let mut u = std::mem::take(&mut t.out);
        let changed = std::mem::take(&mut t.changed);
        if !changed.is_empty() {
            let mut sent = FxHashSet::with_capacity_and_hasher(changed.len(), Default::default());
            for id in changed {
                if let Some(i) = t.known.get(&id).filter(|i| sent.insert(i.id)) {
                    u.items.push(i.clone());
                }
            }
        }
        (u.active, u.lit) = self.in_use(&t);
        if !started {
            u.say.clear();
        }
        let news = (u.active, u.lit) != (t.active, t.lit) || !u.items.is_empty() || !u.gone.is_empty() || !u.say.is_empty();
        (t.active, t.lit) = (u.active, u.lit);
        self.a11y = Some(t);
        news.then_some(u)
    }

    /// The window in use with its focused item, and the item that one says the arrow keys are at.
    fn in_use(&self, t: &Tree) -> (Option<(u32, u32)>, Option<u32>) {
        let Some((w, root)) = self.windows.iter().find(|w| w.focused).and_then(|w| Some((w, t.known.get(&w.root)?))) else { return (None, None) };
        let focus = t.known.get(&w.focus);
        let lit = focus.and_then(|i| i.is.active_item).and_then(|e| t.known.get(&e.0));
        (Some((root.id, focus.map_or(root.id, |i| i.id))), lit.map(|i| i.id))
    }

    fn depth(&self, mut id: NodeId) -> usize {
        let mut d = 0;
        while self.n(id).parent != NONE {
            id = self.n(id).parent;
            d += 1;
        }
        d
    }

    /// What an element is, with everything that follows from how it is built.
    pub fn meaning(&self, id: NodeId) -> Semantics {
        let n = self.n(id);
        let Some(e) = &n.ext else {
            let mut s = Semantics::default();
            let row = self.row_of(id);
            if row.is_some() {
                s.role = Role::ListItem;
            } else if self.nodes.text_of(n.text).is_some_and(|t| !t.0.trim().is_empty()) {
                s.role = Role::Label;
            }
            s.place = row;
            return s;
        };
        let mut s = e.semantics.clone();
        if let Some(w) = &e.widget {
            w.borrow_mut().semantics(&mut s);
        }
        if let Some(t) = e.tooltip.filter(|_| s.description.is_none()) {
            s.description = Some(t.peek()).filter(|t| !t.is_empty());
        }
        let row = self.row_of(id);
        s.place = s.place.or(row);
        if s.role == Role::None {
            s.role = if e.list.is_some() { Role::List }
                else if row.is_some() { Role::ListItem }
                else if s.text.is_some() { Role::TextInput }
                else if e.on_click.is_some() { Role::Button }
                else if e.scrolls != [false; 2] { Role::ScrollArea }
                else if self.nodes.text_of(n.text).is_some_and(|t| !t.0.trim().is_empty()) { Role::Label }
                else if n.parent == NONE { Role::Window }
                else if e.takes_focus() || s.label.is_some() || s.live != Say::Nothing { Role::Group }
                else { Role::None };
        }
        if s.live == Say::Nothing {
            s.live = match s.role {
                Role::Alert => Say::Now,
                Role::Status => Say::Polite,
                _ => Say::Nothing,
            };
        }
        s
    }

    /// The same as `meaning(id).role`, without cloning `Semantics`, peeking tooltips, or snapshotting editor text.
    fn role_of(&self, id: NodeId) -> Role {
        let n = self.n(id);
        let Some(e) = &n.ext else {
            return if self.row_of(id).is_some() {
                Role::ListItem
            } else if self.nodes.text_of(n.text).is_some_and(|t| !t.0.trim().is_empty()) {
                Role::Label
            } else {
                Role::None
            };
        };
        if e.semantics.role != Role::None {
            return e.semantics.role;
        }
        // Text fields and editors (`Outer` widget) always report Role::TextInput.
        if e.edit.is_some() && e.widget.is_some() {
            return Role::TextInput;
        }
        if e.widget.is_some() {
            return self.meaning(id).role;
        }
        if e.list.is_some() { Role::List }
        else if self.row_of(id).is_some() { Role::ListItem }
        else if e.semantics.text.is_some() { Role::TextInput }
        else if e.on_click.is_some() { Role::Button }
        else if e.scrolls != [false; 2] { Role::ScrollArea }
        else if self.nodes.text_of(n.text).is_some_and(|t| !t.0.trim().is_empty()) { Role::Label }
        else if n.parent == NONE { Role::Window }
        else if e.takes_focus() || e.semantics.label.is_some() || e.semantics.live != Say::Nothing { Role::Group }
        else { Role::None }
    }

    /// The same as `meaning(id).live`, without cloning `Semantics` or snapshotting editor text.
    fn live_of(&self, id: NodeId) -> Say {
        if let Some(e) = &self.n(id).ext {
            if e.semantics.live != Say::Nothing {
                return e.semantics.live;
            }
            if e.widget.is_some() && e.edit.is_none() {
                return self.meaning(id).live;
            }
        }
        match self.role_of(id) {
            Role::Alert => Say::Now,
            Role::Status => Say::Polite,
            _ => Say::Nothing,
        }
    }

    /// The role for tests to look for: plain text and boxes have none.
    pub fn shown_role(&self, id: NodeId) -> Role {
        let set = self.n(id).ext.as_ref().is_some_and(|e| e.semantics.role != Role::None);
        match self.role_of(id) {
            Role::Label | Role::Window | Role::Group if !set => Role::None,
            r => r,
        }
    }

    /// What a screen reader calls the element.
    pub fn spoken(&self, id: NodeId) -> String {
        self.name_of(id, &self.meaning(id))
    }

    fn name_of(&self, id: NodeId, s: &Semantics) -> String {
        if let Some(El(l)) = s.labelled_by {
            if self.nodes.get(l as usize).is_some_and(|n| n.live) {
                let mut out = String::new();
                self.words(l, &mut out);
                return out;
            }
        }
        if let Some(l) = &s.label {
            return l.clone();
        }
        let mut out = String::new();
        if named_by_content(s.role) {
            self.words(id, &mut out);
        } else if matches!(s.role, Role::Dialog | Role::AlertDialog) {
            if let Some(h) = self.first(id, Role::Heading) {
                self.words(h, &mut out);
            }
        } else if s.role == Role::Window {
            out = self.windows.iter().find(|w| w.root == id).map(|w| w.title.clone()).unwrap_or_default();
        }
        // A button with only a picture on it often has a tooltip that says what it does.
        if out.is_empty() && s.role != Role::None {
            out.extend(s.description.clone());
        }
        out
    }

    /// All text inside, in reading order.
    pub fn words(&self, id: NodeId, out: &mut String) {
        let n = self.n(id);
        let s = n.ext.as_ref().map(|e| &e.semantics);
        if n.st.away() || s.is_some_and(|s| s.hidden) {
            return;
        }
        let owned;
        let here = if let Some(l) = s.and_then(|s| s.label.as_deref()) {
            Some(l)
        } else if let Some(t) = self.nodes.text_of(n.text) {
            if t.3.is_some() {
                owned = self.words_in(id, 0..t.0.len());
                Some(owned.as_str())
            } else {
                Some(t.0.as_str())
            }
        } else {
            None
        };
        if let Some(t) = here.map(str::trim).filter(|t| !t.is_empty()) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(t);
        }
        if here.is_none() {
            n.children.iter().for_each(|c| self.words(*c, out));
        }
    }

    fn first(&self, id: NodeId, role: Role) -> Option<NodeId> {
        self.n(id).children.iter().copied().filter(|c| !self.n(*c).st.away()).find_map(|c| {
            if self.n(c).ext.as_ref().is_some_and(|e| e.semantics.role == role) { Some(c) } else { self.first(c, role) }
        })
    }

    /// The reported elements directly inside `id`, with their place relative to it.
    fn listed(&self, id: NodeId, x: f32, y: f32, quiet: bool, out: &mut Vec<(NodeId, Rect)>) {
        for &c in &self.n(id).children {
            let n = self.n(c);
            if n.st.away() || n.ext.as_ref().is_some_and(|e| e.semantics.hidden) {
                continue;
            }
            let role = self.role_of(c);
            if quiet && role == Role::Label {
                continue;
            }
            let (dx, dy) = self.shift(c);
            let r = Rect { x: x + dx, y: y + dy, w: n.rect.w, h: n.rect.h };
            match role {
                Role::None => self.listed(c, r.x, r.y, quiet, out),
                _ => out.push((c, r)),
            }
        }
    }

    fn work_out(&mut self, t: &mut Tree, id: NodeId, window: WindowId) {
        t.round.insert(id);
        if !t.known.contains_key(&id) {
            t.fresh.insert(id);
        }
        let mut is = self.meaning(id);
        if self.n(id).parent == NONE && is.role == Role::None {
            is.role = Role::Window;
        }
        let name = self.name_of(id, &is);
        let mut kids = vec![];
        self.listed(id, 0.0, 0.0, swallows_text(is.role), &mut kids);
        // One text that says the same as the name would only be read twice.
        if let ([(c, _)], true) = (&kids[..], named_by_content(is.role)) {
            if self.role_of(*c) == Role::Label {
                let n = self.n(*c);
                let same_text = if n.ext.is_none() && let Some(txt) = self.nodes.text_of(n.text) && txt.3.is_none() {
                    txt.0.trim() == name
                } else {
                    self.spoken(*c) == name
                };
                if same_text {
                    kids.clear();
                }
            }
        }
        let old = t.known.remove(&id);
        let number = old.as_ref().map_or_else(|| { t.next += 1; t.next }, |o| o.id);
        let n = self.n(id);
        let e = n.ext.as_deref();
        let off = is.disabled;
        let can = Can {
            click: !off && e.is_some_and(|e| e.on_click.is_some()),
            focus: !off && e.is_some_and(|e| e.takes_focus()),
            step: !off && !is.readonly && is.number.is_some() && matches!(is.role, Role::Slider | Role::SpinButton),
            edit: !off && !is.readonly && is.text.is_some(),
            expand: !off && is.expanded.is_some(),
        };
        let keys = e.map(|e| e.keys.shown()).unwrap_or_default();
        is.label = None;
        is.description.take_if(|d| *d == name);
        let mut item = Item {
            id: number, el: El(id), window, parent: old.as_ref().and_then(|o| o.parent), children: Vec::with_capacity(kids.len()), name, can, keys,
            rect: old.as_ref().map_or(Rect { x: 0.0, y: 0.0, w: n.rect.w, h: n.rect.h }, |o| Rect { w: n.rect.w, h: n.rect.h, ..o.rect }),
            scroll: e.map_or([0.0; 2], |e| e.scroll_at), is,
            clips: n.parent == NONE || n.layer.as_ref().is_some_and(|l| l.1.clip),
        };
        t.nodes.insert(number, id);
        // Listed before its children, filled in after them.
        t.changed.push(id);
        let mark = t.changed.len();
        for (c, r) in kids {
            if !t.known.contains_key(&c) {
                self.work_out(t, c, window);
            }
            let k = t.known.get_mut(&c).unwrap();
            if k.parent != Some(number) || k.rect != r {
                (k.parent, k.rect) = (Some(number), r);
                t.changed.push(c);
            }
            item.children.push(k.id);
        }
        let same = old.as_ref() == Some(&item);
        self.news(t, old.as_ref(), &item);
        if same {
            // Children keep their place in the list, so a stand-in is enough.
            t.changed[mark - 1] = NONE;
        }
        if let Some(o) = old && o.children != item.children {
            if o.children.len() > 16 && item.children.len() > 16 {
                let mut kept = FxHashSet::with_capacity_and_hasher(item.children.len(), Default::default());
                kept.extend(item.children.iter().copied());
                for &c in &o.children {
                    if !kept.contains(&c) {
                        self.unlist(t, c, number);
                    }
                }
            } else {
                for &c in &o.children {
                    if !item.children.contains(&c) {
                        self.unlist(t, c, number);
                    }
                }
            }
        }
        t.known.insert(id, item);
    }

    /// Takes an item out that is hidden or no longer reported, unless it moved elsewhere.
    fn unlist(&self, t: &mut Tree, item: u32, parent: u32) {
        let Some(&id) = t.nodes.get(&item) else { return };
        if t.known.get(&id).is_none_or(|i| i.parent != Some(parent)) {
            return;
        }
        let kids = t.known[&id].children.clone();
        t.forget(id);
        for k in kids {
            self.unlist(t, k, item);
        }
    }

    /// Text that changed in a live region is read out.
    fn news(&self, t: &mut Tree, old: Option<&Item>, new: &Item) {
        if new.name.is_empty() || old.is_some_and(|o| o.name == new.name) || !(swallows_text(new.is.role) || new.is.live != Say::Nothing) {
            return;
        }
        let mut id = new.el.0;
        while id != NONE {
            let live = if id == new.el.0 { new.is.live } else { self.live_of(id) };
            if live != Say::Nothing {
                // A region that appears together with its text is not news, except for alerts.
                if !t.fresh.contains(&id) || live == Say::Now {
                    t.out.say.push((new.name.clone(), live));
                }
                return;
            }
            id = self.n(id).parent;
        }
    }
}

/// Reads a message out, if a screen reader is running.
pub fn announce(text: impl Into<String>, how: Say) {
    let text = text.into();
    ui(|u| if let Some(t) = &mut u.a11y { t.say(text, how) });
}

/// Everything a window shows, as assistive technology sees it. For tests and tools.
pub fn semantic_tree(win: WindowId) -> Vec<Item> {
    ui(|u| u.items(win))
}

/// What keeps people from using a window with a screen reader or the keyboard. Empty is good.
pub fn accessibility_problems(win: WindowId) -> Vec<String> {
    use Role::*;
    let all = semantic_tree(win);
    let by: Items = Items(all.iter().map(|i| (i.id, i.clone())).collect());
    let mut out = vec![];
    for i in &all {
        let r = by.place(i.id).0;
        let mut bad = |what: &str| out.push(format!("{:?} \"{}\" at {:.0},{:.0} {:.0}x{:.0}: {what}", i.is.role, i.name, r.x, r.y, r.w, r.h));
        let control = i.can.click || i.can.focus && !matches!(i.is.role, ScrollArea | List | ListBox | Menu) || i.can.step || i.can.edit;
        if i.name.trim().is_empty() {
            match i.is.role {
                Image => bad("needs .label(..), or .semantics(|s| s.hidden = true) if it is decoration"),
                Dialog | AlertDialog => bad("needs .label(..) or a heading inside"),
                Region => bad("needs .label(..) or .labelled_by(..)"),
                Heading => bad("is empty"),
                Slider | SpinButton | Progress | TextInput | ComboBox | Checkbox | Radio | Switch => bad("has no name: use .label(..) or .labelled_by(..)"),
                _ if control => bad("has no name: put text inside or use .label(..)"),
                _ => {}
            }
        }
        match i.is.role {
            Checkbox | Radio | Switch | Toggle | MenuItemCheckbox | MenuItemRadio if i.is.checked.is_none() && !i.is.mixed => bad("does not say whether it is on: use .checked(..)"),
            ListBoxOption if i.is.selected.is_none() => bad("does not say whether it is chosen: use .selected(..)"),
            Slider | SpinButton if i.is.number.is_none() => bad("does not say its value: use .number(..)"),
            Button | Toggle | Link | Checkbox | Radio | Switch | Tab | MenuItem | MenuItemCheckbox | MenuItemRadio | Slider | SpinButton | TextInput
            | ComboBox if !i.can.focus && !i.is.disabled => {
                bad("cannot be reached with the keyboard: use .focusable()")
            }
            _ => {}
        }
        if i.can.click && i.is.role == Label {
            bad("can be clicked but is only a label: give it a role");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{reactive::signal, testing::TestApp};

    #[test]
    fn large_container_and_editor_sibling_updates_stay_consistent() {
        let extra = signal(false);
        let flip = signal(false);
        let mut app = TestApp::new(800.0, 600.0, move || {
            let mut kids: Vec<El> = (0..40).map(|i| row().on_click(|| ()).child(text(format!("B{i}")))).collect();
            kids.push(row().on_click(|| ()).visible(move || extra.get()).child(text("Extra")));
            kids.push(editor("hello world\nsecond line").size(200.0, 60.0));
            kids.push(row().on_click(|| ()).visible(move || flip.get()).child(text("Flip")));
            col().children(kids)
        });
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Items::default()));
        let s = seen.clone();
        ui(|u| {
            u.start_a11y(move |up| s.borrow_mut().apply(&up));
            u.sync_a11y();
        });
        for i in 0..4 {
            extra.set(i % 2 == 0);
            flip.set(i % 2 == 1);
            app.update();
            let fresh: FxHashMap<u32, Item> = semantic_tree(WindowId(0)).into_iter().map(|it| (it.id, it)).collect();
            assert_eq!(seen.borrow().0.len(), fresh.len());
            // Idle sync produces no update.
            let again = ui(|u| u.sync_tree());
            assert!(again.is_none());
        }
    }
}
