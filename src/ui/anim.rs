//! Coming, going and moving. The app says what an element looks like before it is there and after it is
//! gone, and that its place may change smoothly; the render thread does the rest.
//!
//! An element with an exit stays in the tree until that has been played: still painted, but without a
//! place in the layout, and nothing can reach it any more.

use super::*;
use crate::{
    motion::{Keys, Motion},
    reactive::{Scope, scope},
    task::after,
};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
    time::Duration,
};

/// An element on its way out.
pub(crate) struct Leave {
    /// Tells this departure from later ones.
    ticket: u32,
    /// Offset, scale, rotation and opacity to go back to if it returns.
    before: [f32; 5],
}

/// Turns movement off for people who asked their system for less of it: things then appear, fade and
/// change place at once. Also on with `HAYAI_REDUCED_MOTION=1`.
pub fn set_reduced_motion(on: bool) {
    ui(|u| {
        if std::mem::replace(&mut u.calm, on) != on {
            u.ops.push(Op::ReduceMotion(on));
        }
    });
}
/// Whether the user does not want things to fly around.
pub fn reduced_motion() -> bool {
    ui(|u| u.calm)
}

impl El {
    /// When the layout gives the element another place or size, it glides there. Its content is not
    /// painted again on the way; its own box grows along.
    pub fn glide(self, s: Spring) -> El {
        self.props(|p| p.glide = Some(s))
    }
    /// Glides because of what changes right now, such as a sidebar that opens, and not because of what changes later,
    /// such as the same sidebar while its border is dragged. Elements that always `glide` go on doing that.
    pub fn glide_once(self, s: Spring) -> El {
        let id = self.0;
        ui(|u| {
            if u.n(id).layer.is_none() && u.n(id).spot.epoch != 0 && let Some((window, scale)) = u.window_of(id).map(|w| (w.id, w.scale)) {
                // The render thread has to hear where it was before.
                u.ensure_layer(id);
                let (l, before) = u.layer_props(id, window, scale);
                u.ops.push(Op::Props(l, before));
            }
            u.ensure_layer(id);
            let l = &mut u.nodes[id as usize].layer.as_mut().unwrap().1;
            if l.glide.is_none() {
                l.glide = Some(s);
                u.mark_props(id);
            }
        });
        after(Duration::from_secs_f32(s.seconds()), move || ui(|u| {
            if u.n(id).live && let Some(l) = &mut u.nodes[id as usize].layer {
                l.1.glide = l.1.glide.filter(|g| *g != s);
                u.mark_props(id);
            }
        }));
        self
    }
    /// How it looks at the moment it appears; from there it goes to its normal look.
    pub fn enter(self, m: Motion) -> El {
        self.props(|p| p.enter = Some(m))
    }
    /// How it looks when it is gone. It stays on screen until it got there.
    pub fn exit(self, m: Motion) -> El {
        self.layer().ext(|e| e.exit = Some(m))
    }
    /// Comes and goes the same way. What is there when its window opens has not come from anywhere: only `enter` is played then.
    pub fn transition(self, m: Motion) -> El {
        let el = self.exit(Motion { delay: 0.0, ..m });
        let win = crate::app::this_window();
        if ui(|u| u.win(win).is_some_and(|w| w.told > 0)) { el.enter(m) } else { el.ext(|e| e.enter_later = Some(Box::new(m))) }
    }
    /// Two elements with the same name are the same thing in two places: when one goes away and the
    /// other appears, it flies from here to there. Names must be unique among what is visible.
    pub fn shared(self, name: impl Hash) -> El {
        let mut h = rustc_hash::FxHasher::default();
        name.hash(&mut h);
        self.props(|p| p.shared = h.finish() | 1)
    }
    /// Runs keyframes once (or as often as they say) on top of the element's normal look.
    pub fn play(self, k: Keys) -> El {
        self.playing(Some(Arc::new(k)))
    }
    /// Ends what `play` began. The element goes back to its normal look.
    pub fn stop_playing(self) -> El {
        self.playing(None)
    }
    fn playing(self, k: Option<Arc<Keys>>) -> El {
        self.layer();
        ui(|u| {
            let l = u.n(self.0).layer.as_ref().unwrap().0;
            u.ops.push(Op::Play(l, k));
        });
        self
    }

