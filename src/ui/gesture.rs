//! Presses that become something else: drags, long presses, double clicks, swipes, drag and drop,
//! reordering, panes that can be resized.
//!
//! When a gesture begins, whoever had the press gets `Event::Cancel` and no click follows. From then on
//! the pointer belongs to the gesture until the button is released or Escape is pressed.
//! What moves with the pointer does so on the render thread (`Props::follow`), so it never lags behind.

use super::{overlay::host, *};
use crate::{clock::now, input::*, motion::Motion, reactive::{Scope, memo, scope}, task::{Timer, after}};
use std::{
    any::TypeId,
    cell::Cell,
    time::{Duration, Instant},
};

/// Pixels the pointer may wander before a press counts as a drag.
const SLOP: f32 = 4.0;
const LONG: Duration = Duration::from_millis(450);

/// Directions something can move in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum Axis {
    X,
    Y,
    Both,
}

/// Where in its course a drag is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// The pointer has moved far enough. `Move` follows right away.
    Start,
    /// The pointer went on.
    Move,
    /// The button was let go.
    End,
    /// Escape was pressed, or something else took over: put everything back.
    Cancel,
}

/// Where a drag is. Positions are in the window, in logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Drag {
    /// Whether it begins, goes on or ends.
    pub phase: Phase,
    /// Where the button was pressed.
    pub from: (f32, f32),
    /// Where the pointer is.
    pub at: (f32, f32),
    /// The way since then.
    pub dx: f32,
    /// And down.
    pub dy: f32,
    /// Speed in pixels per second, for things that fly on when let go.
    pub vx: f32,
    /// And down.
    pub vy: f32,
    /// Keys held at the moment.
    pub mods: Mods,
}

type OnDrag = Rc<dyn Fn(&Drag)>;
type OnPoint = Rc<dyn Fn(&PointerEvent)>;

/// What an element does with presses. Most elements have none of it.
#[derive(Default)]
pub(crate) struct Gestures {
    drags: Vec<(Axis, OnDrag)>,
    long: Option<OnPoint>,
    double: Option<OnPoint>,
    second: Option<OnPoint>,
    swipe: Option<(Axis, OnDrag)>,
    scroll: Option<Rc<dyn Fn(f32, f32) -> bool>>,
    target: Option<Target>,
    /// Only a press on a handle inside starts a drag, if there is one.
    handle: bool,
}

/// What a drag and drop may end on.
#[derive(Clone)]
struct Target {
    kind: TypeId,
    over: Signal<bool>,
    drop: Rc<dyn Fn(&dyn Any, &PointerEvent)>,
}

/// A press that may still become a gesture, or has.
pub(crate) struct Press {
    from: (f32, f32),
    /// Elements that would like it, innermost first.
    who: Vec<NodeId>,
    pub active: NodeId,
    run: Option<OnDrag>,
    long: Option<Timer>,
    /// It was a long press, or whoever had it is gone: nothing more comes of it.
    done: bool,
    trail: Vec<(Instant, f32, f32)>,
}

/// Something flying along with the pointer to be dropped somewhere.
struct Cargo {
    /// Where it came from. It may be gone by now: a list only has the rows that are in view.
    source: NodeId,
    what: Rc<dyn Any>,
    preview: NodeId,
    win: WindowId,
    dragging: Signal<bool>,
    over: Option<(NodeId, Target)>,
    /// What the preview consists of.
    scope: Scope,
}
thread_local!(static CARGO: RefCell<Option<Cargo>> = const { RefCell::new(None) });

