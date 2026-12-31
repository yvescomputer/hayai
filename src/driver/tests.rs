//! Random commits, input and window sizes for the render thread alone. The app's half is played by the dice, so this
//! also gets to orders and numbers that the app seldom sends. `Driver::compare` checks every frame on its way.

use super::*;
use crate::{motion::{Keys, Motion}, render::soft::Soft, testing::{dice, rounds}};
use std::sync::mpsc::channel;

const WIN: WindowId = WindowId(0);
const ROOT: LayerId = LayerId(0);

/// What the app knows about its layers: the children of each one that is there.
#[derive(Default)]
struct Tree {
    kids: Vec<Option<Vec<LayerId>>>,
}

impl Tree {
    fn add(&mut self) -> LayerId {
        let free = self.kids.iter().position(Option::is_none).unwrap_or(self.kids.len());
        if free == self.kids.len() {
            self.kids.push(None);
        }
        self.kids[free] = Some(vec![]);
        LayerId(free as u32)
    }
    fn of(&mut self, id: LayerId) -> &mut Vec<LayerId> {
        self.kids[id.0 as usize].as_mut().unwrap()
    }
    fn all(&self) -> Vec<LayerId> {
        (0..self.kids.len()).filter(|i| self.kids[*i].is_some()).map(|i| LayerId(i as u32)).collect()
    }
    fn under(&mut self, id: LayerId) -> Vec<LayerId> {
        let mut list = vec![id];
        let mut i = 0;
        while i < list.len() {
            list.extend(self.of(list[i]).clone());
            i += 1;
        }
        list
    }
    fn parent(&self, id: LayerId) -> Option<LayerId> {
        self.kids.iter().position(|k| k.as_ref().is_some_and(|k| k.contains(&id))).map(|i| LayerId(i as u32))
    }
}

fn number(roll: &mut impl FnMut(usize) -> usize) -> f32 {
    let most = if roll(12) == 0 { 12 } else { 10 };
    [0.0, 1.0, 7.5, 20.0, 33.3, 60.0, 100.0, 180.0, -5.0, -40.0, 3e5, 1e9][roll(most)]
}

fn motion(roll: &mut impl FnMut(usize) -> usize) -> Motion {
    Motion::NONE.at(number(roll), number(roll)).scale([1.0, 0.0, 0.5, 2.0, -1.0][roll(5)]).rotate(roll(360) as f32).opacity([1.0, 0.0, 0.4][roll(3)])
}

fn props(roll: &mut impl FnMut(usize) -> usize) -> Props {
    let spring = |roll: &mut dyn FnMut(usize) -> usize| [None, None, Some(Spring::SNAPPY), Some(Spring { response: 0.0, damping: 0.0 }), Some(Spring { response: 0.4, damping: 0.5 })][roll(5)];
    let mut p = Props { x: number(roll), y: number(roll), w: number(roll).max(0.0), h: number(roll).max(0.0), ..Default::default() };
    p.spring = spring(roll);
    p.glide = spring(roll);
    // Most have one or two of these, so that everything meets everything.
    for _ in 0..roll(4) {
        match roll(20) {
            0 => (p.dx, p.dy) = (number(roll), number(roll)),
            1 => p.scale = [0.0, 0.5, 2.0, -1.0, 1e4][roll(5)],
            2 => p.rotate = roll(7) as f32,
            3 | 4 => p.opacity = [0.0, 0.5, 0.9995, 1.0][roll(4)],
            5 | 6 => (p.clip, p.radius) = (true, number(roll).max(0.0)),
            7 | 8 => {
                (p.clip, p.scroll) = (true, Some((number(roll).max(0.0) as f64, number(roll).max(0.0) as f64 * 3.0)));
                (p.rubber, p.contain, p.wants_scroll) = (roll(2) == 0, roll(3) == 0, [roll(5) == 0, roll(5) == 0]);
                p.zoom = [None, None, Some((0.5, 4.0))][roll(3)];
                p.origin = [0.0, roll(200) as f64];
            }
            9 => p.material = Some(Material { blur: 4.0, tint: Color(0x40808080), saturation: 1.0, refraction: 3.0, rim: 0.2 }),
            10 => p.looping = Some(Loop::Spin { period: [0.0, 0.5, 3.0][roll(3)] }),
            11 => p.looping = Some(Loop::Pulse { period: 1.0, scale: [0.0, 1.5][roll(2)], opacity: 0.3 }),
            12 => p.enter = Some(motion(roll)),
            13 => p.leaving = Some(Spring::SNAPPY),
            14 => p.shared = 1 + roll(2) as u64,
            15 => p.follow = Some(([roll(100) as f32, 5.0], [true, roll(2) == 0])),
            16 => p.sticky = Some(Sticky { edge: [None, Some(0.0), None, [None, Some(4.0)][roll(2)]], room: [number(roll); 4] }),
            17 => p.blend = [Blend::Add, Blend::Multiply][roll(2)],
            18 => (p.blur, p.fade) = ([0.0, 3.0][roll(2)], [0.0, number(roll).max(0.0), 0.0, 5.0]),
            _ => (p.picture, p.density) = (true, [0.5, 2.0][roll(2)]),
        }
    }
    if p.shared != 0 {
        // What the pointer or an edge holds cannot also fly to its place.
        (p.follow, p.sticky) = (None, None);
    }
    p
}

