//! How one area scrolls and zooms on the render thread: wheel, touchpad, flicks, the ends, scrollbars.
//! Positions are physical pixels in f64, because a million rows are longer than f32 can count.

use crate::{
    base::{Color, Spring, rgb},
    motion::Anim,
    scene::{Bars, Props, ScrollAim, Shape},
};
use std::time::{Duration, Instant};

/// How quickly the wheel's target is reached, in seconds.
const WHEEL: f32 = 0.045;
/// How quickly a flick loses speed.
const FLICK: f32 = 0.325;
/// How long scrollbars stay after the last movement.
const LINGER: Duration = Duration::from_millis(900);
/// Distance from the edge at which a scrollbar can be grabbed, in logical pixels.
pub(crate) const GRAB: f32 = 14.0;

#[derive(Default, Clone, Copy)]
struct Bar {
    /// 0 invisible, 1 there.
    show: f32,
    /// 0 thin, 1 wide.
    wide: f32,
    hover: bool,
}

pub(crate) struct Scroll {
    pub at: [f64; 2],
    pub target: [f64; 2],
    /// The last position there was, before the content changed.
    end: [f64; 2],
    /// Speed of a flick on a touchpad, in physical pixels per second.
    fling: [f32; 2],
    /// Coming back from beyond an end.
    back: [Option<Anim>; 2],
    /// A wheel can interrupt either kind of animated scroll.
    aim: [Option<ScrollAim>; 2],
    touched: bool,
    pub zoom: f32,
    zoom_to: f32,
    /// The point that stays where it is while zooming, from the area's corner.
    pivot: [f32; 2],
    /// Which part has rows.
    pub ready: Option<(f64, f64)>,
    /// The position and zoom the app was last told.
    told: Option<([f64; 2], f32)>,
    /// Scrolls by itself, in physical pixels per second, while something is dragged to the edge.
    pub drift: [f32; 2],
    bars: [Bar; 2],
    /// When something last happened that shows the bars.
    seen: Option<Instant>,
    pub grabbed: Option<usize>,
}

impl Default for Scroll {
    fn default() -> Self {
        Scroll {
            at: [0.0; 2], target: [0.0; 2], end: [0.0; 2], fling: [0.0; 2], back: [None; 2], aim: [None; 2], touched: false, zoom: 1.0, zoom_to: 1.0, pivot: [0.0; 2],
            ready: None, told: None, drift: [0.0; 2], bars: [Bar::default(); 2], seen: None, grabbed: None,
        }
    }
}

fn view(p: &Props, axis: usize) -> f64 {
    (if axis == 0 { p.w } else { p.h }) as f64
}

impl Scroll {
    fn content(&self, p: &Props, axis: usize) -> f64 {
        p.scroll.map_or(0.0, |s| if axis == 0 { s.0 } else { s.1 }) * self.zoom as f64
    }
    pub fn max(&self, p: &Props, axis: usize) -> f64 {
        // One pixel is what rounding leaves over, nothing to scroll to.
        Some(self.content(p, axis) - view(p, axis)).filter(|m| *m > 1.0).unwrap_or(0.0)
    }
    /// Content smaller than a zoomable area sits in its middle.
    pub fn margin(&self, p: &Props, axis: usize) -> f64 {
        if p.zoom.is_some() { ((view(p, axis) - self.content(p, axis)) / 2.0).max(0.0) } else { 0.0 }
    }
    /// Whether it can move in the direction of `d` along `axis`.
    pub fn can(&self, p: &Props, axis: usize, d: f32) -> bool {
        (d > 0.0 && self.target[axis] < self.max(p, axis) - 0.5) || (d < 0.0 && self.target[axis] > 0.5)
    }
    pub fn clamp(&mut self, p: &Props) {
        for i in 0..2 {
            let end = self.max(p, i);
            if self.at[i] < self.target[i] && self.target[i] >= self.end[i] {
                self.target[i] = end; // the same for the very end
            }
            self.end[i] = end;
            if !(p.rubber && (self.touched || self.back[i].is_some())) {
                self.at[i] = self.at[i].clamp(0.0, end);
            }
            self.target[i] = self.target[i].clamp(0.0, end);
        }
        if let Some((min, max)) = p.zoom {
            self.zoom = self.zoom.clamp(min, max);
            self.zoom_to = self.zoom_to.clamp(min, max);
        }
    }