impl El {
    fn gesture(self, f: impl FnOnce(&mut Gestures)) -> El {
        self.ext(|e| f(e.gestures.get_or_insert_default()))
    }
    /// Follows the pointer from a press on, once it has moved a little along `axis`. The innermost
    /// element that wants the direction gets it.
    pub fn on_drag(self, axis: Axis, f: impl Fn(&Drag) + 'static) -> El {
        self.gesture(|g| g.drags.push((axis, Rc::new(f))))
    }
    /// Pressed for half a second without moving.
    pub fn on_long_press(self, f: impl Fn(&PointerEvent) + 'static) -> El {
        self.gesture(|g| g.long = Some(Rc::new(f)))
    }
    /// The second click in a short time at the same place.
    pub fn on_double_click(self, f: impl Fn(&PointerEvent) + 'static) -> El {
        self.gesture(|g| g.double = Some(Rc::new(f)))
    }
    /// The right mouse button, or two fingers on a touchpad.
    pub fn on_right_click(self, f: impl Fn(&PointerEvent) + 'static) -> El {
        self.gesture(|g| g.second = Some(Rc::new(f)))
    }
    /// Two fingers on a touchpad, or a drag with the mouse. For cards to flick away and rows with
    /// actions behind them; scrolling in the other direction goes on as always.
    pub fn on_swipe(self, axis: Axis, f: impl Fn(&Drag) + 'static) -> El {
        let f: OnDrag = Rc::new(f);
        self.props(|p| p.wants_scroll = [axis != Axis::Y, axis != Axis::X]).gesture(|g| {
            g.drags.push((axis, f.clone()));
            g.swipe = Some((axis, f));
        })
    }
    /// The wheel and the touchpad over this element, in logical pixels, when nothing inside can scroll that
    /// way. Return true if it was used.
    pub fn on_scroll(self, f: impl Fn(f32, f32) -> bool + 'static) -> El {
        self.props(|p| p.wants_scroll = [true; 2]).gesture(|g| g.scroll = Some(Rc::new(f)))
    }
    /// Two fingers moving apart, or Ctrl and the wheel: called with the relative change.
    pub fn on_pinch(self, f: impl Fn(f32) + 'static) -> El {
        self.props(|p| p.wants_pinch = true).on_event(move |e| match e {
            Event::Pinch(z) => {
                f(*z);
                true
            }
            _ => false,
        })
    }
    /// Dragging the content scrolls it, as on a map. It glides on when let go.
    pub fn pan(self) -> El {
        self.on_drag(Axis::Both, move |d| if d.phase == Phase::Start {
            ui(|u| if let Some((l, _)) = &u.n(self.0).layer {
                let op = Op::Grab(*l);
                u.ops.push(op);
            })
        })
    }
    /// Inside something that can be dragged or reordered: only presses on a handle start that.
    pub fn drag_handle(self) -> El {
        self.gesture(|g| g.handle = true).cursor(Cursor::Grab)
    }

    /// Can be dragged onto elements with a `drop_target` for the same type. `preview` builds what flies
    /// along; it starts exactly on top of this element, or beside the pointer if it is lower, and flies back if nobody takes it.
    /// The signal is true while it is being dragged.
    pub fn drag_source<T: 'static>(self, what: impl Fn() -> T + 'static, preview: impl Fn() -> El + 'static) -> Signal<bool> {
        let dragging = signal(false);
        self.on_drag(Axis::Both, move |d| match d.phase {
            Phase::Start => {
                let Some(win) = self.window() else { return };
                let Some(host) = host(win) else { return };
                let b = self.bounds();
                let (el, scope) = scope(|| {
                    let el = preview().pin(Some(b.x), Some(b.y), None, None);
                    // A label for a large thing: it should neither be far from the pointer nor hide what is under it.
                    let (size, (x, y)) = (el.measured(), d.from);
                    effect(move || if (1.0..b.h - 1.0).contains(&size.get().1) {
                        el.pin(Some(x + 10.0), Some(y + 12.0), None, None);
                    });
                    el
                });
                el.no_pointer().spring(Spring::SMOOTH).z(1);
                ui(|u| if u.n(el.0).st.w.is_auto() {
                    u.nodes[el.0 as usize].st.w = PLen::px(b.w);
                });
                host.child(el);
                follow(el, Axis::Both, d.from);
                let cargo = Cargo { source: self.0, what: Rc::new(what()), preview: el.0, win, dragging, over: None, scope };
                CARGO.with(|c| *c.borrow_mut() = Some(cargo));
                dragging.set(true);
                show_cursor(win, Cursor::Grabbing);
            }
            Phase::Move => cargo_moved(d),
            Phase::End | Phase::Cancel => cargo_dropped(d),
        });
        dragging
    }
    /// Takes what is dropped here, if it is a `T`. The signal is true while one hovers over it.
    pub fn drop_target<T: 'static>(self, f: impl Fn(&T, &PointerEvent) + 'static) -> Signal<bool> {
        let over = signal(false);
        let drop: Rc<dyn Fn(&dyn Any, &PointerEvent)> = Rc::new(move |v, p| if let Some(v) = v.downcast_ref() {
            f(v, p)
        });
        self.gesture(|g| g.target = Some(Target { kind: TypeId::of::<T>(), over, drop }));
        over
    }

    /// Lets the elements made by `each` be put in another order by dragging. They glide out of the way,
    /// and `moved(from, to)` is called when one is let go somewhere else: move the item in your list.
    /// Works for rows, columns, wrapped rows and grids.
    pub fn reorder(self, moved: impl Fn(usize, usize) + 'static) -> El {
        let state: Rc<RefCell<Option<Reorder>>> = Rc::default();
        let landing: Landing = Rc::default();
        self.on_drag(Axis::Both, move |d| {
            let mut s = state.borrow_mut();
            // The app put other elements into the list meanwhile: the places are no longer those of its items.
            let changed = s.as_ref().is_some_and(|r| !r.still_in(self));
            match d.phase {
                Phase::Start => {
                    land(&landing);
                    *s = Reorder::begin(self, d);
                }
                Phase::Move if !changed => if let Some(r) = &mut *s {
                    r.drag(self, d);
                },
                _ => {
                    let Some(r) = s.take() else { return };
                    drop(s);
                    r.end(self, &landing);
                    if d.phase == Phase::End && !changed && r.to != r.from {
                        moved(r.from, r.to);
                    }
                }
            }
        })
    }
}