fn shape(roll: &mut impl FnMut(usize) -> usize) -> Shape {
    let c = [0xff30_60c0, 0x8020_c040, 0xffff_ffff][roll(3)];
    Shape { rect: [number(roll), number(roll), number(roll).max(0.0), number(roll).max(0.0)], radii: [roll(9) as f32; 4], colors: [c; 4], ..bytemuck::Zeroable::zeroed() }
}

/// A commit such as an app could send.
fn change(t: &mut Tree, shapes: &mut FxHashMap<LayerId, usize>, roll: &mut impl FnMut(usize) -> usize) -> Commit {
    let mut c = Commit::default();
    for _ in 0..1 + roll(4) {
        let all = t.all();
        let at = all[roll(all.len())];
        match roll(24) {
            0..=6 if all.len() < 24 => {
                let new = t.add();
                let i = roll(t.of(at).len() + 1);
                t.of(at).insert(i, new);
                let mut content = Content { changing: roll(2) == 0, ..Default::default() };
                (0..roll(3)).for_each(|_| content.shape(shape(roll)));
                content.own = roll(content.shapes.len() + 1) as u32;
                shapes.insert(new, content.shapes.len());
                // Whichever comes first: the app promises nothing.
                let mut ops = vec![Op::Props(new, props(roll).into()), Op::Content(new, content), Op::Children(at, t.of(at).clone())];
                ops.rotate_left(roll(3));
                c.ops.extend(ops);
            }
            7..=9 if at != ROOT => {
                let parent = t.parent(at).unwrap();
                t.of(parent).retain(|k| *k != at);
                let kids = Op::Children(parent, t.of(parent).clone());
                let gone = t.under(at);
                gone.iter().for_each(|g| t.kids[g.0 as usize] = None);
                let mut ops: Vec<_> = gone.into_iter().map(Op::Remove).collect();
                ops.insert(if roll(2) == 0 { 0 } else { ops.len() }, kids);
                c.ops.extend(ops);
            }
            10 if at != ROOT => {
                let to = all[roll(all.len())];
                if !t.under(at).contains(&to) {
                    let from = t.parent(at).unwrap();
                    t.of(from).retain(|k| *k != at);
                    t.of(to).push(at);
                    let mut ops = vec![Op::Children(from, t.of(from).clone()), Op::Children(to, t.of(to).clone())];
                    ops.rotate_left(roll(2));
                    c.ops.extend(ops);
                }
            }
            11 => {
                let n = t.of(at).len();
                t.of(at).rotate_left(if n > 0 { roll(n) } else { 0 });
                c.ops.push(Op::Children(at, t.of(at).clone()));
            }
            12 => {
                let mut content = Content::default();
                (0..roll(3)).for_each(|_| content.shape(shape(roll)));
                shapes.insert(at, content.shapes.len());
                c.ops.push(Op::Content(at, content));
            }
            13 if shapes.get(&at).is_some_and(|n| *n > 0) => {
                let mut p = Patch::default();
                p.add(roll(shapes[&at]) as u32, &[shape(roll)], 0, &[]);
                c.ops.push(Op::Patch(at, p.into()));
            }
            14 => c.ops.push(Op::ScrollTo { layer: at, x: None, y: [None, Some(50.0), Some(-1e12), Some(1e15)][roll(4)], animate: roll(2) == 0 }),
            15 => {
                if roll(2) == 0 {
                    c.relative_scroll.push(c.ops.len());
                }
                c.ops.push(Op::ScrollShift(at, [0.0, roll(100) as f64 - 50.0]));
            }
            16 => c.ops.push(Op::Drift(at, [0.0, [0.0, 300.0, -1e6][roll(3)]])),
            17 => c.ops.push(Op::Grab(at)),
            18 => c.ops.push(Op::Appear(at)),
            19 => {
                let keys = (0..roll(4)).fold(Keys::from(motion(roll)), |k, _| k.to([0.0, 0.05, 0.3][roll(3)], motion(roll)));
                let keys = if roll(2) == 0 { keys.forever() } else { keys.times(1 + roll(3) as u32) };
                c.ops.push(Op::Play(at, [None, Some(Arc::new(keys))][roll(2)].clone()));
            }
            20 if roll(3) == 0 => c.ops.push(Op::ReduceMotion(roll(2) == 0)),
            21 => c.ready.push((at, 0.0, roll(300) as f64)),
            _ if at != ROOT => c.ops.push(Op::Props(at, props(roll).into())),
            _ => {}
        }
    }
    c
}

