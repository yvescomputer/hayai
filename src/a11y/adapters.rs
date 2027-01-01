//! macOS and Windows: the tree in AccessKit's terms, whose adapters speak NSAccessibility and UI Automation.
//!
//! The app thread keeps a copy of the tree up to date. The thread with the windows takes from it what
//! changed in a window, after it was woken. Nothing starts before the system asks about a window.

#![cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))] // on Linux only its tests

use super::*;
use crate::app::{Wake, post};
use accesskit::{Action, ActionData, ActionRequest, Affine, Live, Node, Role as R, TextPosition, TextSelection, NodeId as Id, TreeId, TreeUpdate, Vec2};
use std::{ops::Range, sync::{LazyLock, Condvar, Mutex, MutexGuard, atomic::{AtomicU64, Ordering::Relaxed}}};

/// Lines of text are nodes of their own there: the number of the item, and above it which piece of its text.
const PIECE: u32 = 32;
/// Messages to read out are nodes at the end of a window.
const SAID: u64 = 1 << 63;

#[derive(Default)]
struct Shared {
    wake: Option<Wake>,
    asked: bool,
    items: Items,
    windows: FxHashMap<WindowId, u32>,
    active: Option<(u32, u32)>,
    lit: Option<u32>,
    changed: FxHashSet<u32>,
    /// The latest messages, the window that shows them, and whether that window has them already.
    said: Vec<(u64, String, Say)>,
    said_in: u32,
    said_new: bool,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(Default::default);
static NEWS: Condvar = Condvar::new();
/// Counts changes, so that windows see at a glance whether there is something for them.
static VERSION: AtomicU64 = AtomicU64::new(0);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn start(wake: Wake) {
    if std::env::var("HAYAI_A11Y").is_ok_and(|v| v != "0") {
        ask();
    }
    let mut s = shared();
    if s.asked {
        wake.wake();
    }
    s.wake = Some(wake);
}

/// Has the app thread keep the copy up to date from now on.
fn ask() {
    if !std::mem::replace(&mut shared().asked, true) {
        post(|| ui(|u| u.start_a11y(|u| {
            let mut s = shared();
            s.apply(u);
            VERSION.fetch_add(1, Relaxed);
            NEWS.notify_all();
            let wake = s.wake.clone();
            drop(s);
            wake.inspect(|w| w.wake());
        })));
    }
}

impl Shared {
    fn apply(&mut self, mut u: Update) {
        let same = u.lit == self.lit && !u.items.iter().any(|i| Some(i.id) == u.lit && self.items.get(i.id).is_none_or(|o| o.name != i.name));
        self.items.apply(&u);
        // A list in a window of its own is in another tree, where the field cannot point at its rows.
        if let (false, Some(a), Some(l)) = (same, u.active, u.lit.and_then(|l| self.items.get(l))) && self.items.get(a.0).is_some_and(|w| w.window != l.window) {
            u.say.push((l.name.clone(), Say::Now));
        }
        for g in &u.gone {
            self.changed.remove(g);
            self.windows.retain(|_, w| w != g);
        }
        for i in &u.items {
            self.changed.insert(i.id);
            if i.parent.is_none() {
                self.windows.insert(i.window, i.id);
            }
        }
        if (self.active, self.lit) != (u.active, u.lit) && (self.lit.is_some() || u.lit.is_some()) {
            // The row the arrow keys are at is told by what has the focus.
            self.changed.extend([self.active, u.active].into_iter().flatten().map(|a| a.1));
        }
        (self.active, self.lit) = (u.active, u.lit);
        if !u.say.is_empty() {
            let shown = u.active.map(|a| a.0).or(self.windows.values().next().copied()).unwrap_or(0);
            let next = self.said.last().map_or(SAID, |s| s.0 + 1);
            // The window that had the messages before has to let go of them.
            self.changed.insert(std::mem::replace(&mut self.said_in, shown));
            self.changed.insert(shown);
            self.said = u.say.into_iter().zip(next..).map(|((t, how), id)| (id, t, how)).collect();
            self.said_new = true;
        }
    }

