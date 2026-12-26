//! What fingers on a touch screen mean: a tap clicks, a swipe scrolls or drags, two fingers scroll and zoom, and
//! holding still is a right click. For desktops that only report where fingers are.

use crate::{input::{Input, PointerButton}, scene::WindowId};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Mode {
    /// Nothing, or fingers that no longer count until all are lifted.
    #[default]
    Idle,
    /// One finger is down: a tap, unless it moves or stays.
    Press,
    /// Moves something, like a mouse with its button held.
    Drag,
    Scroll,
    /// Two fingers: their middle scrolls, their distance zooms.
    Two,
}

#[derive(Default)]
pub(crate) struct Touch {
    /// The one with the fingers on it.
    pub window: Option<WindowId>,
    fingers: Vec<(i32, f32, f32)>,
    mode: Mode,
    start: (f32, f32),
    last: (f32, f32),
    apart: f32,
    hold: Option<Instant>,
}

pub(crate) enum Raw {
    Down(WindowId, i32, f32, f32),
    Move(i32, f32, f32),
    Up(i32),
    Cancel,
}

const HOLD: Duration = Duration::from_millis(500);
/// Fingers are never quite still.
const SLOP: f32 = 9.0;

impl Touch {
    /// When a finger that stays down counts as held.
    pub fn due(&self) -> Option<Instant> {
        self.hold
    }
    #[cfg_attr(windows, allow(dead_code))]
    pub fn is_idle(&self) -> bool {
        self.fingers.is_empty()
    }
    /// The window is gone, and nobody will say that its fingers are up.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn forget(&mut self, w: WindowId) {
        if self.window == Some(w) {
            *self = Touch::default();
        }
    }
    fn middle(&self) -> ((f32, f32), f32) {
        let [(_, ax, ay), (_, bx, by), ..] = self.fingers[..] else { return (self.last, self.apart) };
        (((ax + bx) / 2.0, (ay + by) / 2.0), (ax - bx).hypot(ay - by).max(1.0))
    }

    /// `scrolls` says whether something at a place can scroll in a direction.
    pub fn step(&mut self, r: Raw, now: Instant, scrolls: impl Fn(WindowId, (f32, f32), (f32, f32)) -> bool, out: &mut Vec<Input>) {
        let left = |down| Input::Button { button: PointerButton::Left, down };
        match r {
            // Its places mean nothing in the window the first finger is in.
            Raw::Down(w, ..) if !self.fingers.is_empty() && self.window != Some(w) => {}
            Raw::Down(w, id, x, y) => {
                if self.fingers.iter().any(|f| f.0 == id) {
                    // Its end never came.
                    self.cancel(out);
                }
                self.fingers.push((id, x, y));
                match (self.fingers.len(), self.mode) {
                    (1, _) => {
                        (self.window, self.mode, self.start, self.last) = (Some(w), Mode::Press, (x, y), (x, y));
                        self.hold = Some(now + HOLD);
                        out.extend([Input::Pointer(Some((x, y))), left(true)]);
                    }
                    (2, Mode::Press | Mode::Scroll) => {
                        if self.mode == Mode::Press {
                            out.push(Input::PointerCancel);
                        }
                        (self.mode, self.hold) = (Mode::Two, None);
                        (self.last, self.apart) = self.middle();
                        out.push(Input::Pointer(Some(self.last)));
                    }
                    _ => {}
                }
            }
            Raw::Move(id, x, y) => {
                let Some(f) = self.fingers.iter_mut().find(|f| f.0 == id) else { return };
                (f.1, f.2) = (x, y);
                if self.mode == Mode::Press {
                    let (dx, dy) = (self.start.0 - x, self.start.1 - y);
                    if dx.hypot(dy) < SLOP {
                        return;
                    }
                    self.hold = None;
                    // The direction it mostly goes decides: a slider in a list still slides sideways.
                    let way = if dx.abs() > dy.abs() { (dx, 0.0) } else { (0.0, dy) };
                    self.mode = if self.window.is_some_and(|w| scrolls(w, self.start, way)) { Mode::Scroll } else { Mode::Drag };
                    if self.mode == Mode::Scroll {
                        out.push(Input::PointerCancel);
                        // Without the distance it took to find out, so nothing jumps.
                        self.last = (x, y);
                    }
                }
                match self.mode {
                    Mode::Drag => out.push(Input::Pointer(Some((x, y)))),
                    Mode::Scroll => {
                        out.push(Input::Finger { dx: self.last.0 - x, dy: self.last.1 - y });
                        self.last = (x, y);
                    }
                    Mode::Two => {
                        let (at, apart) = self.middle();
                        let d = (self.last.0 - at.0, self.last.1 - at.1);
                        if d != (0.0, 0.0) {
                            out.push(Input::Finger { dx: d.0, dy: d.1 });
                        }
                        if apart != self.apart {
                            out.push(Input::Pinch(apart / self.apart));
                        }
                        (self.last, self.apart) = (at, apart);
                    }
                    _ => {}
                }
            }
            Raw::Up(id) => {
                self.fingers.retain(|f| f.0 != id);
                match self.mode {
                    Mode::Press | Mode::Drag => out.push(left(false)),
                    Mode::Scroll | Mode::Two => out.push(Input::FingerEnd),
                    Mode::Idle => {}
                }
                (self.mode, self.hold) = (Mode::Idle, None);
                if self.fingers.is_empty() {
                    out.push(Input::Pointer(None));
                }
            }
            Raw::Cancel => self.cancel(out),
        }
    }

    fn cancel(&mut self, out: &mut Vec<Input>) {
        match self.mode {
            Mode::Press | Mode::Drag => out.push(Input::PointerCancel),
            Mode::Scroll | Mode::Two => out.push(Input::FingerEnd),
            Mode::Idle => {}
        }
        out.push(Input::Pointer(None));
        (self.mode, self.hold) = (Mode::Idle, None);
        self.fingers.clear();
    }

    /// A finger that rests on something does what the right button does.
    pub fn tick(&mut self, now: Instant, out: &mut Vec<Input>) {
        if self.hold.take_if(|t| *t <= now).is_some() {
            self.mode = Mode::Idle;
            let right = |down| Input::Button { button: PointerButton::Right, down };
            out.extend([Input::PointerCancel, right(true), right(false)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &mut Touch, r: Raw, down: bool) -> Vec<Input> {
        let mut out = vec![];
        t.step(r, Instant::now(), |_, _, (_, dy)| down && dy != 0.0, &mut out);
        out
    }
    const W: WindowId = WindowId(0);
    fn left(down: bool) -> Input {
        Input::Button { button: PointerButton::Left, down }
    }

    #[test]
    fn a_tap_is_a_click() {
        let mut t = Touch::default();
        assert_eq!(run(&mut t, Raw::Down(W, 0, 5.0, 5.0), true), [Input::Pointer(Some((5.0, 5.0))), left(true)]);
        assert!(run(&mut t, Raw::Move(0, 7.0, 6.0), true).is_empty());
        assert_eq!(run(&mut t, Raw::Up(0), true), [left(false), Input::Pointer(None)]);
        assert!(t.due().is_none());
    }

    #[test]
    fn moving_scrolls_what_scrolls_and_drags_the_rest() {
        let mut t = Touch::default();
        run(&mut t, Raw::Down(W, 0, 50.0, 50.0), true);
        assert_eq!(run(&mut t, Raw::Move(0, 50.0, 30.0), true)[0], Input::PointerCancel);
        assert_eq!(run(&mut t, Raw::Move(0, 50.0, 25.0), true), [Input::Finger { dx: 0.0, dy: 5.0 }]);
        assert_eq!(run(&mut t, Raw::Up(0), true), [Input::FingerEnd, Input::Pointer(None)]);
        run(&mut t, Raw::Down(W, 0, 50.0, 50.0), true);
        assert_eq!(run(&mut t, Raw::Move(0, 70.0, 52.0), true), [Input::Pointer(Some((70.0, 52.0)))]);
        assert_eq!(run(&mut t, Raw::Up(0), true)[0], left(false));
    }

    #[test]
    fn two_fingers_zoom_and_holding_is_a_right_click() {
        let mut t = Touch::default();
        run(&mut t, Raw::Down(W, 0, 0.0, 0.0), true);
        assert_eq!(run(&mut t, Raw::Down(W, 1, 100.0, 0.0), true), [Input::PointerCancel, Input::Pointer(Some((50.0, 0.0)))]);
        assert_eq!(run(&mut t, Raw::Move(1, 200.0, 0.0), true), [Input::Finger { dx: -50.0, dy: 0.0 }, Input::Pinch(2.0)]);
        run(&mut t, Raw::Up(0), true);
        assert!(run(&mut t, Raw::Move(1, 0.0, 0.0), true).is_empty());
        assert_eq!(run(&mut t, Raw::Up(1), true), [Input::Pointer(None)]);
        run(&mut t, Raw::Down(W, 0, 0.0, 0.0), true);
        let mut out = vec![];
        t.tick(Instant::now(), &mut out);
        assert_eq!(out.len(), 0, "not yet");
        t.tick(Instant::now() + HOLD, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(run(&mut t, Raw::Up(0), true), [Input::Pointer(None)]);
    }

    /// Buttons go down and up in turns, whatever fingers do and however much the desktop forgets to tell.
    #[test]
    fn fingers_never_leave_a_button_down() {
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let (mut touch, mut out, mut now) = (Touch::default(), vec![], Instant::now());
            for _ in 0..d(40) {
                let (id, x, y, scrolls) = (d(4) as i32, d(200) as f32, d(200) as f32, d(2) == 0);
                now += Duration::from_millis(d(400) as u64);
                match d(8) {
                    0..3 => touch.step(Raw::Down(WindowId(d(5) as u32 / 4), id, x, y), now, |_, _, _| scrolls, &mut out),
                    3..5 => touch.step(Raw::Move(id, x, y), now, |_, _, _| scrolls, &mut out),
                    5 | 6 => touch.step(Raw::Up(id), now, |_, _, _| scrolls, &mut out),
                    _ if d(3) == 0 => touch.step(Raw::Cancel, now, |_, _, _| scrolls, &mut out),
                    _ => touch.tick(now, &mut out),
                }
                assert!(touch.due().is_none() || !touch.is_idle(), "waits for a finger that is not there");
            }
            touch.step(Raw::Cancel, now, |_, _, _| true, &mut out);
            let mut held = None;
            for i in &out {
                match i {
                    Input::Button { button, down } => {
                        assert_eq!(held, (!down).then_some(*button), "{out:?}");
                        held = down.then_some(*button);
                    }
                    Input::PointerCancel => held = None,
                    Input::Finger { dx, dy } => assert!(dx.is_finite() && dy.is_finite()),
                    Input::Pinch(z) => assert!(z.is_finite() && *z > 0.0),
                    _ => {}
                }
            }
            assert_eq!((held, out.last()), (None, Some(&Input::Pointer(None))), "{out:?}");
        }
    }

    #[test]
    fn a_window_that_closes_under_a_finger() {
        let mut t = Touch::default();
        run(&mut t, Raw::Down(W, 0, 5.0, 5.0), true);
        t.forget(W);
        assert!(t.due().is_none());
        assert_eq!(run(&mut t, Raw::Down(WindowId(1), 1, 5.0, 5.0), true).len(), 2);
    }
}