/// Lets a layer slide sideways with the pointer, but no further than from `room.0` to `room.1`, counted from its place
/// in the layout. The render thread does that, so it never waits for the app.
pub(crate) fn slide_along(el: El, from: (f32, f32), room: (f32, f32)) {
    follow(el, Axis::X, from);
    let s = ui(|u| u.scale_of(el.0)).unwrap_or(1.0);
    el.props(|p| p.follow_room = Some([room.0 * s, room.1 * s]));
}
pub(crate) fn let_go(el: El) {
    el.props(|p| (p.follow, p.follow_room) = (None, None));
}

/// Lets a layer move with the pointer from now on. `from` is where the pointer was when it got hold of it.
fn follow(el: El, axis: Axis, from: (f32, f32)) {
    ui(|u| {
        let s = u.window_of(el.0).map_or(1.0, |w| w.scale);
        u.ensure_layer(el.0);
        u.nodes[el.0 as usize].layer.as_mut().unwrap().1.follow = Some(([from.0 * s, from.1 * s], [axis != Axis::Y, axis != Axis::X]));
        u.mark_props(el.0);
    });
}
fn show_cursor(win: WindowId, c: Cursor) {
    ui(|u| u.show_cursor(win, c));
}

// ---- Drag and drop ----

fn cargo_moved(d: &Drag) {
    let Some((win, kind, old)) = CARGO.with(|c| c.borrow().as_ref().map(|c| (c.win, (*c.what).type_id(), c.over.as_ref().map(|o| (o.0, o.1.clone()))))) else { return };
    let new = ui(|u| {
        u.scroll_at_edges(win, d.at);
        let mut id = u.windows.iter().find(|w| w.id == win).and_then(|w| u.hit(w.root, d.at.0, d.at.1))?;
        while id != NONE {
            if let Some(t) = u.n(id).ext.as_ref().and_then(|e| e.gestures.as_ref()?.target.as_ref()).filter(|t| t.kind == kind) {
                return Some((id, t.clone()));
            }
            id = u.n(id).parent;
        }
        None
    });
    if new.as_ref().map(|n| n.0) == old.as_ref().map(|o| o.0) {
        return;
    }
    if let Some((_, t)) = old {
        t.over.set(false);
    }
    if let Some((_, t)) = &new {
        t.over.set(true);
    }
    CARGO.with(|c| if let Some(c) = &mut *c.borrow_mut() {
        c.over = new;
    });
}

fn cargo_dropped(d: &Drag) {
    let Some(c) = CARGO.with(|c| c.borrow_mut().take()) else { return };
    ui(|u| u.scroll_at_edges(c.win, (f32::MIN, f32::MIN)));
    c.dragging.set(false);
    let p = El(c.preview);
    let taken = c.over.filter(|(_, t)| t.over.alive());
    if let Some((_, t)) = &taken {
        t.over.set(false);
    }
    match taken.filter(|_| d.phase == Phase::End) {
        Some((id, t)) => {
            // Fades where it was dropped.
            p.exit(Motion::FADE.scale(0.9));
            dismiss(ui(|u| u.n(p.0).parent), &[p.0]);
            let (x, y) = El(id).local(d.at.0, d.at.1);
            (t.drop)(&*c.what, &PointerEvent { x, y, wx: d.at.0, wy: d.at.1, button: PointerButton::Left, clicks: 1, mods: d.mods });
        }
        None => {
            // Flies back, and is gone when it got there.
            p.props(|p| p.follow = None);
            let scope = c.scope;
            after(Duration::from_secs_f32(Spring::SMOOTH.seconds()), move || {
                let _scope = scope;
                let parent = ui(|u| if u.n(p.0).live { u.n(p.0).parent } else { NONE });
                if parent != NONE {
                    dismiss(parent, &[p.0]);
                }
            });
        }
    }
}

// ---- Reordering ----

/// What was let go stays on top until it has arrived. Then it gets its own place in the stack back.
type Landing = Rc<Cell<Option<(Timer, El, i16)>>>;
fn land(l: &Landing) {
    let Some((timer, el, z)) = l.take() else { return };
    timer.stop();
    ui(|u| if u.n(el.0).live && u.n(el.0).st.z == ON_TOP {
        u.nodes[el.0 as usize].st.z = z;
        let p = u.n(el.0).parent;
        u.mark_structure(p);
    });
}
const ON_TOP: i16 = 100;