    /// Everything in a window, or only what changed in it. None: the window is not known yet.
    fn update(&mut self, win: WindowId, scale: f32, whole: bool) -> Option<TreeUpdate> {
        let root = *self.windows.get(&win)?;
        let mut nodes = vec![];
        if whole {
            self.below(root, scale, &mut nodes);
        }
        let items = &self.items;
        let use_cache = !whole && self.changed.len() > 16;
        let mut linked_cache: FxHashMap<u32, bool> = Default::default();
        let mut child_sets: FxHashMap<u32, FxHashSet<u32>> = Default::default();
        self.changed.retain(|&id| match items.get(id) {
            Some(i) if i.window == win => {
                if !whole {
                    let ok = if use_cache {
                        items.linked_cached(i, &mut linked_cache, &mut child_sets)
                    } else {
                        items.linked(i)
                    };
                    if ok {
                        push(items, i, scale, &mut nodes);
                    }
                }
                false
            }
            i => i.is_some(),
        });
        if self.said_in == root {
            if let Some(n) = nodes.iter_mut().find(|n| n.0 == Id(root as u64)) {
                self.said.iter().for_each(|s| n.1.push_child(Id(s.0)));
                if whole || std::mem::take(&mut self.said_new) {
                    for (id, text, how) in &self.said {
                        let mut n = Node::new(R::Label);
                        n.set_value(text.as_str());
                        n.set_live(if *how == Say::Now { Live::Assertive } else { Live::Polite });
                        nodes.push((Id(*id), n));
                    }
                }
            }
        }
        let focus = self.active.filter(|a| a.0 == root).and_then(|a| items.get(a.1)).filter(|i| i.window == win && items.linked(i));
        if let (Some(f), Some(l)) = (focus, self.lit.and_then(|l| items.get(l))) && let Some(n) = nodes.iter_mut().find(|n| n.0 == Id(f.id as u64))
            && l.window == win && items.linked(l) {
            n.1.set_active_descendant(Id(l.id as u64));
        }
        let mut tree = accesskit::Tree::new(Id(root as u64));
        tree.toolkit_name = Some("Hayai".into());
        Some(TreeUpdate { nodes, tree: Some(tree), tree_id: TreeId::ROOT, focus: Id(focus.map_or(root, |i| i.id) as u64) })
    }

    fn below(&self, id: u32, scale: f32, out: &mut Vec<(Id, Node)>) {
        if let Some(i) = self.items.get(id) {
            push(&self.items, i, scale, out);
            self.items.kids(i).for_each(|c| self.below(c, scale, out));
        }
    }

    /// What a request from outside means for an element.
    fn meant(&self, r: ActionRequest) -> Option<(u32, Assist)> {
        let id = r.target_node.0;
        let i = self.items.get(id as u32).filter(|_| id < SAID)?;
        let what = match (r.action, r.data) {
            (Action::Click, _) => Assist::Click,
            (Action::Focus, _) => Assist::Focus,
            (Action::Increment, _) => Assist::Increment,
            (Action::Decrement, _) => Assist::Decrement,
            (Action::Expand, _) => Assist::Expand,
            (Action::Collapse, _) => Assist::Collapse,
            (Action::ScrollIntoView, _) => Assist::ScrollIntoView,
            (Action::SetValue, Some(ActionData::NumericValue(v))) => Assist::SetNumber(v),
            (Action::SetValue, Some(ActionData::Value(v))) if i.is.text.is_some() => Assist::SetText(v.into()),
            (Action::SetValue, Some(ActionData::Value(v))) => Assist::SetNumber(v.trim().parse().ok()?),
            (Action::ReplaceSelectedText, Some(ActionData::Value(v))) => Assist::Insert(v.into()),
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(s))) => {
                let t = i.is.text.as_ref()?;
                let all = pieces(t);
                let byte = |p: TextPosition| {
                    let r = &all.get((p.node.0 >> PIECE).checked_sub(1)? as usize)?.0;
                    Some(t.text[r.clone()].char_indices().nth(p.character_index).map_or(r.end, |c| r.start + c.0))
                };
                Assist::Select { anchor: byte(s.anchor)?, caret: byte(s.focus)? }
            }
            _ => return None,
        };
        Some((i.id, what))
    }
}

