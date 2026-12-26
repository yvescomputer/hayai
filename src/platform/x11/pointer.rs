//! Mouse, touchpad and touch screen, through XInput 2: X's older events know nothing about smooth scrolling.

use super::*;
use crate::{input::NOTCH, platform::touch::Raw};
use x11rb::protocol::xinput::{DeviceClassData, DeviceType, Fp3232, KeyEventFlags, NotifyMode, PointerEventFlags, ScrollType};

/// What is listened to on every window: buttons, movement, crossing the edge.
pub(super) const POINTER: u32 = 1 << 4 | 1 << 5 | 1 << 6 | 1 << 7 | 1 << 8;
/// Pressed and let go.
pub(super) const KEYS: u32 = 1 << 2 | 1 << 3;
/// Focus, touch, and changes of the devices.
const REST: u32 = 1 << 9 | 1 << 10 | 1 << 18 | 1 << 19 | 1 << 20 | 1 << 1;
/// Since version 2.4.
const PINCH: u32 = 1 << 27 | 1 << 28 | 1 << 29;

/// How far a touchpad moves things for each of the driver's steps.
const FINGER_STEP: f64 = 15.0;
/// Some drivers do not say that the fingers were lifted.
const LIFTED: Duration = Duration::from_millis(80);

struct Axis {
    number: u16,
    step: f64,
    /// Counts up for ever; only the difference means something.
    last: f64,
}

struct Source {
    id: u16,
    touchpad: bool,
    /// Sideways and down.
    axes: [Option<Axis>; 2],
}

/// The pointer and the keyboard everything belongs to, and what can scroll.
pub(super) struct Devices {
    pub pointer: u16,
    pub keyboard: u16,
    sources: Vec<Source>,
    stop: Option<Instant>,
}

fn number(v: Fp3232) -> f64 {
    v.integral as f64 + v.frac as f64 / 4_294_967_296.0
}

impl Devices {
    pub fn new(c: &XCBConnection, a: &Atoms) -> Devices {
        let mut d = Devices { pointer: 2, keyboard: 3, sources: vec![], stop: None };
        let Some(all) = c.xinput_xi_query_device(0u16).ok().and_then(|r| r.reply().ok()) else { return d };
        if let Some(p) = all.infos.iter().find(|i| i.type_ == DeviceType::MASTER_POINTER) {
            (d.pointer, d.keyboard) = (p.deviceid, p.attachment);
        }
        for i in all.infos.iter().filter(|i| matches!(i.type_, DeviceType::SLAVE_POINTER | DeviceType::FLOATING_SLAVE)) {
            let mut axes = [None, None];
            for class in &i.classes {
                let DeviceClassData::Scroll(s) = &class.data else { continue };
                let now = i.classes.iter().find_map(|c| if let DeviceClassData::Valuator(v) = &c.data { (v.number == s.number).then(|| number(v.value)) } else { None });
                axes[(s.scroll_type == ScrollType::VERTICAL) as usize] = Some(Axis { number: s.number, step: number(s.increment), last: now.unwrap_or(0.0) });
            }
            if axes.iter().all(|a| a.is_none()) {
                continue;
            }
            // Only touchpads can be tapped.
            let has = c.xinput_xi_list_properties(i.deviceid).ok().and_then(|r| r.reply().ok()).map_or(vec![], |r| r.properties);
            d.sources.push(Source { id: i.deviceid, touchpad: has.contains(&a.LIBINPUT_TAPPING) || has.contains(&a.SYNAPTICS), axes });
        }
        d
    }
    /// When fingers nobody has heard of for a while count as lifted.
    pub fn due(&self) -> Option<Instant> {
        self.stop
    }
}

impl Source {
    /// Steps sideways and down, or none if this was no scrolling.
    fn scrolled(&mut self, values: &[(u16, f64)]) -> Option<[f64; 2]> {
        let mut out = None;
        for (i, a) in self.axes.iter_mut().enumerate() {
            let Some(a) = a else { continue };
            if let Some((_, v)) = values.iter().find(|v| v.0 == a.number) {
                let by = (v - std::mem::replace(&mut a.last, *v)) / if a.step == 0.0 { 1.0 } else { a.step };
                // After a pause elsewhere the count may be anything.
                out.get_or_insert([0.0; 2])[i] = if by.abs() < 100.0 { by } else { 0.0 };
            }
        }
        out
    }
}

/// The axes an event says something about.
fn values(mask: &[u32], all: &[Fp3232]) -> Vec<(u16, f64)> {
    (0..mask.len() as u16 * 32).filter(|i| mask[*i as usize / 32] >> (i % 32) & 1 == 1).zip(all).map(|(i, v)| (i, number(*v))).collect()
}