struct Reorder {
    el: El,
    from: usize,
    to: usize,
    axis: Axis,
    kids: Vec<(NodeId, Rect)>,
    /// From the pointer to the middle of the element.
    grip: (f32, f32),
    z: i16,
}

/// The same spring for what glides because of the layout and what is pushed aside, so one takes over
/// from the other without a jerk.
const ASIDE: Spring = Spring { response: 0.28, damping: 0.9 };

impl Reorder {
    fn begin(list: El, d: &Drag) -> Option<Reorder> {
        ui(|u| {
            let kids: Vec<(NodeId, Rect)> = u.n(list.0).children.iter().filter(|c| u.n(**c).st.in_flow()).map(|c| (*c, u.n(*c).rect)).collect();
            let at = u.from_window(list.0, d.from.0, d.from.1);
            let at = u.content_point(list.0, at);
            let from = kids.iter().position(|(_, r)| at.0 >= r.x && at.1 >= r.y && at.0 < r.x + r.w && at.1 < r.y + r.h)?;
            let (id, r) = kids[from];
            let st = u.n(list.0).st;
            let axis = if st.wrap || u.is_grid(list.0) { Axis::Both } else if st.row { Axis::X } else { Axis::Y };
            for (k, _) in &kids {
                u.ensure_layer(*k);
                let p = &mut u.nodes[*k as usize].layer.as_mut().unwrap().1;
                (p.spring, p.glide) = (Some(ASIDE), Some(ASIDE));
                u.mark_props(*k);
            }
            let s = u.window_of(list.0)?.scale;
            let n = &mut u.nodes[id as usize];
            let z = std::mem::replace(&mut n.st.z, ON_TOP);
            let p = &mut n.layer.as_mut().unwrap().1;
            p.follow = Some(([d.from.0 * s, d.from.1 * s], [axis != Axis::Y, axis != Axis::X]));
            p.scale *= 1.02;
            u.mark_structure(list.0);
            let w = u.window_of(list.0)?.id;
            u.show_cursor(w, Cursor::Grabbing);
            Some(Reorder { el: El(id), from, to: from, axis, grip: (r.x + r.w / 2.0 - at.0, r.y + r.h / 2.0 - at.1), kids, z })
        })
    }

    fn drag(&mut self, list: El, d: &Drag) {
        ui(|u| {
            if let Some(w) = u.window_of(list.0).map(|w| w.id) {
                u.scroll_at_edges(w, d.at);
            }
            let at = u.from_window(list.0, d.at.0, d.at.1);
            let at = u.content_point(list.0, at);
            let mid = [at.0 + self.grip.0, at.1 + self.grip.1];
            let own = self.kids[self.from].1;
            let to = match self.axis {
                Axis::Both => {
                    // The nearest place.
                    let far = |r: &Rect| (r.x + r.w / 2.0 - mid[0]).hypot(r.y + r.h / 2.0 - mid[1]);
                    (0..self.kids.len()).min_by(|a, b| far(&self.kids[*a].1).total_cmp(&far(&self.kids[*b].1))).unwrap_or(self.from)
                }
                // Past the middle of a neighbour, with its near edge.
                a => {
                    let (m, half) = if a == Axis::X { (mid[0], own.w / 2.0) } else { (mid[1], own.h / 2.0) };
                    let c = |r: &Rect| if a == Axis::X { r.x + r.w / 2.0 } else { r.y + r.h / 2.0 };
                    let before = self.kids[..self.from].iter().filter(|k| c(&k.1) < m - half).count();
                    before + self.kids[self.from + 1..].iter().filter(|k| c(&k.1) < m + half).count()
                }
            };
            if to == self.to {
                return;
            }
            self.to = to;
            for i in (0..self.kids.len()).filter(|i| *i != self.from) {
                let off = self.aside(i);
                let (id, p) = (self.kids[i].0, u.nodes[self.kids[i].0 as usize].layer.as_mut().map(|l| &mut l.1));
                if let Some(p) = p.filter(|p| (p.dx, p.dy) != off) {
                    (p.dx, p.dy) = off;
                    u.mark_props(id);
                }
            }
        });
    }