fn input(roll: &mut impl FnMut(usize) -> usize) -> Input {
    let d = [0.0, 1.0, -3.0, 40.0, -40.0, 1e7][roll(6)];
    match roll(11) {
        0..=2 => Input::Pointer(Some((roll(140) as f32 - 10.0, roll(110) as f32 - 10.0))),
        3 => Input::Pointer(None),
        4 | 5 => Input::Button { button: PointerButton::Left, down: roll(2) == 0 },
        6 => Input::PointerCancel,
        7 => Input::Wheel { dx: 0.0, dy: d },
        8 => Input::Finger { dx: 0.0, dy: d },
        9 => Input::FingerEnd,
        _ => Input::Pinch([1.1, 0.5, 0.0, 1e9][roll(4)]),
    }
}

struct Bench {
    d: Driver,
    to: Sender<Commit>,
    events: Receiver<AppEvent>,
    now: Instant,
}

impl Bench {
    fn new() -> Bench {
        let (to, commits) = channel();
        let (app, events) = channel();
        let now = Instant::now();
        crate::clock::hold(Some(now));
        let mut d = Driver::new(commits, app, now);
        d.by_hand = Some(ByHand { step: 0.0, app: Box::new(|| ()) });
        d.set_renderer(Box::new(Soft::new()), false).unwrap();
        d.open(WIN, RawWindow::Headless, Color(0xff202020));
        d.set_size(WIN, 120.0, 90.0, 1.0).unwrap();
        to.send(Commit { ops: vec![Op::Props(ROOT, Props { w: 120.0, h: 90.0, ..Default::default() }.into())], roots: vec![(WIN, ROOT)], sizes: vec![(WIN, 1, 1.0)], ..Default::default() }).unwrap();
        Bench { d, to, events, now }
    }
    fn frame(&mut self, ms: u64) {
        self.d.vsync(WIN, self.now);
        self.now += Duration::from_millis(ms);
        crate::clock::hold(Some(self.now));
        self.d.by_hand.as_mut().unwrap().step = ms as f32 / 1000.0;
        self.d.pump().unwrap();
        self.d.draw(WIN, &mut || ()).unwrap();
        self.check();
    }
    fn check(&self) {
        let mut listed = self.d.awake.clone();
        listed.sort_by_key(|l| l.0);
        let flagged: Vec<_> = self.d.layers.iter().enumerate().filter(|(_, l)| l.as_ref().is_some_and(|l| l.awake)).map(|(i, _)| LayerId(i as u32)).collect();
        assert_eq!(listed, flagged, "what is awake");
        assert_eq!(self.d.groups, 0);
    }
}