    /// Hidden elements take no space. With an `exit`, the element disappears when that has been played.
    pub fn visible<M>(self, v: impl Prop<bool, M>) -> El {
        v.bind(move |v| if v { self.show_again() } else { self.hide() });
        self
    }
    fn hide(self) {
        let leave = ui(|u| {
            if u.n(self.0).st.hidden || u.n(self.0).st.leaving {
                return None;
            }
            let l = u.leave(self.0);
            if l.is_none() {
                self.style_in(u, |s| s.hidden = true);
            }
            l
        });
        if let Some((ticket, d)) = leave {
            after(d, move || {
                ui(|u| if u.left(self.0, ticket) {
                    u.stay(self.0);
                    self.style_in(u, |s| s.hidden = true);
                })
            });
        }
    }
    fn show_again(self) {
        ui(|u| {
            if u.n(self.0).st.leaving {
                u.stay(self.0);
            } else if u.n(self.0).st.hidden {
                self.style_in(u, |s| s.hidden = false);
                u.appear(self.0);
            }
        });
    }

    /// One element per item, in their order. When the items change, elements stay with their item: they
    /// keep their state and move along. `build` gets a signal that follows the item.
    ///
    /// Give the elements `.glide(..)`, `.enter(..)` and `.exit(..)` to see where things go. For very long
    /// lists use `list`, which only builds what is in view.
    pub fn each<T: PartialEq + 'static, K: Hash + Eq + Clone + 'static, M>(
        self, items: impl Prop<Vec<T>, M>, key: impl Fn(&T) -> K + 'static, build: impl Fn(Signal<T>) -> El + 'static,
    ) -> El {
        // Marks the place among the other children.
        let mark = new_node(|n| n.st.hidden = true);
        self.child(mark);
        let mut have: Vec<(K, Item<T>)> = vec![];
        items.bind(move |items| {
            let order: Vec<NodeId> = have.iter().map(|h| h.1.el.0).collect();
            let mut old: FxHashMap<K, Item<T>> = Default::default();
            // The same key twice: the later one is not found again.
            let mut gone: Vec<Item<T>> = have.drain(..).filter_map(|(k, i)| old.insert(k, i)).collect();
            for t in items {
                let k = key(&t);
                let item = match old.remove(&k) {
                    Some(i) => {
                        i.value.set(t);
                        i
                    }
                    None => {
                        let ((el, value), scope) = scope(|| {
                            let value = signal(t);
                            (build(value), value)
                        });
                        Item { el, value, _scope: scope }
                    }
                };
                have.push((k, item));
            }
            gone.extend(old.into_values());
            if gone.is_empty() && have.iter().map(|h| h.1.el.0).eq(order.iter().copied()) {
                return;
            }
            dismiss(self.0, &gone.iter().map(|g| g.el.0).collect::<Vec<_>>());
            ui(|u| {
                let mine: FxHashSet<NodeId> = have.iter().map(|h| h.1.el.0).collect();
                mine.iter().for_each(|i| u.nodes[*i as usize].parent = self.0);
                let kids = &mut u.nodes[self.0 as usize].children;
                kids.retain(|k| !mine.contains(k));
                let at = kids.iter().position(|k| *k == mark.0).unwrap_or(kids.len());
                kids.splice(at..at, have.iter().map(|h| h.1.el.0));
                u.mark_inside(self.0);
            });
        });
        self
    }
    /// A child that is only there while `on` is true.
    pub fn child_if<M>(self, on: impl Prop<bool, M>, build: impl Fn() -> El + 'static) -> El {
        let is = signal(false);
        on.bind(move |v| is.set(v));
        self.each(move || if is.get() { vec![()] } else { vec![] }, |_| (), move |_| build())
    }
    /// A child that is built again whenever `value` changes: pages, steps, numbers that roll over.
    /// Old and new are both on screen while one goes and the other comes. `.enter(Motion::APPEAR)` suits pages: they fade in,
    /// but can be read at once.
    pub fn swap<T: Hash + Eq + Clone + 'static, M>(self, value: impl Prop<T, M>, build: impl Fn(T) -> El + 'static) -> El {
        let now = signal(None);
        value.bind(move |v| now.set(Some(v)));
        self.each(move || now.get().into_iter().collect::<Vec<T>>(), T::clone, move |v| build(v.peek()))
    }
}