    /// How far another element moves to make room.
    fn aside(&self, i: usize) -> (f32, f32) {
        let slot = if self.from < i && i <= self.to { i - 1 } else if self.to <= i && i < self.from { i + 1 } else { return (0.0, 0.0) };
        let (own, at) = (self.kids[self.from].1, self.kids[i].1);
        match self.axis {
            Axis::Both => (self.kids[slot].1.x - at.x, self.kids[slot].1.y - at.y),
            a => {
                // As much as the dragged one took, with one gap.
                let next = self.kids.get(self.from + 1).or(self.from.checked_sub(1).and_then(|p| self.kids.get(p))).map_or(own, |k| k.1);
                let sign = if slot < i { -1.0 } else { 1.0 };
                if a == Axis::X {
                    let gap = if next.x > own.x { next.x - own.x - own.w } else { own.x - next.x - next.w };
                    ((own.w + gap) * sign, 0.0)
                } else {
                    let gap = if next.y > own.y { next.y - own.y - own.h } else { own.y - next.y - next.h };
                    (0.0, (own.h + gap) * sign)
                }
            }
        }
    }

    fn still_in(&self, list: El) -> bool {
        ui(|u| u.n(list.0).children.iter().filter(|c| u.n(**c).st.in_flow()).eq(self.kids.iter().map(|k| &k.0)))
    }

    fn end(&self, list: El, landing: &Landing) {
        ui(|u| {
            if let Some(w) = u.window_of(list.0).map(|w| w.id) {
                u.scroll_at_edges(w, (f32::MIN, f32::MIN));
            }
            // Not those that went away meanwhile.
            let there = u.n(list.0).children.clone();
            for (id, _) in self.kids.iter().filter(|k| there.contains(&k.0)) {
                if let Some((_, p)) = &mut u.nodes[*id as usize].layer {
                    (p.dx, p.dy) = (0.0, 0.0);
                    u.mark_props(*id);
                }
            }
            if let Some((_, p)) = u.nodes[self.el.0 as usize].layer.as_mut().filter(|(_, p)| p.follow.is_some()) {
                p.follow = None;
                p.scale /= 1.02;
            }
        });
        let l = landing.clone();
        let timer = after(Duration::from_secs_f32(ASIDE.seconds()), move || land(&l));
        landing.set(Some((timer, self.el, self.z)));
    }
}

// ---- Panes ----

/// Two panes with a border between them that can be moved. `size` is the width of the first one; `least`
/// says how narrow each may get. A double click on the border goes back to the size at the start.
#[cfg_attr(feature = "dev", track_caller)]
pub fn split(first: El, second: El, size: Signal<f32>, least: (f32, f32)) -> El {
    panes(row(), first, second, size, least, plain)
}
/// The same, one above the other.
#[cfg_attr(feature = "dev", track_caller)]
pub fn split_down(first: El, second: El, size: Signal<f32>, least: (f32, f32)) -> El {
    panes(col(), first, second, size, least, plain)
}
fn plain(hot: bool) -> Color {
    rgb(0x7F8694).a(if hot { 0.9 } else { 0.22 })
}

/// `ink` is the colour of the border, which is hot under the pointer and while it is moved.
pub(crate) fn panes(outer: El, first: El, second: El, size: Signal<f32>, least: (f32, f32), ink: impl Fn(bool) -> Color + 'static) -> El {
    let across = ui(|u| u.n(outer.0).st.row);
    let (start, at) = (size.peek(), Rc::new(Cell::new(0.0)));
    let limit = move |v: f32| {
        let b = outer.bounds();
        let all = if across { b.w } else { b.h };
        v.min(all - least.1 - 1.0).max(least.0)
    };
    // Easier to hit than to see.
    let grip = col().cursor(if across { Cursor::ResizeH } else { Cursor::ResizeV }).focusable().role(Role::Slider).label("Border between two panes");
    let room = outer.measured();
    grip.number(move || {
        let all = if across { room.get().0 } else { room.get().1 };
        (size.get() as f64, least.0 as f64, (all - least.1 - 1.0).max(least.0) as f64)
    }).on_assist(move |a| {
        if let Assist::SetNumber(n) = a { size.set(limit(*n as f32)) }
        matches!(a, Assist::SetNumber(_))
    });
    let grip = if across { grip.pin(Some(-4.0), Some(0.0), Some(-4.0), Some(0.0)) } else { grip.pin(Some(0.0), Some(-4.0), Some(0.0), Some(-4.0)) };
    let (hot, held, a) = (grip.hovered(), signal(false), at.clone());
    let border = col().z(1).child(grip).bg(move || ink(held.get() || hot.get()));
    let border = if across { border.w(1.0) } else { border.h(1.0) };
    grip.on_drag(if across { Axis::X } else { Axis::Y }, move |d| {
        match d.phase {
            Phase::Start => {
                a.set(limit(size.peek()));
                held.set(true);
            }
            Phase::End => held.set(false),
            Phase::Cancel => {
                held.set(false);
                size.set(a.get());
            }
            Phase::Move => size.set(limit(a.get() + if across { d.dx } else { d.dy }).round()),
        }
    }).on_double_click(move |_| size.set(start)).on_key(move |k| {
        let by = match k.key {
            Key::Left if across => -16.0,
            Key::Right if across => 16.0,
            Key::Up if !across => -16.0,
            Key::Down if !across => 16.0,
            _ => return false,
        };
        if k.down {
            size.set(limit(limit(size.peek()) + by));
        }
        true
    });
    // Without room for both, each gives in, or the second would stick out.
    let least = memo(move || {
        let (all, both) = (if across { room.get().0 } else { room.get().1 }, least.0 + least.1 + 1.0);
        let k = if all > 0.0 && all < both { all / both } else { 1.0 };
        (least.0 * k, least.1 * k)
    });
    effect(move || {
        let (v, least) = (size.get(), least.get());
        first.style(|s| {
            let (own, min) = if across { (&mut s.w, &mut s.min[0]) } else { (&mut s.h, &mut s.min[1]) };
            (*own, *min, s.has_shrink, s.shrink) = (PLen::px(v), PLen::px(least.0), true, 1.0);
        });
    });
    second.grow();
    effect(move || {
        let v = least.get().1;
        second.style(|s| s.min[!across as usize] = PLen::px(v));
    });
    outer.children([first, border, second])
}