    pub fn wheel(&mut self, p: &Props, d: [f32; 2]) {
        for i in 0..2 {
            (self.fling[i], self.back[i]) = (0.0, None);
            // Against where the app is taking it: from here, or it would go on to just before that place.
            if d[i] != 0.0 && self.aim[i].take().is_some() && (self.target[i] - self.at[i]) * (d[i] as f64) < 0.0 {
                self.target[i] = self.at[i];
            }
            self.target[i] = (self.target[i] + d[i] as f64).clamp(0.0, self.max(p, i));
        }
    }
    /// The content sticks to the finger. Past an end it resists more and more, where that is the custom.
    pub fn finger(&mut self, p: &Props, d: [f32; 2], dt: f32, top: f32) {
        self.touched = true;
        for i in 0..2 {
            let end = self.max(p, i);
            (self.back[i], self.aim[i]) = (None, None);
            self.fling[i] = (self.fling[i] * 0.7 + d[i] / dt * 0.3).clamp(-top, top);
            let mut d = d[i] as f64;
            if p.rubber && (end > 0.0 || p.zoom.is_some()) {
                let over = if self.at[i] < 0.0 { -self.at[i] } else { (self.at[i] - end).max(0.0) };
                if over > 0.0 && (d < 0.0) == (self.at[i] < 0.0) {
                    d *= 0.5 * (1.0 - over / (view(p, i) * 0.5)).clamp(0.0, 1.0).powi(2);
                }
                self.at[i] += d;
            } else {
                self.at[i] = (self.at[i] + d).clamp(0.0, end);
            }
            self.target[i] = self.at[i].clamp(0.0, end);
        }
    }
    pub fn lift(&mut self, p: &Props, paused: bool) {
        self.touched = false;
        for i in 0..2 {
            let end = self.max(p, i);
            if paused {
                self.fling[i] = 0.0;
            }
            if self.at[i] < 0.0 || self.at[i] > end {
                self.target[i] = self.at[i].clamp(0.0, end);
                self.back[i] = Some(Anim { now: (self.at[i] - self.target[i]) as f32, vel: self.fling[i] * 0.3 });
                self.fling[i] = 0.0;
            } else {
                let to = self.at[i] + (self.fling[i] * FLICK) as f64;
                self.target[i] = if p.rubber { to } else { to.clamp(0.0, end) };
            }
        }
    }
    /// `None` leaves an axis alone.
    pub fn go(&mut self, p: &Props, to: [Option<f64>; 2], aim: Option<ScrollAim>) {
        for (i, to) in to.into_iter().enumerate() {
            if let Some(v) = to {
                self.target[i] = v.clamp(0.0, self.max(p, i));
                (self.fling[i], self.back[i], self.aim[i]) = (0.0, None, aim);
                if aim.is_none() {
                    self.at[i] = self.target[i];
                }
            }
        }
    }
    /// Keep the visible rows in place as content above changes.
    pub fn shift(&mut self, by: [f64; 2], prepended: bool) {
        for i in 0..2 {
            // Home and explicit jumps still reach the new start. A wheel, flick or key step
            // aimed at the old start stops there, even if a flick would have bounced past it.
            if prepended && self.aim[i] != Some(ScrollAim::Position) && by[i] > 0.0 {
                self.target[i] = self.target[i].max(0.0) + by[i];
            } else if self.target[i] > 0.0 || self.at[i] <= 0.0 {
                self.target[i] += by[i];
            }
            self.at[i] += by[i];
        }
    }
    /// The window has other pixels now, `k` for each of the old ones.
    pub fn rescale(&mut self, k: f32) {
        for v in [&mut self.at, &mut self.target, &mut self.end].into_iter().flatten() {
            *v *= k as f64;
        }
        for v in [&mut self.fling, &mut self.pivot, &mut self.drift].into_iter().flatten() {
            *v *= k;
        }
        for a in self.back.iter_mut().flatten() {
            (a.now, a.vel) = (a.now * k, a.vel * k);
        }
        self.ready = self.ready.map(|(a, b)| (a * k as f64, b * k as f64));
    }
    pub fn pan(&mut self, p: &Props, d: [f32; 2]) {
        for i in 0..2 {
            self.at[i] = (self.at[i] + d[i] as f64).clamp(0.0, self.max(p, i));
            (self.target[i], self.fling[i]) = (self.at[i], 0.0);
        }
    }