fn whole(v: i32) -> i32 {
    v >> 16
}

pub(super) enum Finger {
    Down,
    Move,
    Up,
}

impl State {
    pub(super) fn listen(&self, xid: Window) {
        let mask = POINTER | KEYS | REST | if self.has.pinch { PINCH } else { 0 };
        // 1: every pointer and keyboard, but not the devices behind them.
        _ = self.c.xinput_xi_select_events(xid, &[xinput::EventMask { deviceid: 1, mask: vec![mask.into()] }]);
    }

    fn units(&self, x: i32, y: i32) -> (f32, f32) {
        ((x as f64 / 65536.0 / self.scale) as f32, (y as f64 / 65536.0 / self.scale) as f32)
    }

    pub(super) fn motion(&mut self, e: &xinput::MotionEvent) {
        self.time = e.time;
        self.root_at = (whole(e.root_x), whole(e.root_y));
        if self.drags() {
            return self.drag_to(self.root_at);
        }
        let Some(id) = self.id_of(e.event) else { return };
        if self.pointer_in != Some(id) && self.held.is_empty() {
            self.pointer_lost();
            self.pointer_in = Some(id);
            self.show_cursor();
        }
        let v = values(&e.valuator_mask, &e.axisvalues);
        if let Some(s) = self.devices.sources.iter_mut().find(|s| s.id == e.sourceid) {
            let touchpad = s.touchpad;
            match s.scrolled(&v) {
                // Drivers end a movement of the fingers with a step of nothing.
                Some([0.0, 0.0]) if touchpad => self.fingers_up(),
                Some([dx, dy]) if touchpad => {
                    self.devices.stop = Some(Instant::now() + LIFTED);
                    self.push(Some(id), Input::Finger { dx: (dx * FINGER_STEP) as f32, dy: (dy * FINGER_STEP) as f32 });
                }
                Some([dx, dy]) if (dx, dy) != (0.0, 0.0) => self.push(Some(id), Input::Wheel { dx: dx as f32 * NOTCH, dy: dy as f32 * NOTCH }),
                _ => {}
            }
        }
        let (x, y) = self.units(e.event_x, e.event_y);
        self.point(x, y);
    }
    fn fingers_up(&mut self) {
        if self.devices.stop.take().is_some() {
            self.push(self.pointer_in, Input::FingerEnd);
        }
    }

    pub(super) fn press(&mut self, e: &xinput::ButtonPressEvent, down: bool) {
        self.time = e.time;
        self.root_at = (whole(e.root_x), whole(e.root_y));
        if self.drags() {
            if !down && e.detail == 1 {
                self.let_go();
            }
            return;
        }
        let Some(id) = self.id_of(e.event) else { return };
        let button = match e.detail {
            1 => PointerButton::Left,
            2 => PointerButton::Middle,
            3 => PointerButton::Right,
            n @ 4..=7 => {
                // Steps of a wheel, unless they already came as smooth scrolling.
                if down && !e.flags.contains(PointerEventFlags::POINTER_EMULATED) {
                    let by = if n % 2 == 0 { -NOTCH } else { NOTCH };
                    self.push(Some(id), if n < 6 { Input::Wheel { dx: 0.0, dy: by } } else { Input::Wheel { dx: by, dy: 0.0 } });
                }
                return;
            }
            8 => PointerButton::Back,
            9 => PointerButton::Forward,
            // As on Wayland.
            n => PointerButton::Other((0x113 + n.saturating_sub(8)) as u16),
        };
        if down {
            self.press_time = e.time;
        }
        let at = self.units(e.event_x, e.event_y);
        let scale = self.scale;
        if down && self.grabbed.is_some_and(|g| g.0 == id) && self.win(id).is_some_and(|w| !w.has(at, scale)) {
            // Outside of the menu, and of every other window of this app.
            self.dismiss_menus(None);
            return;
        }
        if self.pointer_in != Some(id) {
            self.pointer_in = Some(id);
            self.show_cursor();
        }
        self.point(at.0, at.1);
        self.button(button, down);
        // X keeps the pointer here while something is held, and does not say where it went meanwhile.
        if !down && self.held.is_empty() && self.win(id).is_some_and(|w| at.0 < 0.0 || at.1 < 0.0 || at.0 as f64 * scale >= w.size.0 as f64 || at.1 as f64 * scale >= w.size.1 as f64) {
            self.pointer_lost();
        }
    }