// ---- Following the pointer ----

impl Press {
    /// Elements are gone, and with them what their handlers use.
    pub fn forget(&mut self, gone: impl Fn(NodeId) -> bool) {
        self.who.retain(|w| !gone(*w));
        self.done |= gone(self.active) && !CARGO.with(|c| c.borrow().as_ref().is_some_and(|c| c.source == self.active));
    }
    fn drag(&self, phase: Phase, at: (f32, f32), mods: Mods) -> Drag {
        // Speed over the last moments, not the last step.
        let (vx, vy) = match (self.trail.first(), self.trail.last()) {
            (Some(a), Some(b)) if now().duration_since(b.0) < Duration::from_millis(50) => {
                let t = b.0.duration_since(a.0).as_secs_f32().max(0.008);
                ((b.1 - a.1) / t, (b.2 - a.2) / t)
            }
            _ => (0.0, 0.0),
        };
        Drag { phase, from: self.from, at, dx: at.0 - self.from.0, dy: at.1 - self.from.1, vx, vy, mods }
    }
}

/// A button went down and `held` took it. Remembers who would like to make more of it.
pub(super) fn pressed(win: WindowId, path: &[NodeId], held: Option<NodeId>, button: PointerButton, e: impl Fn(NodeId) -> PointerEvent) {
    // Whoever took the press keeps it from everything around it.
    let inner = held.and_then(|h| path.iter().position(|p| *p == h)).unwrap_or(0);
    let (who, second) = ui(|u| {
        let has = |f: &dyn Fn(&Gestures) -> bool| path[inner.min(path.len())..].iter().rev().copied().filter(|i| u.n(*i).ext.as_ref().and_then(|e| e.gestures.as_ref()).is_some_and(|g| f(g))).collect::<Vec<_>>();
        let handle = has(&|g| g.handle).into_iter().next();
        let who = has(&|g| !g.drags.is_empty() || g.long.is_some());
        let who = who.into_iter().filter(|w| handle.is_some_and(|h| u.inside(h, *w)) || !u.wants_handle(*w, path)).collect::<Vec<_>>();
        let second = has(&|g| g.second.is_some()).first().map(|i| (*i, u.n(*i).ext.as_ref().unwrap().gestures.as_ref().unwrap().second.clone().unwrap()));
        (who, second)
    });
    match button {
        PointerButton::Right => {
            if let Some((id, f)) = second {
                f(&e(id));
            }
        }
        PointerButton::Left if !who.is_empty() => {
            let from = ui(|u| u.win(win).and_then(|w| w.input.at)).unwrap_or_default();
            let hold = who.iter().find_map(|w| Some((*w, ui(|u| u.n(*w).ext.as_ref()?.gestures.as_ref()?.long.clone())?)));
            let long = hold.map(|(id, f)| {
                let e = e(id);
                after(LONG, move || {
                    let mine = ui(|u| u.win(win).and_then(|w| w.input.press.as_mut()).is_some_and(|p| p.active == NONE && p.who.contains(&id) && !std::mem::replace(&mut p.done, true)));
                    if mine {
                        take_over(win, id);
                        f(&e);
                    }
                })
            });
            let p = Press { from, who, active: NONE, run: None, long, done: false, trail: vec![(now(), from.0, from.1)] };
            let old = ui(|u| u.win(win).and_then(|w| w.input.press.replace(p)));
            // Its release got lost.
            if let Some(t) = old.and_then(|p| p.long) {
                t.stop();
            }
        }
        _ => {}
    }
}