#[test]
fn any_commits_and_any_input_are_drawn_and_come_to_rest() {
    let mut roll = dice();
    for _ in 0..rounds(60) {
        let mut b = Bench::new();
        let (mut tree, mut shapes) = (Tree::default(), FxHashMap::default());
        assert_eq!(tree.add(), ROOT);
        for _ in 0..30 {
            match roll(12) {
                0..=6 => b.to.send(change(&mut tree, &mut shapes, &mut roll)).unwrap(),
                7..=9 => b.d.input(WIN, input(&mut roll)),
                10 => {
                    let scale = [1.0, 1.5, 2.0][roll(3)];
                    b.d.set_size(WIN, [120.0, 40.0, 0.0][roll(3)], 90.0, scale).unwrap();
                    let serial = b.d.win(WIN).unwrap().serial;
                    b.to.send(Commit { sizes: vec![(WIN, serial, scale)], ..Default::default() }).unwrap();
                }
                _ => b.frame([0, 1, 300, 5000][roll(4)]),
            }
            b.frame(8);
        }
        // Everything goes: nothing may be left of it.
        let gone = tree.under(ROOT).into_iter().skip(1).map(Op::Remove);
        let ops = [Op::Children(ROOT, vec![]), Op::Play(ROOT, None), Op::Drift(ROOT, [0.0; 2])].into_iter().chain(gone).collect();
        b.to.send(Commit { ops, ..Default::default() }).unwrap();
        (0..40).for_each(|_| b.frame(100));
        assert!(!b.d.unsettled(WIN), "still busy: {:?}", b.d.awake);
        assert_eq!(b.d.layers.iter().flatten().count(), 1);
        assert_eq!(b.d.due(WIN), None);
    }
    crate::clock::hold(None);
}

#[test]
fn the_first_picture_does_not_wait_for_the_screen() {
    let mut b = Bench::new();
    b.d.set_period(WIN, Duration::from_millis(16));
    b.d.pump().unwrap();
    assert!(b.d.due(WIN).unwrap() <= now());
    b.frame(8);
    // From here on frames are made as late as they can be, to show the newest input.
    b.d.vsync(WIN, now());
    b.d.redraw(WIN);
    assert!(b.d.due(WIN).unwrap() > now());
    crate::clock::hold(None);
}

fn layer(id: u32, p: Props, kids: &[u32]) -> Vec<Op> {
    let mut content = Content::default();
    content.shape(Shape { rect: [0.0, 0.0, p.w, p.h], colors: [0xffff_ffff; 4], ..bytemuck::Zeroable::zeroed() });
    vec![Op::Props(LayerId(id), p.into()), Op::Content(LayerId(id), content), Op::Children(LayerId(id), kids.iter().map(|k| LayerId(*k)).collect())]
}

#[test]
fn what_leaves_goes_to_the_one_with_its_name_and_stays_in_the_picture_there() {
    let mut b = Bench::new();
    let at = |x, leaving| Props { x, y: 10.0, w: 20.0, h: 20.0, shared: 7, leaving, ..Default::default() };
    let send = |b: &Bench, ops: Vec<Vec<Op>>| b.to.send(Commit { ops: ops.into_iter().flatten().collect(), ..Default::default() }).unwrap();
    let small = layer(3, Props { w: 5.0, h: 5.0, ..Default::default() }, &[]);
    send(&b, vec![layer(1, at(10.0, None), &[]), layer(2, at(70.0, None), &[]), small, layer(4, Props { w: 90.0, h: 90.0, ..Default::default() }, &[1]), vec![Op::Children(ROOT, [4, 2, 3].map(LayerId).to_vec())]]);
    b.frame(8);
    // The first goes to where the second is, and the app takes its time to remove it.
    send(&b, vec![vec![Op::Props(LayerId(1), at(10.0, Some(Spring::SNAPPY)).into())]]);
    for i in 0..200 {
        // Something else has the window drawn. `compare` sees whether anything is missing.
        send(&b, vec![vec![Op::Props(LayerId(3), Props { x: i as f32, w: 5.0, h: 5.0, ..Default::default() }.into())]]);
        b.frame(8);
    }
    assert_eq!(b.d.on_screen(LayerId(1)), Some([70.0, 10.0, 90.0, 30.0]));
    crate::clock::hold(None);
}