    /// Zooms so that the point `at` (from the area's corner) stays where it is.
    pub fn zoom_by(&mut self, p: &Props, by: f32, at: [f32; 2], glide: bool) {
        let Some((min, max)) = p.zoom else { return };
        self.pivot = at;
        self.zoom_to = (if glide { self.zoom_to } else { self.zoom } * by).clamp(min, max);
        if !glide {
            self.zoom_now(p, self.zoom_to);
        }
    }
    fn zoom_now(&mut self, p: &Props, z: f32) {
        let old = [0, 1].map(|i| (self.at[i] + self.pivot[i] as f64 - self.margin(p, i)) / self.zoom as f64);
        self.zoom = z;
        for i in 0..2 {
            self.at[i] = (old[i] * z as f64 - self.pivot[i] as f64 + self.margin(p, i)).clamp(0.0, self.max(p, i));
            (self.target[i], self.fling[i]) = (self.at[i], 0.0);
        }
    }

    /// Returns whether it still moves.
    pub fn advance(&mut self, p: &Props, dt: f32) -> bool {
        let mut moving = false;
        if (self.zoom / self.zoom_to - 1.0).abs() > 0.0005 {
            let z = self.zoom + (self.zoom_to - self.zoom) * (1.0 - (-dt / 0.06).exp());
            self.zoom_now(p, z);
            moving = true;
        } else if self.zoom != self.zoom_to {
            self.zoom_now(p, self.zoom_to);
        }
        if self.drift != [0.0; 2] {
            self.pan(p, self.drift.map(|v| v * dt));
            moving = true;
        }
        for i in 0..2 {
            if let Some(a) = &mut self.back[i] {
                moving |= a.step(Spring { response: 0.42, damping: 1.0 }, 0.0, 0.4, dt);
                self.at[i] = self.target[i] + a.now as f64;
                if a.now == 0.0 {
                    self.back[i] = None;
                }
                continue;
            }
            if self.touched && p.rubber {
                continue;
            }
            let d = self.target[i] - self.at[i];
            if d.abs() <= 0.4 {
                self.at[i] = self.target[i];
                self.fling[i] = 0.0;
                continue;
            }
            // Exponential approach: the first frame moves the most, so it feels immediate.
            let tau = if self.fling[i] != 0.0 { FLICK } else { WHEEL };
            let step = d * (1.0 - (-dt as f64 / tau as f64).exp());
            self.at[i] += step;
            moving = true;
            // A flick that reaches the end turns into a bounce.
            let end = self.max(p, i);
            if self.at[i] < 0.0 || self.at[i] > end {
                self.target[i] = self.at[i].clamp(0.0, end);
                self.back[i] = Some(Anim { now: (self.at[i] - self.target[i]) as f32, vel: (step / dt.max(0.001) as f64) as f32 });
                self.fling[i] = 0.0;
            }
        }
        moving
    }

    /// The position in whole pixels and the zoom, if the app does not know them yet.
    pub fn news(&mut self) -> Option<([f64; 2], f32)> {
        let now = (self.at.map(f64::round), self.zoom);
        (self.told.replace(now) != Some(now)).then_some(now)
    }

    // ---- Scrollbars ----

    pub fn wake_bars(&mut self, now: Instant) {
        self.seen = Some(now);
    }
    /// Tells the bars where the pointer is, seen from the area's corner. Returns whether that changes anything.
    pub fn point(&mut self, p: &Props, at: Option<[f32; 2]>, scale: f32, now: Instant) -> bool {
        let mut changed = false;
        for i in 0..2 {
            let near = at.is_some_and(|a| {
                let edge = if i == 0 { p.h - a[1] } else { p.w - a[0] };
                (0.0..GRAB * scale).contains(&edge)
            });
            let hover = near && self.max(p, i) > 0.0;
            changed |= std::mem::replace(&mut self.bars[i].hover, hover) != hover;
        }
        if at.is_some() && (0..2).any(|i| self.max(p, i) > 0.0) {
            changed |= self.bars.iter().any(|b| b.show < 1.0);
            self.seen = Some(now);
        }
        changed
    }
    /// Fades the bars. Returns whether they change right now, and when they next will.
    pub fn advance_bars(&mut self, p: &Props, dt: f32, now: Instant) -> (bool, Option<Instant>) {
        if p.bars != Bars::Auto {
            let show = (p.bars == Bars::Always) as u32 as f32;
            self.bars.iter_mut().for_each(|b| b.show = show);
            if show == 0.0 {
                return (false, None);
            }
        }
        let until = self.seen.map(|s| s + LINGER);
        let (mut moving, mut resting) = (false, false);
        for (i, b) in self.bars.iter_mut().enumerate() {
            let held = self.grabbed == Some(i) || b.hover;
            let on = held || until.is_some_and(|u| u > now);
            if p.bars == Bars::Auto {
                moving |= towards(&mut b.show, on, dt / if on { 0.08 } else { 0.3 });
                resting |= on && !held;
            }
            moving |= towards(&mut b.wide, held, dt / 0.12);
        }
        (moving, until.filter(|_| resting && !moving))
    }