/// Whoever had the press loses it to `id`.
fn take_over(win: WindowId, id: NodeId) {
    let (held, calls) = ui(|u| {
        let Some(w) = u.win(win) else { return (None, vec![]) };
        let (held, pressed) = (w.input.held.replace(id), w.input.pressed.take());
        (held, pressed.map_or(vec![], |p| u.press_calls(p, false)))
    });
    call(calls);
    if let Some(h) = held.filter(|h| *h != id) {
        deliver(h, &Event::Cancel);
    }
}

/// The pointer moved. Returns true while it belongs to a gesture.
pub(super) fn moved(win: WindowId, mods: Mods) -> bool {
    let found = ui(|u| {
        let w = u.win(win)?;
        let at = w.input.at?;
        let p = w.input.press.as_mut()?;
        if p.done {
            return Some(None);
        }
        let t = now();
        p.trail.push((t, at.0, at.1));
        p.trail.retain(|s| t.duration_since(s.0) < Duration::from_millis(80));
        if p.active != NONE {
            return Some(Some((p.drag(Phase::Move, at, mods), p.run.clone()?, NONE)));
        }
        let (dx, dy) = (at.0 - p.from.0, at.1 - p.from.1);
        if dx.hypot(dy) < SLOP {
            return None;
        }
        // It moved: no long press any more.
        let (d, long, who) = (p.drag(Phase::Start, at, mods), p.long.take(), p.who.clone());
        if let Some(t) = long {
            t.stop();
        }
        let fits = |a: Axis| match a {
            Axis::X => dx.abs() >= dy.abs(),
            Axis::Y => dy.abs() >= dx.abs(),
            Axis::Both => true,
        };
        let (id, run) = who.iter().find_map(|i| {
            let g = u.n(*i).ext.as_ref()?.gestures.as_ref()?;
            Some((*i, g.drags.iter().find(|d| fits(d.0))?.1.clone()))
        })?;
        let p = u.win(win)?.input.press.as_mut()?;
        (p.active, p.run) = (id, Some(run.clone()));
        Some(Some((d, run, id)))
    });
    match found {
        None => false,
        Some(None) => true,
        Some(Some((d, run, new))) => {
            if new != NONE {
                take_over(win, new);
                run(&d);
                run(&Drag { phase: Phase::Move, ..d });
            } else {
                run(&d);
            }
            true
        }
    }
}

pub(super) fn running(win: WindowId) -> bool {
    ui(|u| u.win(win).is_some_and(|w| w.input.press.as_ref().is_some_and(|p| p.active != NONE)))
}

/// The button was released or the press is called off. Returns true if it was a gesture.
pub(super) fn finish(win: WindowId, phase: Phase) -> bool {
    let Some((p, at, mods)) = ui(|u| {
        let i = &mut u.win(win)?.input;
        let p = i.press.take()?;
        let (at, mods) = (i.at.unwrap_or(p.from), i.mods);
        if p.active != NONE || p.done {
            (i.held, i.pressed) = (None, None);
        }
        Some((p, at, mods))
    }) else {
        return false;
    };
    if let Some(t) = p.long {
        t.stop();
    }
    let Some(run) = &p.run else { return p.done };
    if p.done {
        ui(|u| u.scroll_at_edges(win, (f32::MIN, f32::MIN)));
    } else {
        run(&p.drag(phase, at, mods));
    }
    ui(|u| if let Some(w) = u.win(win) {
        w.input.path.clear(); // so the cursor is chosen again
    });
    true
}

/// Something scrolled, so the pointer is over something else although it did not move.
pub(super) fn scrolled_under(win: WindowId) {
    if running(win) {
        moved(win, ui(|u| u.win(win).map(|w| w.input.mods)).unwrap_or_default());
    }
}

pub(super) fn double_clicked(path: &[NodeId], e: impl Fn(NodeId) -> PointerEvent) {
    let f = ui(|u| path.iter().rev().find_map(|i| Some((*i, u.n(*i).ext.as_ref()?.gestures.as_ref()?.double.clone()?))));
    if let Some((id, f)) = f {
        f(&e(id));
    }
}