struct Item<T> {
    el: El,
    value: Signal<T>,
    _scope: Scope,
}

/// Takes children out of an element. Those with an exit stay until it has been played.
pub(crate) fn dismiss(parent: NodeId, ids: &[NodeId]) {
    if ids.is_empty() {
        return;
    }
    let (gone, leaving) = ui(|u| {
        let (mut gone, mut leaving, mut out) = (vec![], vec![], FxHashSet::default());
        for &id in ids {
            if u.n(id).st.leaving || u.windows.iter().any(|w| w.host == id) {
                continue;
            }
            match u.leave(id) {
                Some((ticket, d)) => leaving.push((id, ticket, d)),
                None => {
                    out.insert(id);
                    gone.extend(u.remove(id));
                }
            }
        }
        if !out.is_empty() {
            u.nodes[parent as usize].children.retain(|c| !out.contains(c));
            u.mark_inside(parent);
        }
        (gone, leaving)
    });
    drop(gone);
    for (id, ticket, d) in leaving {
        after(d, move || {
            let gone = ui(|u| {
                if !u.left(id, ticket) {
                    return vec![];
                }
                let p = u.n(id).parent;
                u.nodes[p as usize].children.retain(|c| *c != id);
                u.mark_structure(p);
                u.remove(id)
            });
            drop(gone);
        });
    }
}