    /// Start and length of the thumb, along an area that is `len` long on screen.
    fn thumb(&self, p: &Props, axis: usize, len: f32, scale: f32) -> (f32, f32) {
        let m = 4.0 * scale;
        let room = len - 2.0 * m;
        let part = view(p, axis) / self.content(p, axis).max(1.0);
        let end = self.max(p, axis).max(1.0);
        let over = if self.at[axis] < 0.0 { -self.at[axis] } else { (self.at[axis] - end).max(0.0) };
        let size = ((room as f64 * part) as f32).max(36.0 * scale).min(room.max(0.0));
        let size = (size - over as f32).max(12.0 * scale);
        (m + (room - size) * (self.at[axis] / end).clamp(0.0, 1.0) as f32, size)
    }
    /// If the bar was hit: where on the thumb. `at` is relative to the area.
    pub fn grab(&self, p: &Props, axis: usize, at: [f32; 2], size: [f32; 2], scale: f32) -> Option<f32> {
        let edge = size[1 - axis] - at[1 - axis];
        if self.max(p, axis) <= 0.0 || edge > GRAB * scale || self.bars[axis].show < 0.05 {
            return None;
        }
        let (start, len) = self.thumb(p, axis, size[axis], scale);
        Some(if (start..start + len).contains(&at[axis]) { at[axis] - start } else { len / 2.0 })
    }
    pub fn drag_thumb(&mut self, p: &Props, axis: usize, start: f32, len: f32, scale: f32) {
        let (_, size) = self.thumb(p, axis, len, scale);
        let m = 4.0 * scale;
        let part = ((start - m) / (len - 2.0 * m - size).max(1.0)).clamp(0.0, 1.0);
        self.at[axis] = part as f64 * self.max(p, axis);
        (self.target[axis], self.fling[axis], self.back[axis]) = (self.at[axis], 0.0, None);
    }
    /// What to draw for a bar, in an area at `s` (x0 y0 x1 y1) on screen.
    pub fn bar(&self, p: &Props, axis: usize, s: [f32; 4], scale: f32) -> Option<Shape> {
        let b = &self.bars[axis];
        if b.show <= 0.0 || self.max(p, axis) <= 0.0 {
            return None;
        }
        let (at, len) = self.thumb(p, axis, s[axis + 2] - s[axis], scale);
        let w = (4.0 + 4.0 * b.wide) * scale;
        let m = 3.0 * scale;
        let rect = if axis == 1 { [s[2] - w - m, s[1] + at, w, len] } else { [s[0] + at, s[3] - w - m, len, w] };
        let strong = if self.grabbed == Some(axis) { 0.85 } else { 0.5 + 0.2 * b.wide };
        let fade = |c: Color, a: f32| c.a(a * b.show).0;
        Some(Shape { rect, radii: [w / 2.0; 4], colors: [fade(rgb(0x8A8F98), strong); 4], ..Default::default() })
    }
}