#[test]
fn ctrl_and_the_wheel_are_a_pinch_where_the_app_wants_one() {
    let mut b = Bench::new();
    let own = Props { w: 50.0, h: 50.0, wants_pinch: true, scroll: Some((50.0, 500.0)), ..Default::default() };
    let zoomed = Props { x: 60.0, w: 50.0, h: 50.0, scroll: Some((50.0, 50.0)), zoom: Some((1.0, 8.0)), ..Default::default() };
    let mut ops = layer(1, own, &[]);
    ops.extend(layer(2, zoomed, &[]));
    ops.push(Op::Children(ROOT, vec![LayerId(1), LayerId(2)]));
    b.to.send(Commit { ops, ..Default::default() }).unwrap();
    b.frame(8);
    b.d.input(WIN, Input::Mods(Mods { ctrl: true, ..Default::default() }));
    let mut told = |x| {
        b.d.input(WIN, Input::Pointer(Some((x, 20.0))));
        b.d.input(WIN, Input::Wheel { dx: 0.0, dy: -26.0 });
        b.events.try_iter().filter(|e| matches!(e, AppEvent::Input(_, Input::Pinch(by)) if *by > 1.05)).count()
    };
    assert_eq!([told(20.0), told(80.0)], [1, 0]);
    crate::clock::hold(None);
}

#[test]
fn elements_with_the_same_name_that_appear_together_are_where_they_belong() {
    let mut b = Bench::new();
    let at = |x| Props { x, y: 40.0, w: 20.0, h: 20.0, shared: 7, ..Default::default() };
    let ops = [layer(1, at(30.0), &[]), layer(2, at(70.0), &[]), vec![Op::Children(ROOT, vec![LayerId(1), LayerId(2)])]];
    b.to.send(Commit { ops: ops.into_iter().flatten().collect(), ..Default::default() }).unwrap();
    b.frame(8);
    assert_eq!([1, 2].map(|l| b.d.on_screen(LayerId(l)).unwrap()[0]), [30.0, 70.0]);
    crate::clock::hold(None);
}

#[test]
fn what_pulses_goes_on_while_only_what_sticks_out_of_it_is_in_view() {
    let mut b = Bench::new();
    let pulse = Props { x: -60.0, y: 10.0, w: 20.0, h: 20.0, looping: Some(Loop::Pulse { period: 1.0, scale: 1.0, opacity: 0.2 }), ..Default::default() };
    let mut ops = layer(1, pulse, &[]);
    let Op::Content(_, c) = &mut ops[1] else { unreachable!() };
    c.shapes[0].rect[2] = 100.0;
    ops.push(Op::Children(ROOT, vec![LayerId(1)]));
    b.to.send(Commit { ops, ..Default::default() }).unwrap();
    (0..5).for_each(|_| b.frame(8));
    let frames = b.d.frames(WIN);
    (0..5).for_each(|_| b.frame(8));
    assert_eq!(b.d.frames(WIN), frames + 5);
    crate::clock::hold(None);
}

#[test]
fn a_page_that_appears_can_be_read_in_the_first_picture() {
    let come = |m: Motion| {
        let mut b = Bench::new();
        b.frame(4);
        let page = layer(1, Props { w: 100.0, h: 80.0, enter: Some(m), ..Default::default() }, &[]);
        b.to.send(Commit { ops: page.into_iter().chain([Op::Children(ROOT, vec![LayerId(1)])]).collect(), ..Default::default() }).unwrap();
        let seen: Vec<f32> = (0..200).map(|_| {
            b.frame(4);
            b.d.win(WIN).unwrap().frame.layers.last().map_or(0.0, |l| l.opacity)
        }).collect();
        assert!(!b.d.unsettled(WIN));
        crate::clock::hold(None);
        seen
    };
    let seen = come(Motion::APPEAR);
    assert!(seen[0] > 0.4 && seen[1] > 0.5 && seen[12] > 0.9, "{:?}", &seen[..13]);
    // The same spring, once from standstill: it gets there, only later.
    let (slow, swift) = (come(Motion::NONE.opacity(0.0)), come(Motion::FADE));
    assert!(slow[0] < 0.02 && swift[0] > 0.09, "{} {}", slow[0], swift[0]);
    assert!(slow.iter().zip(&swift).all(|(a, b)| *a <= b + 0.005));
    assert_eq!([slow[199], swift[199]], [1.0; 2]);
}