impl Items {
    fn kids<'a>(&'a self, i: &'a Item) -> impl Iterator<Item = u32> + 'a {
        i.children.iter().copied().filter(|c| self.get(*c).is_some_and(|c| c.parent == Some(i.id)))
    }
    /// AccessKit stops the program for nodes that hang nowhere.
    fn linked(&self, i: &Item) -> bool {
        match i.parent {
            None => true,
            Some(p) => self.get(p).is_some_and(|p| p.children.contains(&i.id) && self.linked(p)),
        }
    }
    /// Same as `linked`, caching ancestor status and large child lists to stay O(n) for batch updates.
    fn linked_cached(&self, i: &Item, linked: &mut FxHashMap<u32, bool>, sets: &mut FxHashMap<u32, FxHashSet<u32>>) -> bool {
        if let Some(&ok) = linked.get(&i.id) {
            return ok;
        }
        let ok = match i.parent {
            None => true,
            Some(pid) => self.get(pid).is_some_and(|p| {
                let has = if p.children.len() > 16 {
                    sets.entry(pid)
                        .or_insert_with(|| p.children.iter().copied().collect())
                        .contains(&i.id)
                } else {
                    p.children.contains(&i.id)
                };
                has && self.linked_cached(p, linked, sets)
            }),
        };
        linked.insert(i.id, ok);
        ok
    }
}

fn role(items: &Items, i: &Item) -> R {
    let s = &i.is;
    match s.role {
        Role::None => R::GenericContainer,
        Role::Group => R::Group,
        Role::Label => R::Label,
        Role::Paragraph => R::Paragraph,
        Role::Heading => R::Heading,
        Role::Button | Role::Toggle => R::Button,
        Role::Link => R::Link,
        Role::Checkbox => R::CheckBox,
        Role::Radio => R::RadioButton,
        Role::RadioGroup => R::RadioGroup,
        Role::Switch => R::Switch,
        Role::Slider => R::Slider,
        Role::SpinButton => R::SpinButton,
        Role::Progress => R::ProgressIndicator,
        Role::TextInput => match &s.text {
            Some(t) if t.password => R::PasswordInput,
            Some(t) if t.multiline => R::MultilineTextInput,
            _ => R::TextInput,
        },
        Role::ComboBox if s.text.is_some() => R::EditableComboBox,
        Role::ComboBox => R::ComboBox,
        // Rows one can choose from make it a list box.
        Role::List if items.kids(i).any(|c| items.get(c).is_some_and(|c| c.is.selected.is_some())) => R::ListBox,
        Role::List => R::List,
        Role::ListItem if s.selected.is_some() => R::ListBoxOption,
        Role::ListItem => R::ListItem,
        Role::ListBox => R::ListBox,
        Role::ListBoxOption => R::ListBoxOption,
        Role::Tree => R::Tree,
        Role::TreeItem => R::TreeItem,
        Role::Tab => R::Tab,
        Role::TabList => R::TabList,
        Role::TabPanel => R::TabPanel,
        Role::Toolbar => R::Toolbar,
        Role::MenuBar => R::MenuBar,
        Role::Menu => R::Menu,
        Role::MenuItem => R::MenuItem,
        Role::MenuItemCheckbox => R::MenuItemCheckBox,
        Role::MenuItemRadio => R::MenuItemRadio,
        Role::Dialog => R::Dialog,
        Role::AlertDialog => R::AlertDialog,
        Role::Alert => R::Alert,
        Role::Status => R::Status,
        Role::Tooltip => R::Tooltip,
        Role::Image => R::Image,
        Role::Table => R::Table,
        Role::Row => R::Row,
        Role::Cell => R::Cell,
        Role::ColumnHeader => R::ColumnHeader,
        Role::Separator => R::Splitter,
        Role::ScrollArea => R::ScrollView,
        Role::Region => R::Region,
        Role::Window => R::Window,
    }
}

fn rect(r: Rect) -> accesskit::Rect {
    accesskit::Rect::new(r.x as f64, r.y as f64, (r.x + r.w) as f64, (r.y + r.h) as f64)
}