fn towards(v: &mut f32, on: bool, by: f32) -> bool {
    let to = on as u32 as f32;
    if *v == to {
        return false;
    }
    *v = if on { (*v + by).min(1.0) } else { (*v - by).max(0.0) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Props {
        Props { w: 100.0, h: 100.0, scroll: Some((0.0, 1000.0)), ..Default::default() }
    }
    fn run(s: &mut Scroll, p: &Props, secs: f32) {
        for _ in 0..(secs * 240.0) as usize {
            s.advance(p, 1.0 / 240.0);
        }
    }

    #[test]
    fn a_flick_goes_on_at_the_finger_s_speed() {
        let (p, mut s) = (area(), Scroll::default());
        for _ in 0..20 {
            s.finger(&p, [0.0, 4.0], 0.004, 9000.0);
        }
        let at = s.at[1];
        s.lift(&p, false);
        s.advance(&p, 0.004);
        let first = s.at[1] - at;
        assert!((first - 4.0).abs() < 0.2, "{first}");
        run(&mut s, &p, 3.0);
        assert_eq!(s.at[1], s.target[1]);
        assert!(s.at[1] > at + 250.0);
    }

    #[test]
    fn a_wheel_can_reverse_a_keyboard_step() {
        let (p, mut s) = (area(), Scroll::default());
        s.go(&p, [None, Some(100.0)], None);
        s.go(&p, [None, Some(0.0)], Some(ScrollAim::Step));
        s.advance(&p, 0.01);
        let at = s.at[1];
        s.wheel(&p, [0.0, 10.0]);
        assert_eq!(s.target[1], at + 10.0);
    }

    #[test]
    fn a_flick_stops_at_the_old_start_when_older_rows_arrive() {
        for rubber in [false, true] {
            let mut p = Props { rubber, ..area() };
            let mut s = Scroll::default();
            s.go(&p, [None, Some(100.0)], None);
            s.finger(&p, [0.0, -20.0], 0.01, 9000.0);
            s.lift(&p, false);
            assert!(s.at[1] > 0.0 && s.target[1] <= 0.0);
            p.scroll = Some((0.0, 1500.0));
            s.shift([0.0, 500.0], true);
            run(&mut s, &p, 3.0);
            assert_eq!(s.at[1], 500.0);
        }
    }

    #[test]
    fn the_end_resists_and_springs_back() {
        let (p, mut s) = (Props { rubber: true, ..area() }, Scroll::default());
        for _ in 0..50 {
            s.finger(&p, [0.0, -10.0], 0.004, 9000.0);
        }
        assert!(s.at[1] < -20.0 && s.at[1] > -50.0, "{}", s.at[1]);
        s.lift(&p, true);
        run(&mut s, &p, 1.5);
        assert_eq!(s.at[1], 0.0);
        // A flick into the end goes past it and comes back.
        for _ in 0..20 {
            s.finger(&p, [0.0, 20.0], 0.004, 9000.0);
        }
        s.lift(&p, false);
        let mut most = 0.0f64;
        for _ in 0..500 {
            s.advance(&p, 1.0 / 240.0);
            most = most.max(s.at[1]);
        }
        assert!(most > 910.0 && s.at[1] == 900.0, "{most} {}", s.at[1]);
        let (p, mut s) = (area(), Scroll::default());
        s.finger(&p, [0.0, -10.0], 0.004, 9000.0);
        assert_eq!(s.at[1], 0.0);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let p = Props { w: 100.0, h: 100.0, scroll: Some((400.0, 400.0)), zoom: Some((0.1, 8.0)), ..Default::default() };
        let mut s = Scroll::default();
        s.pan(&p, [100.0, 50.0]);
        s.zoom_by(&p, 2.0, [30.0, 40.0], false);
        // (100 + 30) / 1 == (at + 30) / 2
        assert_eq!(s.at, [230.0, 140.0]);
        s.zoom_by(&p, 0.05, [0.0, 0.0], false);
        assert!(s.at == [0.0; 2] && (s.margin(&p, 0) - 30.0).abs() < 0.001);
    }

    #[test]
    fn bars_show_up_and_fade_away() {
        let (p, mut s, now) = (area(), Scroll::default(), Instant::now());
        assert!(s.bar(&p, 1, [0.0, 0.0, 100.0, 100.0], 1.0).is_none());
        s.wake_bars(now);
        for _ in 0..30 {
            s.advance_bars(&p, 0.01, now);
        }
        assert_eq!(s.advance_bars(&p, 0.01, now), (false, Some(now + LINGER)));
        let thin = s.bar(&p, 1, [0.0, 0.0, 100.0, 100.0], 1.0).unwrap().rect[2];
        assert!(s.point(&p, Some([95.0, 50.0]), 1.0, now));
        for _ in 0..30 {
            s.advance_bars(&p, 0.01, now + LINGER * 2);
        }
        assert!(s.bar(&p, 1, [0.0, 0.0, 100.0, 100.0], 1.0).unwrap().rect[2] > thin);
        s.point(&p, None, 1.0, now);
        for _ in 0..60 {
            s.advance_bars(&p, 0.01, now + LINGER * 2);
        }
        assert!(s.bar(&p, 1, [0.0, 0.0, 100.0, 100.0], 1.0).is_none());
    }
}