impl Ui {
    /// Starts the exit of an element, if it has one and is on screen. Returns how long it takes.
    fn leave(&mut self, id: NodeId) -> Option<(u32, Duration)> {
        let m = self.n(id).ext.as_ref()?.exit?;
        self.window_of(id).filter(|w| w.size.0 > 0.0)?;
        if self.n(id).spot.epoch == 0 || self.away(id) {
            return None;
        }
        self.losing(id);
        // All of it, also what the keyboard does not reach: its handlers may use things that are gone from now on.
        let mut ids = vec![id];
        let mut at = 0;
        while let Some(i) = ids.get(at) {
            ids.extend_from_slice(&self.n(*i).children);
            at += 1;
        }
        for w in &mut self.windows {
            w.input.forget(|i| ids.contains(&i));
            if ids.contains(&w.focus) {
                w.focus = NONE;
            }
        }
        let ticket = self.next_id();
        let calm = self.calm;
        let n = &mut self.nodes[id as usize];
        n.st.leaving = true;
        let p = &mut n.layer.as_mut()?.1;
        let before = crate::motion::targets(p);
        let to = m.over(before, 1.0);
        [p.dx, p.dy, p.scale, p.rotate, p.opacity] = if calm { [before[0], before[1], before[2], before[3], to[4]] } else { to };
        p.leaving = Some(m.spring);
        n.ext().leave = Some(Leave { ticket, before });
        self.mark_props(id);
        // What is around closes up right away.
        let p = self.n(id).parent;
        if p != NONE {
            self.mark_layout(p);
            self.mark_meaning(p);
        }
        Some((ticket, Duration::from_secs_f32(m.spring.seconds())))
    }
    /// It came back before it was gone, or is hidden now.
    fn stay(&mut self, id: NodeId) {
        let n = &mut self.nodes[id as usize];
        let Some(l) = n.ext().leave.take() else { return };
        n.st.leaving = false;
        if let Some((_, p)) = &mut n.layer {
            [p.dx, p.dy, p.scale, p.rotate, p.opacity] = l.before;
            p.leaving = None;
        }
        self.mark_props(id);
        self.mark_layout(id);
    }
    fn left(&self, id: NodeId, ticket: u32) -> bool {
        self.nodes.get(id as usize).is_some_and(|n| n.live && n.ext.as_ref().and_then(|e| e.leave.as_ref()).is_some_and(|l| l.ticket == ticket))
    }
    /// It or something around it is hidden or on its way out.
    pub fn away(&self, mut id: NodeId) -> bool {
        while id != NONE && !self.n(id).st.away() {
            id = self.n(id).parent;
        }
        id != NONE
    }
    /// The layers in a branch that was hidden enter again.
    fn appear(&mut self, id: NodeId) {
        let mut todo = vec![id];
        while let Some(i) = todo.pop() {
            match &self.n(i).layer {
                Some((l, _)) => self.ops.push(Op::Appear(*l)),
                None => todo.extend(&self.nodes[i as usize].children),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestApp;

    fn box_(c: u32) -> El {
        col().size(40.0, 20.0).bg(rgb(c))
    }
    fn alive(e: El) -> bool {
        ui(|u| u.n(e.0).live)
    }

    #[test]
    fn what_is_there_from_the_start_does_not_come() {
        let on = signal(true);
        let mut at = None;
        let mut app = TestApp::new(200.0, 100.0, || {
            let b = box_(0xFF0000).transition(Motion::NONE.at(-100.0, 0.0)).visible(on);
            at = Some(b);
            col().child(b)
        });
        let (b, x) = (at.unwrap(), |app: &TestApp, b| app.on_screen(b).x);
        assert_eq!(x(&app, b), 0.0);
        on.set(false);
        app.settle();
        on.set(true);
        app.advance_ms(20);
        assert!(x(&app, b) < -20.0, "{}", x(&app, b));
        app.settle();
        assert_eq!(x(&app, b), 0.0);
    }

    #[test]
    fn items_keep_their_elements() {
        let items = signal(vec![1, 2, 3]);
        let built = Rc::new(RefCell::new(vec![]));
        let (b, holder) = (built.clone(), Rc::new(RefCell::new(None)));
        let h = holder.clone();
        let mut app = TestApp::new(300.0, 300.0, move || {
            let list = col().child(text("before")).each(move || items.get(), |i| *i % 100, move |i| {
                b.borrow_mut().push(i.peek());
                text(move || format!("item {}", i.get())).h(20.0)
            }).child(text("after"));
            *h.borrow_mut() = Some(list);
            list
        });
        let two = app.get("item 2");
        items.set(vec![3, 4, 102]);
        app.update();
        assert_eq!(*built.borrow(), [1, 2, 3, 4]);
        assert_eq!(app.get("item 102"), two, "same key, same element");
        assert!(app.find("item 1").is_some_and(|e| e == two));
        let ys: Vec<f32> = ["before", "item 3", "item 4", "item 102", "after"].iter().map(|s| app.get(s).bounds().y).collect();
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
        // Twice the same key is a mistake, but nothing gets lost or stays behind.
        items.set(vec![5, 5]);
        app.update();
        items.set(vec![]);
        app.update();
        assert_eq!(ui(|u| u.n(holder.borrow().unwrap().0).children.len()), 3);
        assert!(app.find("item").is_none(), "{}", app.tree());
    }

    #[test]
    fn moved_items_glide() {
        let items = signal(vec![1, 2, 3]);
        let mut app = TestApp::new(300.0, 300.0, move || {
            col().align(Align::Start).each(move || items.get(), |i| *i, |i| box_(0xFF0000).label(format!("n{}", i.peek())).glide(Spring::SMOOTH))
        });
        let one = app.get("n1");
        items.set(vec![2, 3, 1]);
        app.update();
        assert_eq!(one.bounds().y, 40.0);
        assert!(app.on_screen(one).y < 1.0, "it starts where it was");
        app.advance_ms(80);
        let y = app.on_screen(one).y;
        assert!(y > 2.0 && y < 39.0, "{y}");
        app.settle();
        assert_eq!(app.on_screen(one).y, 40.0);
    }

    #[test]
    fn elements_stay_until_they_have_left() {
        let items = signal(vec![1, 2]);
        let mut app = TestApp::new(300.0, 300.0, move || {
            col().align(Align::Start).each(move || items.get(), |i| *i, |i| box_(0x00FF00).label(format!("n{}", i.peek())).exit(Motion::FADE.at(50.0, 0.0)).on_click(|| ()))
        });
        let (one, two) = (app.get("n1"), app.get("n2"));
        items.set(vec![2]);
        app.update();
        assert!(alive(one) && app.find("n1").is_none(), "gone for everyone but the eye");
        assert_eq!(two.bounds().y, 0.0);
        app.move_to(20.0, 10.0);
        assert!(ui(|u| u.windows[0].input.path.contains(&two.0) && !u.windows[0].input.path.contains(&one.0)));
        app.advance_ms(60);
        let x = app.on_screen(one).x;
        assert!(x > 1.0 && x < 50.0, "{x}");
        app.advance_ms(1000);
        assert!(!alive(one));
        // Everything goes at once when the parent goes.
        items.set(vec![]);
        app.advance_ms(1000);
        assert!(!alive(two));
    }

    #[test]
    fn hiding_can_be_taken_back() {
        let on = signal(true);
        let mut app = TestApp::new(300.0, 300.0, move || {
            col().align(Align::Start).children([box_(0x0000FF).label("a").visible(move || on.get()).transition(Motion::FADE.up(30.0)), box_(0xFFFFFF).label("b")])
        });
        app.settle();
        let (a, b) = (app.get("a"), app.get("b"));
        on.set(false);
        app.advance_ms(50);
        assert_eq!(b.bounds().y, 0.0);
        let y = app.on_screen(a).y;
        assert!(y > 1.0, "{y}");
        on.set(true);
        app.update();
        assert!((app.on_screen(a).y - y).abs() < 1.5, "turns around where it is: {y} {}", app.on_screen(a).y);
        app.settle();
        app.advance_ms(1000);
        assert_eq!((app.on_screen(a).y, b.bounds().y), (0.0, 20.0));
        on.set(false);
        app.advance_ms(1500);
        assert!(app.find("a").is_none() && ui(|u| u.n(a.0).st.hidden));
        on.set(true);
        app.advance_ms(9); // invisible at first
        assert!(app.on_screen(a).y > 20.0, "enters again");
        app.settle();
        assert_eq!(app.on_screen(a).y, 0.0);
    }

    #[test]
    fn shared_elements_fly_from_one_place_to_the_other() {
        let big = signal(false);
        let mut app = TestApp::new(400.0, 400.0, move || {
            col().swap(move || big.get(), |b| if b {
                col().pad(100.0, 200.0).align(Align::Start).child(col().size(200.0, 100.0).bg(rgb(0xFF0000)).shared("photo").label("big"))
            } else {
                col().align(Align::Start).child(col().size(50.0, 50.0).bg(rgb(0xFF0000)).shared("photo").label("small"))
            })
        });
        big.set(true);
        app.update();
        let b = app.get("big");
        let r = app.on_screen(b);
        assert!((r.w - 50.0).abs() < 1.0 && r.x < 1.0 && r.y < 1.0, "{r:?}");
        app.advance_ms(100);
        // Nothing of the old one is left where it was, and the new one is where it says.
        let (r, p) = (app.on_screen(b), app.picture());
        assert_eq!(p.pixel(1, 1), p.pixel(399, 1));
        assert_eq!(p.pixel((r.x + r.w / 2.0) as u32, (r.y + r.h / 2.0) as u32), [255, 0, 0, 255]);
        assert!(r.w > 55.0 && r.w < 199.0 && r.x > 1.0 && r.x < 99.0, "{r:?}");
        app.settle();
        assert_eq!(app.on_screen(b), Rect { x: 100.0, y: 200.0, w: 200.0, h: 100.0 });
    }

    #[test]
    fn less_motion_means_no_movement() {
        let items = signal(vec![1, 2]);
        let mut app = TestApp::new(300.0, 300.0, move || {
            set_reduced_motion(true);
            col().align(Align::Start).each(move || items.get(), |i| *i, |i| {
                box_(0xFF).label(format!("n{}", i.peek())).glide(Spring::SMOOTH).transition(Motion::FADE.at(80.0, 0.0))
            })
        });
        let (one, two) = (app.get("n1"), app.get("n2"));
        assert_eq!(app.on_screen(one).x, 0.0);
        items.set(vec![2]);
        app.advance_ms(30);
        assert_eq!((app.on_screen(one).x, app.on_screen(two).y), (0.0, 0.0));
        app.advance_ms(1000);
        assert!(!alive(one));
    }

    #[test]
    fn keyframes_run_and_end() {
        let mut app = TestApp::new(300.0, 300.0, || col().align(Align::Start).child(box_(0xFF).label("a")));
        let a = app.get("a").play(Keys::new().to(0.1, Motion::NONE.at(100.0, 0.0)).to(0.1, Motion::NONE));
        app.advance_ms(100);
        assert!(app.on_screen(a).x > 90.0);
        app.advance_ms(150);
        assert_eq!(app.on_screen(a).x, 0.0);
        assert!(app.settle() < Duration::from_millis(50));
    }
}