fn push(items: &Items, i: &Item, scale: f32, out: &mut Vec<(Id, Node)>) {
    let s = &i.is;
    let mut n = Node::new(role(items, i));
    let [sx, sy] = i.scroll;
    let mut t = Affine::translate(Vec2::new((i.rect.x - sx) as f64, (i.rect.y - sy) as f64));
    if i.parent.is_none() {
        t = Affine::scale((scale * super::zoomed()) as f64) * t;
    }
    n.set_transform(t);
    n.set_bounds(rect(Rect { x: sx, y: sy, ..i.rect }));
    if i.clips {
        n.set_clips_children();
    }
    if !i.name.is_empty() {
        // Plain text is its own value there.
        if s.role == Role::Label { n.set_value(i.name.as_str()) } else { n.set_label(i.name.as_str()) }
    }
    if let Some(d) = &s.description {
        n.set_description(d.as_str());
    }
    if let Some(v) = &s.value {
        n.set_value(v.as_str());
    }
    if let Some((now, min, max)) = s.number {
        n.set_numeric_value(now);
        n.set_min_numeric_value(min);
        n.set_max_numeric_value(max);
        s.step.inspect(|v| n.set_numeric_value_step(*v));
    }
    if s.mixed {
        n.set_toggled(accesskit::Toggled::Mixed);
    } else if let Some(c) = s.checked {
        n.set_toggled(c.into());
    }
    s.selected.inspect(|v| n.set_selected(*v));
    s.expanded.inspect(|v| n.set_expanded(*v));
    if s.disabled { n.set_disabled() }
    if s.readonly { n.set_read_only() }
    if s.required { n.set_required() }
    if s.invalid { n.set_invalid(accesskit::Invalid::True) }
    if s.busy { n.set_busy() }
    if s.modal { n.set_modal() }
    if s.level > 0 {
        n.set_level(s.level as usize);
    }
    if let Some((at, of)) = s.place {
        n.set_position_in_set(at as usize);
        n.set_size_of_set(of as usize);
    }
    if !i.keys.is_empty() {
        n.set_keyboard_shortcut(i.keys.as_str());
    }
    let can = [
        (i.can.click, &[Action::Click][..]),
        (i.can.focus, &[Action::Focus]),
        (i.can.step, &[Action::Increment, Action::Decrement, Action::SetValue]),
        (i.can.edit, &[Action::SetValue, Action::ReplaceSelectedText]),
        (i.is.text.is_some() && !i.is.disabled, &[Action::SetTextSelection]),
        (i.can.expand, &[if s.expanded == Some(true) { Action::Collapse } else { Action::Expand }]),
        (i.parent.is_some(), &[Action::ScrollIntoView]),
    ];
    can.iter().filter(|c| c.0).flat_map(|c| c.1).for_each(|a| n.add_action(*a));
    n.set_children(items.kids(i).map(|c| Id(c as u64)).collect::<Vec<_>>());
    let at = out.len();
    out.push((Id(i.id as u64), n));
    if let Some(t) = &s.text {
        text(i, t, at, out);
    }
}

type Piece = (Range<usize>, Option<usize>);

/// The text cut into pieces of one line and at most 255 characters each, with the line they are on.
fn pieces(t: &TextContent) -> Vec<Piece> {
    fn hard(t: &str, from: usize, out: &mut Vec<Piece>) {
        let mut at = from;
        out.extend(t.split_inclusive('\n').map(|l| { at += l.len(); (at - l.len()..at, None) }));
    }
    let (s, mut lines, mut at) = (t.text.as_str(), Vec::<Piece>::new(), 0);
    let ends = t.lines.iter().enumerate().map(|(k, l)| (l.range.clone(), Some(k))).chain([(s.len()..s.len(), None)]);
    for (r, line) in ends {
        let r = r.start.min(s.len())..r.end.min(s.len());
        if r.start > at {
            // What ends a line belongs to it.
            let gap = &s[at..r.start];
            let end = if gap.len() < 3 && gap.trim().is_empty() { gap.len() } else { gap.starts_with('\n') as usize };
            if let Some((l, Some(_))) = lines.last_mut() {
                l.end += end;
                at += end;
            }
            hard(&s[at..r.start], at, &mut lines);
        }
        at = at.max(r.end);
        if line.is_some() || lines.is_empty() || s.ends_with('\n') && lines.last().is_some_and(|l| !l.0.is_empty()) {
            lines.push((r, line));
        }
    }
    let mut out = vec![];
    for (r, line) in lines {
        let mut from = r.start;
        let mut cuts = s[r.clone()].char_indices().skip(255).step_by(255).map(|c| r.start + c.0).peekable();
        while let Some(c) = cuts.next() {
            out.push((from..c, line));
            from = c;
        }
        out.push((from..r.end, line));
    }
    out
}