#[test]
fn a_frame_that_looks_like_the_last_one_is_not_drawn() {
    let mut b = Bench::new();
    let to = |dx: f32| Op::Props(LayerId(1), Props { x: 10.0, y: 10.0, w: 20.0, h: 20.0, dx, spring: Some(Spring::SNAPPY), ..Default::default() }.into());
    let send = |b: &Bench, ops: Vec<Op>| b.to.send(Commit { ops, ..Default::default() }).unwrap();
    send(&b, layer(1, Props { w: 20.0, h: 20.0, ..Default::default() }, &[]).into_iter().chain([to(0.0), Op::Children(ROOT, vec![LayerId(1)])]).collect());
    (0..100).for_each(|_| b.frame(8));
    let made = |b: &mut Bench| (b.d.frames(WIN), b.d.win(WIN).unwrap().made);
    // Drawn and put together until it rests, after moving this far.
    let mut go = |dx: f32| {
        send(&b, vec![to(dx)]);
        let before = made(&mut b);
        (0..100).for_each(|_| b.frame(8));
        assert!(!b.d.unsettled(WIN));
        let after = made(&mut b);
        (after.0 - before.0, after.1 - before.1)
    };
    let (drawn, all) = go(0.4);
    assert_eq!(drawn, 1, "of {all}: it stays on the same pixel, and what the app sends is always drawn");
    assert!(all > 5, "{all}");
    let (drawn, all) = go(1.0);
    assert_eq!(drawn, 2, "of {all}: one pixel further");

    // While nothing is drawn, the next frame is made in time for its refresh, although the desktop does not answer.
    send(&b, vec![to(1.4)]);
    b.frame(8);
    b.frame(8);
    let now = b.now;
    let w = b.d.win(WIN).unwrap();
    let period = Duration::from_secs_f32(w.period);
    assert!(!w.waiting && w.animating);
    let due = b.d.due(WIN).unwrap();
    assert!(due + period > now && due < now + period);
    crate::clock::hold(None);
}

#[test]
fn a_flight_starts_on_top_of_what_it_replaces_wherever_it_goes() {
    let mut b = Bench::new();
    let old = Props { x: 60.0, y: 10.0, w: 30.0, h: 20.0, shared: 7, ..Default::default() };
    let mut ops = layer(1, old, &[]);
    ops.push(Op::Children(ROOT, vec![LayerId(1)]));
    b.to.send(Commit { ops, ..Default::default() }).unwrap();
    b.frame(8);
    // In something half as big, and turned over.
    let new = Props { x: 10.0, y: 10.0, w: 80.0, h: 40.0, scale: 0.8, shared: 7, ..Default::default() };
    let mut ops = layer(2, new, &[]);
    ops.extend(layer(3, Props { w: 100.0, h: 80.0, scale: -0.5, ..Default::default() }, &[2]));
    ops.extend([Op::Children(ROOT, vec![LayerId(3)]), Op::Remove(LayerId(1))]);
    b.to.send(Commit { ops, ..Default::default() }).unwrap();
    b.frame(0);
    let at = b.d.on_screen(LayerId(2)).unwrap();
    assert!(at.iter().zip([60.0, 10.0, 90.0, 30.0]).all(|(a, b)| (a - b).abs() < 0.01), "{at:?}");
    (0..400).for_each(|_| b.frame(8));
    let at = b.d.on_screen(LayerId(2)).unwrap();
    assert!(at.iter().zip([34.0, 37.0, 66.0, 53.0]).all(|(a, b)| (a - b).abs() < 0.1), "{at:?}");
    crate::clock::hold(None);
}