/// Wheel and touchpad movement that scrolls nothing.
pub(super) fn wheeled(win: WindowId, by: Option<(f32, f32)>, finger: bool) {
    if let Some((dx, dy)) = by {
        let path = ui(|u| u.win(win).map(|w| w.input.path.clone())).unwrap_or_default();
        let swiping = ui(|u| u.win(win).is_some_and(|w| w.input.swipe.is_some()));
        if !swiping {
            for id in path.iter().rev() {
                let f = ui(|u| u.n(*id).ext.as_ref().and_then(|e| e.gestures.as_ref()?.scroll.clone()));
                if f.is_some_and(|f| f(dx, dy)) {
                    return;
                }
            }
        }
        if !finger {
            return;
        }
        let found = ui(|u| {
            let fresh = || {
                let sideways = dx.abs() > dy.abs();
                path.iter().rev().find_map(|i| {
                    let (axis, f) = u.n(*i).ext.as_ref()?.gestures.as_ref()?.swipe.clone()?;
                    matches!((axis, sideways), (Axis::Both, _) | (Axis::X, true) | (Axis::Y, false)).then_some((*i, f))
                })
            };
            let new = if swiping { None } else { fresh() };
            let w = u.win(win)?;
            let (at, mods) = (w.input.at.unwrap_or_default(), w.input.mods);
            let start = new.is_some();
            if let Some((id, f)) = new {
                w.input.swipe = Some(Press { from: at, who: vec![], active: id, run: Some(f), long: None, done: false, trail: vec![(now(), at.0, at.1)] });
            }
            let p = w.input.swipe.as_mut().filter(|p| !p.done)?;
            // Fingers push the content: the other way round than a wheel.
            let last = p.trail.last().map_or(p.from, |l| (l.1, l.2));
            let to = (last.0 - dx, last.1 - dy);
            p.trail.push((now(), to.0, to.1));
            if p.trail.len() > 8 {
                p.trail.remove(0);
            }
            Some((p.drag(Phase::Move, to, mods), p.run.clone()?, start))
        });
        if let Some((d, f, start)) = found {
            if start {
                f(&Drag { phase: Phase::Start, ..d });
            }
            f(&d);
        }
    } else if let Some((p, mods)) = ui(|u| {
        let i = &mut u.win(win)?.input;
        Some((i.swipe.take()?, i.mods))
    }) {
        let to = p.trail.last().map_or(p.from, |l| (l.1, l.2));
        if let Some(f) = p.run.as_ref().filter(|_| !p.done) {
            f(&p.drag(Phase::End, to, mods));
        }
    }
}

impl Ui {
    /// Has handles inside, and the press was not on one.
    fn wants_handle(&self, id: NodeId, path: &[NodeId]) -> bool {
        // For a list of things the thing that was pressed matters, not the others.
        let within = path.iter().position(|p| *p == id).and_then(|i| path.get(i + 1)).copied().unwrap_or(id);
        let mut todo = vec![within];
        while let Some(i) = todo.pop() {
            let n = self.n(i);
            if n.ext.as_ref().and_then(|e| e.gestures.as_ref()).is_some_and(|g| g.handle) {
                return true;
            }
            todo.extend(&n.children);
        }
        false
    }
    /// A point seen from the element's corner, in what scrolls inside it.
    fn content_point(&self, id: NodeId, (x, y): (f32, f32)) -> (f32, f32) {
        let ([ox, oy], k) = self.content_shift(id);
        ((x - ox) / k, (y - oy) / k)
    }
    /// Things dragged to the edge of a scrolling area move it.
    fn scroll_at_edges(&mut self, win: WindowId, (x, y): (f32, f32)) {
        const EDGE: f32 = 44.0;
        let mut found = None;
        let Some((root, scale)) = self.win(win).map(|w| (w.root, w.scale)) else { return };
        let mut id = self.hit(root, x, y).unwrap_or(NONE);
        while id != NONE && found.is_none() {
            let axes = self.scrolls(id);
            if axes != [false; 2] {
                let (b, size, e) = (self.bounds(id), self.scroll_size(id), self.n(id).ext.as_ref().unwrap());
                let push = |p: f32, from: f32, len: f32, at: f64, all: f64| {
                    let (a, b) = (EDGE - (p - from), EDGE - (from + len - p));
                    if a > 0.0 && at > 0.0 { -a } else if b > 0.0 && at + (len as f64) < all { b } else { 0.0 }
                };
                let v = [
                    if axes[0] { push(x, b.x, b.w, e.exact[0], size.0) } else { 0.0 },
                    if axes[1] { push(y, b.y, b.h, e.exact[1], size.1) } else { 0.0 },
                ];
                if v != [0.0; 2] {
                    found = Some((id, v.map(|v| v.signum() * (v.abs().min(EDGE) / EDGE).powi(2) * 1400.0 * scale)));
                }
            }
            id = self.n(id).parent;
        }
        let layer = |u: &Ui, id: NodeId| u.nodes[id as usize].layer.as_ref().map(|l| l.0);
        if let Some(old) = self.drifting.filter(|o| found.is_none_or(|f| f.0 != *o) && self.n(*o).live) {
            if let Some(l) = layer(self, old) {
                self.ops.push(Op::Drift(l, [0.0; 2]));
            }
        }
        self.drifting = found.map(|f| f.0);
        if let Some((id, v)) = found {
            if let Some(l) = layer(self, id) {
                self.ops.push(Op::Drift(l, v));
            }
        }
    }
}

#[cfg(test)]
#[path = "gesture_tests.rs"]
mod tests;