fn text(i: &Item, t: &TextContent, at: usize, out: &mut Vec<(Id, Node)>) {
    let id = |k: usize| Id(i.id as u64 | (k as u64 + 1) << PIECE);
    let all = pieces(t);
    let place = |byte: usize| {
        let k = all.iter().position(|p| byte < p.0.end).unwrap_or(all.len() - 1);
        let r = &all[k].0;
        TextPosition { node: id(k), character_index: t.text[r.start..byte.clamp(r.start, r.end)].chars().count() }
    };
    let n = &mut out[at].1;
    (0..all.len()).for_each(|k| n.push_child(id(k)));
    n.set_text_selection(TextSelection { anchor: place(t.anchor), focus: place(t.caret) });
    for (k, (r, line)) in all.iter().enumerate() {
        let s = &t.text[r.clone()];
        let mut n = Node::new(R::TextRun);
        if t.password {
            n.set_value("\u{2022}".repeat(s.chars().count()));
            n.set_character_lengths(vec!['\u{2022}'.len_utf8() as u8; s.chars().count()]);
        } else {
            n.set_value(s);
            n.set_character_lengths(s.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
            let mut space = true;
            n.set_word_starts(s.chars().enumerate().filter_map(|(k, c)| (std::mem::replace(&mut space, c.is_whitespace()) && !c.is_whitespace()).then_some(k as u8)).collect::<Vec<_>>());
        }
        let mut area = Rect::default();
        if let Some(line) = line {
            let l = &t.lines[*line];
            if k > 0 && all[k - 1].1 == Some(*line) {
                n.set_previous_on_line(id(k - 1));
            }
            if all.get(k + 1).is_some_and(|p| p.1 == Some(*line)) {
                n.set_next_on_line(id(k + 1));
            }
            area = l.rect;
            let first = t.text[l.range.start..r.start].chars().count();
            let mut stops: Vec<f32> = l.stops.iter().skip(first).take(s.chars().count() + 1).copied().collect();
            if let Some(last) = stops.last().copied() {
                // A line feed after what the line says it covers.
                stops.resize(s.chars().count() + 1, last);
                let (from, to) = stops.iter().fold((f32::MAX, f32::MIN), |(p, q), x| (p.min(*x), q.max(*x)));
                area = Rect { x: area.x + from, w: to - from, ..area };
                n.set_character_positions(stops.windows(2).map(|w| w[0].min(w[1]) - from).collect::<Vec<_>>());
                n.set_character_widths(stops.windows(2).map(|w| (w[1] - w[0]).abs()).collect::<Vec<_>>());
            }
        }
        n.set_text_direction(accesskit::TextDirection::LeftToRight);
        n.set_transform(Affine::translate(Vec2::new((area.x + i.scroll[0]) as f64, (area.y + i.scroll[1]) as f64)));
        n.set_bounds(rect(Rect { x: 0.0, y: 0.0, ..area }));
        out.push((id(k), n));
    }
}

fn act(r: ActionRequest) {
    let Some((id, what)) = shared().meant(r) else { return };
    post(move || {
        if let Some(n) = ui(|u| u.item_node(id)) {
            assist(El(n), what);
        }
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use adapter::Adapter;

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod adapter {
    use super::*;
    use std::{cell::{Cell, RefCell}, rc::Rc};
    #[cfg(target_os = "macos")]
    use accesskit_macos::{QueuedEvents, SubclassingAdapter};
    #[cfg(target_os = "windows")]
    use accesskit_windows::{QueuedEvents, SubclassingAdapter};

    const FIRST_ANSWER: std::time::Duration = std::time::Duration::from_millis(200);

    /// The link of one window to assistive technology. Belongs to the thread with the windows.
    pub struct Adapter {
        window: WindowId,
        /// None when switched off, and once the window is about to go.
        inner: RefCell<Option<SubclassingAdapter>>,
        state: Rc<State>,
        seen: Cell<u64>,
    }

    struct State {
        scale: Cell<f32>,
        /// Whether the whole window was handed over, so that changes are enough.
        whole: Cell<bool>,
    }

    struct Handler(WindowId, Rc<State>);
    impl accesskit::ActivationHandler for Handler {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            ask();
            // The first answer should be right already. The app thread never waits for this one, so it is
            // there after a moment, unless the app is busy; then it follows as an update.
            let (mut s, _) = NEWS.wait_timeout_while(shared(), FIRST_ANSWER, |s| !s.windows.contains_key(&self.0)).unwrap_or_else(|e| e.into_inner());
            let u = s.update(self.0, self.1.scale.get(), true);
            self.1.whole.set(u.is_some());
            u
        }
    }
    struct Actions;
    impl accesskit::ActionHandler for Actions {
        fn do_action(&mut self, r: ActionRequest) {
            act(r);
        }
    }

    impl Adapter {
        /// `raw` is the window's HWND or NSView. On Windows it must not have been shown yet.
        pub fn new(window: WindowId, raw: *mut std::ffi::c_void, scale: f32) -> Adapter {
            let state = Rc::new(State { scale: Cell::new(scale), whole: Cell::new(false) });
            let on = std::env::var("HAYAI_A11Y").map_or(true, |v| v != "0") && !raw.is_null();
            let handler = Handler(window, state.clone());
            #[cfg(target_os = "windows")]
            let inner = on.then(|| SubclassingAdapter::new(accesskit_windows::HWND(raw), handler, Actions));
            #[cfg(target_os = "macos")]
            let inner = on.then(|| unsafe { SubclassingAdapter::new(raw, handler, Actions) });
            Adapter { window, inner: RefCell::new(inner), state, seen: Cell::new(0) }
        }

        /// Hands over what changed since the last time. Costs next to nothing when nothing did.
        pub fn update(&self, scale: f32) {
            let v = VERSION.load(Relaxed);
            if v == 0 || v == self.seen.get() && scale == self.state.scale.get() {
                return;
            }
            self.seen.set(v);
            let whole = !self.state.whole.get() || self.state.scale.replace(scale) != scale;
            self.with(|a| {
                let mut s = shared();
                if !s.windows.contains_key(&self.window) {
                    return None;
                }
                a.update_if_active(|| {
                    self.state.whole.set(true);
                    s.update(self.window, scale, whole).unwrap()
                })
            });
        }

        #[cfg(target_os = "macos")]
        pub fn focus(&self, on: bool) {
            self.with(|a| a.update_view_focus_state(on));
        }

        /// Lets go of the window, which has to be done before it is destroyed.
        pub fn close(&self) {
            let gone = self.inner.borrow_mut().take();
            drop(gone);
        }

        /// Events may call back into the window, so they go out when nothing is borrowed any more.
        fn with(&self, f: impl FnOnce(&mut SubclassingAdapter) -> Option<QueuedEvents>) {
            let e = self.inner.borrow_mut().as_mut().and_then(f);
            if let Some(e) = e {
                e.raise();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit_consumer::{Tree, TreeChangeHandler, Node as Seen};

    fn field(text: &str, caret: usize, lines: Vec<TextLine>) -> Box<TextContent> {
        Box::new(TextContent { text: text.into(), anchor: caret, caret, multiline: true, password: false, lines })
    }
    fn item(id: u32, parent: Option<u32>, children: &[u32], role: Role, name: &str) -> Item {
        let rect = Rect { x: 10.0, y: 20.0, w: 100.0, h: 40.0 };
        let is = Semantics { role, ..Default::default() };
        Item { id, el: El(id), window: WindowId(0), parent, children: children.to_vec(), name: name.into(), is, rect, scroll: [0.0; 2], clips: false, can: Can::default(), keys: String::new() }
    }
    struct Quiet;
    impl TreeChangeHandler for Quiet {
        fn node_added(&mut self, _: &Seen) {}
        fn node_updated(&mut self, _: &Seen, _: &Seen) {}
        fn focus_moved(&mut self, _: Option<&Seen>, _: Option<&Seen>) {}
        fn node_removed(&mut self, _: &Seen) {}
    }
    fn find<'a>(n: Seen<'a>, name: &str) -> Option<Seen<'a>> {
        if n.label().as_deref() == Some(name) || n.value().as_deref() == Some(name) { return Some(n) }
        n.children().find_map(|c| find(c, name))
    }

    #[test]
    fn a_window_and_its_changes() {
        let mut s = Shared::default();
        let mut list = item(2, Some(1), &[3], Role::List, "rows");
        (list.scroll, list.clips) = ([0.0, 5.0], true);
        let mut row = item(3, Some(2), &[], Role::ListItem, "one");
        row.can.click = true;
        s.apply(Update { items: vec![item(1, None, &[2], Role::Window, "win"), list.clone(), row], active: Some((1, 3)), ..Default::default() });
        assert!(s.update(WindowId(7), 1.0, true).is_none());
        let mut t = Tree::new(s.update(WindowId(0), 2.0, true).unwrap(), true);
        {
            let row = t.state().focus().unwrap();
            assert_eq!(row.label().unwrap(), "one");
            let b = row.bounding_box().unwrap();
            // (10 + 10 + 10, 20 + 20 - 5 + 20) twice as large.
            assert_eq!((b.x0, b.y0, b.width(), b.height()), (60.0, 110.0, 200.0, 80.0));
        }
        // One row goes, another comes, and something is said twice.
        list.children = vec![4];
        s.apply(Update { items: vec![list, item(4, Some(2), &[], Role::ListItem, "two")], gone: vec![3], active: Some((1, 4)), say: vec![("saved".into(), Say::Polite)], ..Default::default() });
        let u = s.update(WindowId(0), 2.0, false).unwrap();
        assert_eq!(u.nodes.len(), 4, "window for the message, list, row, message");
        t.update_and_process_changes(u, &mut Quiet);
        assert!(find(t.state().root(), "one").is_none() && find(t.state().root(), "two").is_some() && find(t.state().root(), "saved").is_some());
        let first = s.said[0].0;
        s.apply(Update { active: Some((1, 4)), say: vec![("saved".into(), Say::Now)], ..Default::default() });
        t.update_and_process_changes(s.update(WindowId(0), 2.0, false).unwrap(), &mut Quiet);
        assert_ne!(s.said[0].0, first, "the same words again are news again");
        assert!(s.update(WindowId(0), 2.0, false).unwrap().nodes.is_empty());
        // Something that hangs nowhere is left out instead of ending the program.
        s.apply(Update { items: vec![item(9, Some(3), &[], Role::Label, "lost")], active: Some((1, 9)), ..Default::default() });
        let u = s.update(WindowId(0), 2.0, false).unwrap();
        assert!(u.nodes.is_empty() && u.focus == Id(1));
    }

    #[test]
    fn the_row_the_arrows_are_at_counts_as_focused() {
        let mut s = Shared::default();
        let at = |lit| Update { active: Some((1, 2)), lit, ..Default::default() };
        let items = vec![
            item(1, None, &[2, 3], Role::Window, "win"), item(2, Some(1), &[], Role::ComboBox, "field"), item(3, Some(1), &[4, 5], Role::ListBox, "rows"),
            item(4, Some(3), &[], Role::ListBoxOption, "one"), item(5, Some(3), &[], Role::ListBoxOption, "two"),
        ];
        s.apply(Update { items, ..at(Some(4)) });
        let mut t = Tree::new(s.update(WindowId(0), 1.0, true).unwrap(), true);
        assert_eq!(t.state().focus().unwrap().label().unwrap(), "one");
        for (lit, name) in [(Some(5), "two"), (None, "field"), (Some(4), "one"), (Some(9), "field")] {
            s.apply(at(lit));
            let u = s.update(WindowId(0), 1.0, false).unwrap();
            assert_eq!((u.nodes.len(), u.focus), (1, Id(2)), "only the field is sent again");
            t.update_and_process_changes(u, &mut Quiet);
            assert_eq!(t.state().focus().unwrap().label().unwrap(), name);
        }
    }

    #[test]
    fn a_row_in_another_window_is_read_out() {
        let mut s = Shared::default();
        let (mut list, mut row) = (item(3, None, &[4], Role::Window, "popup"), item(4, Some(3), &[], Role::ListBoxOption, "one"));
        (list.window, row.window) = (WindowId(1), WindowId(1));
        let at = |items: Vec<Item>, lit| Update { items, active: Some((1, 2)), lit, ..Default::default() };
        s.apply(at(vec![item(1, None, &[2], Role::Window, "win"), item(2, Some(1), &[], Role::ComboBox, "field")], None));
        let mut t = Tree::new(s.update(WindowId(0), 1.0, true).unwrap(), true);
        // It opens, and then typing puts something else into the same row.
        for (name, items) in [("one", vec![list, row.clone()]), ("two", vec![Item { name: "two".into(), ..row }])] {
            s.apply(at(items, Some(4)));
            t.update_and_process_changes(s.update(WindowId(0), 1.0, false).unwrap(), &mut Quiet);
            assert_eq!(t.state().focus().unwrap().label().unwrap(), "field");
            assert_eq!(find(t.state().root(), name).unwrap().live(), Live::Assertive);
            let said = s.said[0].0;
            s.apply(at(vec![], Some(4)));
            assert_eq!((s.said.len(), s.said[0].0), (1, said), "once only");
        }
    }

    #[test]
    fn text_in_pieces() {
        // Lines as shown, the last one cut off by the view.
        let long = "word ".repeat(120);
        let text = format!("ab cd\n{long}\nend");
        let stops = |n: usize| (0..=n).map(|k| k as f32 * 8.0).collect::<Vec<_>>();
        let line = |r: Range<usize>, y: f32| TextLine { rect: Rect { x: 4.0, y, w: r.len() as f32 * 8.0, h: 16.0 }, stops: stops(r.len()), range: r };
        let t = field(&text, 8, vec![line(0..5, 0.0), line(6..606, 16.0)]);
        let p = pieces(&t);
        assert_eq!(p.iter().map(|p| p.0.clone()).collect::<Vec<_>>(), [0..6, 6..261, 261..516, 516..607, 607..610]);
        assert_eq!(p.iter().map(|p| p.1).collect::<Vec<_>>(), [Some(0), Some(1), Some(1), Some(1), None]);
        for (text, n) in [("", 1), ("a", 1), ("a\n", 2), ("\n\n", 3)] {
            let p = pieces(&field(text, 0, vec![]));
            assert_eq!((p.len(), p[0].0.start, p.last().unwrap().0.end), (n, 0, text.len()), "{text:?}");
        }

        let mut s = Shared::default();
        let mut f = item(2, Some(1), &[], Role::TextInput, "notes");
        f.is.text = Some(t);
        s.apply(Update { items: vec![item(1, None, &[2], Role::Window, "win"), f], active: Some((1, 2)), ..Default::default() });
        let tree = Tree::new(s.update(WindowId(0), 1.0, true).unwrap(), true);
        let n = tree.state().focus().unwrap();
        assert!(n.supports_text_ranges());
        assert_eq!(n.document_range().text(), text);
        let caret = n.text_selection_focus().unwrap();
        assert_eq!(caret.to_global_utf16_index(), 8);
        let mut word = caret.to_degenerate_range();
        word.set_start(caret.backward_to_word_start());
        word.set_end(caret.forward_to_word_end());
        assert_eq!(word.text(), "word ");
        let b = word.bounding_boxes()[0];
        assert_eq!((b.x0, b.y0, b.width()), (10.0 + 10.0 + 4.0, 20.0 + 20.0 + 16.0, 40.0));
        // And back: a selection made outside arrives in bytes.
        let at = |piece: u64, character_index| TextPosition { node: Id(2 | (piece + 1) << PIECE), character_index };
        let data = Some(ActionData::SetTextSelection(TextSelection { anchor: at(0, 3), focus: at(2, 1) }));
        let got = s.meant(ActionRequest { action: Action::SetTextSelection, target_tree: TreeId::ROOT, target_node: Id(2), data });
        assert_eq!(got, Some((2, Assist::Select { anchor: 3, caret: 262 })));
    }

    #[test]
    fn a_password_stays_secret() {
        let mut s = Shared::default();
        let mut f = item(2, Some(1), &[], Role::TextInput, "password");
        f.is.text = Some(Box::new(TextContent { password: true, ..*field("h\u{e4}!", 1, vec![]) }));
        s.apply(Update { items: vec![item(1, None, &[2], Role::Window, "win"), f], active: Some((1, 2)), ..Default::default() });
        let u = s.update(WindowId(0), 1.0, true).unwrap();
        let tree = Tree::new(u, true);
        assert_eq!(tree.state().focus().unwrap().document_range().text(), "\u{2022}".repeat(3));
    }
}
