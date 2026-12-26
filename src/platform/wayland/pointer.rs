//! Mouse, touchpad and touch screen.

use super::{Qh, State};
use crate::{driver::Driver, input::*, platform::touch::Raw, scene::{Edge, WindowId}};
use std::time::Instant;
use wayland_client::{Connection, Dispatch, Proxy, WEnum, delegate_noop, protocol::{wl_pointer, wl_seat, wl_touch}};
use wayland_protocols::wp::pointer_gestures::zv1::client::{zwp_pointer_gesture_pinch_v1 as pinch, zwp_pointer_gestures_v1 as gestures};

/// What one pointer event group says about scrolling.
#[derive(Default)]
pub(super) struct Axis {
    /// Logical pixels.
    moved: [f32; 2],
    /// Wheel steps, in 120ths.
    steps: [f32; 2],
    source: Option<wl_pointer::AxisSource>,
    stop: bool,
}

impl Axis {
    /// Fine wheels send parts of a step. Desktops give a step a length of 10 or 15; any other length means that
    /// the user has changed the speed, so then the length counts.
    fn wheel(&self, i: usize) -> f32 {
        let steps = self.steps[i] / 120.0;
        let len = if steps != 0.0 { self.moved[i] / steps } else { 0.0 };
        if [0.0, 10.0, 15.0].iter().any(|v| (len - v).abs() < 0.1) { steps * NOTCH } else { self.moved[i] * 6.0 }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &Qh) {
        use wl_seat::Capability;
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
        // Devices come and go. The desktop forgets the old objects, so new ones are needed each time.
        if c.contains(Capability::Pointer) != s.pointer.is_some() {
            if let Some(p) = s.pointer.take() {
                s.pointer_lost();
                if let Some(d) = s.shape.take() {
                    d.destroy();
                }
                if let Some(g) = s.pinch.take() {
                    g.destroy();
                }
                if p.version() >= 3 {
                    p.release();
                }
            } else {
                let p = seat.get_pointer(qh, ());
                s.shape = s.g.shapes.as_ref().map(|m| m.get_pointer(&p, qh, ()));
                s.pinch = s.g.gestures.as_ref().map(|g| g.get_pinch_gesture(&p, qh, ()));
                s.pointer = Some(p);
            }
        }
        if c.contains(Capability::Keyboard) != s.keyboard.is_some() {
            match s.keyboard.take() {
                Some(k) => {
                    // Nobody will say that its keys are up.
                    s.keys_in = None;
                    s.refocus();
                    if k.version() >= 3 {
                        k.release();
                    }
                }
                None => s.keyboard = Some(seat.get_keyboard(qh, ())),
            }
        }
        if c.contains(Capability::Touch) != s.touch.is_some() {
            match s.touch.take() {
                Some(t) => {
                    s.raw_fingers.push(Raw::Cancel);
                    if t.version() >= 3 {
                        t.release();
                    }
                }
                None => s.touch = Some(seat.get_touch(qh, ())),
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(s: &mut Self, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &Qh) {
        use wl_pointer::{Axis as A, AxisSource, ButtonState, Event as E};
        let i = |a: WEnum<A>| (a == WEnum::Value(A::VerticalScroll)) as usize;
        match e {
            E::Enter { serial, surface, surface_x, surface_y } => {
                (s.pointer_in, s.pointer_serial, s.on_edge) = (s.surface_window(&surface), serial, None);
                s.point(surface_x as f32, surface_y as f32);
                s.show_cursor();
            }
            E::Motion { surface_x, surface_y, .. } => s.point(surface_x as f32, surface_y as f32),
            E::Leave { .. } => {
                s.pointer_lost();
            }
            E::Button { button, state, serial, .. } => {
                let down = state == WEnum::Value(ButtonState::Pressed);
                let button = match button {
                    0x110 => PointerButton::Left,
                    0x111 => PointerButton::Right,
                    0x112 => PointerButton::Middle,
                    0x113 | 0x116 => PointerButton::Back,
                    0x114 | 0x115 => PointerButton::Forward,
                    b => PointerButton::Other(b as u16),
                };
                if down {
                    (s.press_serial, s.serial) = (serial, serial);
                }
                s.button(button, down);
            }
            E::AxisSource { axis_source: WEnum::Value(a) } => s.axis.source = Some(a),
            E::Axis { axis, value, .. } => s.axis.moved[i(axis)] += value as f32,
            E::AxisDiscrete { axis, discrete } => s.axis.steps[i(axis)] += discrete as f32 * 120.0,
            E::AxisValue120 { axis, value120 } => s.axis.steps[i(axis)] += value120 as f32,
            E::AxisStop { .. } => s.axis.stop = true,
            E::Frame => {
                let a = std::mem::take(&mut s.axis);
                let [dx, dy] = a.moved;
                let finger = a.source == Some(AxisSource::Finger);
                if a.steps != [0.0; 2] {
                    s.push(s.pointer_in, Input::Wheel { dx: a.wheel(0), dy: a.wheel(1) });
                } else if (dx, dy) != (0.0, 0.0) {
                    s.push(s.pointer_in, match a.source {
                        Some(AxisSource::Finger) => Input::Finger { dx, dy },
                        // Scrolling with a trackpoint or a held button: steady, without steps.
                        Some(AxisSource::Continuous) => Input::Wheel { dx, dy },
                        // Desktops that say nothing about steps send 10 to 15 for each.
                        _ => Input::Wheel { dx: dx * 6.0, dy: dy * 6.0 },
                    });
                }
                if a.stop && (finger || a.source.is_none()) {
                    s.push(s.pointer_in, Input::FingerEnd);
                }
            }
            _ => {}
        }
    }
}

impl State {
    /// The pointer is at a place in the window it is in.
    pub(super) fn point(&mut self, x: f32, y: f32) {
        let Some(id) = self.pointer_in else { return };
        self.pointer_at = (x, y);
        if self.drag_title_bar(x, y) {
            return;
        }
        let edge = self.win(id).and_then(|w| w.edge_at(x, y)).filter(|_| self.held.is_empty());
        if std::mem::replace(&mut self.on_edge, edge) != edge {
            self.show_cursor();
        }
        let at = Some((x, y)).filter(|_| edge.is_none());
        match self.events.last_mut() {
            // Only the newest position matters.
            Some((w, Input::Pointer(p))) if *w == id => *p = at,
            _ => self.push(Some(id), Input::Pointer(at)),
        }
    }

    pub(super) fn button(&mut self, button: PointerButton, down: bool) {
        let Some(id) = self.pointer_in else { return };
        // The click that closes a menu does nothing else.
        if down && self.dismiss_menus(id) {
            return;
        }
        if let (Some(e), true) = (self.on_edge, down) {
            if button == PointerButton::Left {
                self.resize_from(id, e);
            }
            return;
        }
        let ours = match (button, down) {
            (PointerButton::Left | PointerButton::Right, true) => self.press_title_bar(id, self.pointer_at, button == PointerButton::Left),
            (_, false) => self.title_bar.release(),
            _ => false,
        };
        // Nor is a release of interest when the press was not.
        let held = self.held.contains(&button);
        if ours || !down && !held {
            return;
        }
        self.held.retain(|b| *b != button);
        self.held.extend(down.then_some(button));
        self.push(Some(id), Input::Button { button, down });
    }

    /// The pointer left the window, or there is no mouse any more.
    pub(super) fn pointer_lost(&mut self) {
        let id = self.pointer_in.take();
        self.on_edge = None;
        self.title_bar.release();
        // Desktops keep the pointer where a button is held, unless they take it away for something of their own.
        if !std::mem::take(&mut self.held).is_empty() {
            self.push(id, Input::PointerCancel);
        }
        self.push(id, Input::Pointer(None));
    }

    /// The desktop now moves or resizes the window, or drags something: no release will come.
    pub(super) fn pointer_gone(&mut self, id: WindowId) {
        self.held.clear();
        self.push(Some(id), Input::PointerCancel);
    }

    pub(super) fn resize_from(&mut self, id: WindowId, e: Edge) {
        use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge as R;
        let e = match e {
            Edge::Top => R::Top,
            Edge::TopRight => R::TopRight,
            Edge::Right => R::Right,
            Edge::BottomRight => R::BottomRight,
            Edge::Bottom => R::Bottom,
            Edge::BottomLeft => R::BottomLeft,
            Edge::Left => R::Left,
            Edge::TopLeft => R::TopLeft,
        };
        let serial = self.press_serial;
        if let (Some(t), Some(s)) = (self.win(id).and_then(|w| w.top().cloned()), &self.g.seat) {
            t.resize(s, serial, e);
            self.pointer_gone(id);
        }
    }
}

// ---- Pinching on a touchpad ----

impl Dispatch<pinch::ZwpPointerGesturePinchV1, ()> for State {
    fn event(s: &mut Self, _: &pinch::ZwpPointerGesturePinchV1, e: pinch::Event, _: &(), _: &Connection, _: &Qh) {
        match e {
            pinch::Event::Begin { .. } => s.pinch_scale = 1.0,
            pinch::Event::Update { scale, .. } if scale > 0.0 => {
                let by = (scale / s.pinch_scale) as f32;
                s.pinch_scale = scale;
                if by != 1.0 {
                    s.push(s.pointer_in, Input::Pinch(by));
                }
            }
            _ => {}
        }
    }
}
delegate_noop!(State: ignore gestures::ZwpPointerGesturesV1);

// ---- Touch ----

impl Dispatch<wl_touch::WlTouch, ()> for State {
    fn event(s: &mut Self, _: &wl_touch::WlTouch, e: wl_touch::Event, _: &(), _: &Connection, _: &Qh) {
        use wl_touch::Event as E;
        let raw = match e {
            E::Down { surface, id, x, y, serial, .. } => {
                (s.press_serial, s.serial) = (serial, serial);
                let Some(w) = s.surface_window(&surface) else { return };
                Raw::Down(w, id, x as f32, y as f32)
            }
            E::Motion { id, x, y, .. } => Raw::Move(id, x as f32, y as f32),
            E::Up { id, .. } => Raw::Up(id),
            E::Cancel => Raw::Cancel,
            _ => return,
        };
        s.raw_fingers.push(raw);
    }
}

impl State {
    pub(super) fn run_touch(&mut self, driver: &Driver) {
        let now = Instant::now();
        for r in std::mem::take(&mut self.raw_fingers) {
            if let (Raw::Down(w, ..), true) = (&r, self.fingers.is_idle()) {
                if self.dismiss_menus(*w) {
                    continue;
                }
            }
            let mut out = vec![];
            self.fingers.step(r, now, |w, at, way| driver.scrolls(w, at, way.0, way.1), &mut out);
            out.into_iter().for_each(|i| self.push(self.fingers.window, i));
        }
        let mut out = vec![];
        self.fingers.tick(now, &mut out);
        out.into_iter().for_each(|i| self.push(self.fingers.window, i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheels() {
        let a = |moved, steps| Axis { moved: [0.0, moved], steps: [0.0, steps], ..Default::default() }.wheel(1);
        assert_eq!([a(15.0, 120.0), a(10.0, 120.0), a(-1.875, -15.0), a(0.0, 240.0), a(30.0, 120.0)], [90.0, 90.0, -11.25, 180.0, 180.0]);
    }
}