    pub(super) fn crossed(&mut self, e: &xinput::EnterEvent, enter: bool) {
        self.time = e.time;
        let Some(id) = self.id_of(e.event) else { return };
        if e.mode == NotifyMode::GRAB || self.drags() {
            return;
        }
        if enter {
            // Wheels were turned elsewhere, too.
            let stop = self.devices.stop;
            self.devices = Devices { stop, ..Devices::new(&self.c, &self.a) };
            if self.held.is_empty() {
                self.pointer_in = Some(id);
                self.on_edge = None;
                let (x, y) = self.units(e.event_x, e.event_y);
                self.point(x, y);
                self.show_cursor();
            }
        } else if self.held.is_empty() && self.pointer_in == Some(id) {
            self.fingers_up();
            self.pointer_lost();
        }
    }

    /// The pointer is at a place in the window it is in.
    fn point(&mut self, x: f32, y: f32) {
        let Some(id) = self.pointer_in else { return };
        self.pointer_at = (x, y);
        if self.drag_title_bar(x, y) {
            return;
        }
        let (scale, free) = (self.scale, self.held.is_empty());
        let edge = self.win(id).and_then(|w| w.edge_at(x, y, scale)).filter(|_| free);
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

    fn button(&mut self, button: PointerButton, down: bool) {
        let Some(id) = self.pointer_in else { return };
        // The click that closes a menu does nothing else.
        if down && self.dismiss_menus(Some(id)) {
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

    pub(super) fn pointer_lost(&mut self) {
        let id = self.pointer_in.take();
        self.on_edge = None;
        self.title_bar.release();
        if !std::mem::take(&mut self.held).is_empty() {
            self.push(id, Input::PointerCancel);
        }
        self.push(id, Input::Pointer(None));
    }

    /// Something else has the pointer now: no release will come.
    pub(super) fn pointer_gone(&mut self, id: WindowId) {
        self.held.clear();
        self.title_bar.release();
        self.push(Some(id), Input::PointerCancel);
    }

    pub(super) fn pinch(&mut self, scale: f64) {
        if scale > 0.0 {
            let by = (scale / std::mem::replace(&mut self.pinch_scale, scale)) as f32;
            if by != 1.0 {
                self.push(self.pointer_in, Input::Pinch(by));
            }
        }
    }

    // ---- Touch ----

    pub(super) fn finger(&mut self, e: &xinput::TouchBeginEvent, what: Finger) {
        self.time = e.time;
        let (Some(w), id, (x, y)) = (self.id_of(e.event), e.detail as i32, self.units(e.event_x, e.event_y)) else { return };
        self.raw_fingers.push(match what {
            Finger::Down => {
                self.press_time = e.time;
                Raw::Down(w, id, x, y)
            }
            Finger::Move => Raw::Move(id, x, y),
            Finger::Up => Raw::Up(id),
        });
    }

    pub(super) fn run_touch(&mut self, driver: &Driver) {
        let now = Instant::now();
        if self.devices.stop.is_some_and(|s| s <= now) {
            self.fingers_up();
        }
        for r in std::mem::take(&mut self.raw_fingers) {
            if let (Raw::Down(w, ..), true) = (&r, self.fingers.is_idle()) {
                if self.dismiss_menus(Some(*w)) {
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

    pub(super) fn repeats(e: &xinput::KeyPressEvent) -> bool {
        e.flags.contains(KeyEventFlags::KEY_REPEAT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_of_an_event() {
        let v = |integral, frac| Fp3232 { integral, frac };
        assert_eq!(values(&[0b1010, 1], &[v(5, 1 << 31), v(-1, 0), v(7, 0)]), [(1, 5.5), (3, -1.0), (32, 7.0)]);
        // Fewer values than promised.
        assert_eq!(values(&[u32::MAX], &[v(1, 0)]), [(0, 1.0)]);
    }

    #[test]
    fn wheels_count_up_for_ever() {
        let axis = |number| Some(Axis { number, step: 120.0, last: 1200.0 });
        let mut s = Source { id: 9, touchpad: false, axes: [axis(2), axis(3)] };
        assert_eq!(s.scrolled(&[(0, 5.0)]), None);
        assert_eq!(s.scrolled(&[(3, 1320.0)]), Some([0.0, 1.0]));
        assert_eq!(s.scrolled(&[(3, 1290.0), (2, 1200.0)]), Some([0.0, -0.25]));
        assert_eq!(s.scrolled(&[(3, 9_000_000.0)]), Some([0.0, 0.0]));
        assert_eq!(s.scrolled(&[(3, 9_000_120.0)]), Some([0.0, 1.0]));
    }
}
