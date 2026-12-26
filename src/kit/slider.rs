//! Sliders. While one is dragged the render thread moves its thumb, so it stays under the pointer even when the
//! app has no time; the app hears of every value on the way.

use super::*;
use crate::{input::*, scene::Cursor};
use std::{cell::Cell, ops::RangeInclusive};

/// A number between two others. `step` 0.0: any number. `slider(volume, 0.0..=100.0, 1.0).label("Volume")`
#[cfg_attr(feature = "dev", track_caller)]
pub fn slider(value: Signal<f64>, limits: RangeInclusive<f64>, step: f64) -> El {
    let el = track();
    let scale = Scale { min: *limits.start(), max: *limits.end(), step };
    let now = control(el, |t, _| t.ink);
    let (thumb, dot) = thumb(move || now.get().state);
    let bar = wear(col().fill(), move |t| t.face(Part::Bar, now.get().state)).layer();
    let room = el.measured();
    let held = Rc::new(Cell::new(None::<f32>));
    effect(move || {
        let (t, w) = (theme(), room.get().0);
        let at = scale.place(value.get(), w, &t);
        for (e, x) in [(thumb, at), (bar, bar_at(at, w, &t))] {
            e.offset((x, 0.0)).spring(t.moves.slide.calm());
        }
    });
    let set = move |v: f64| value.set(scale.near(v));
    el.role(Role::Slider).number(move || (value.get(), scale.min, scale.max)).semantics(|s| s.step = Some(scale.stride()));
    el.on_event(move |e| match e {
        Event::Down(p) if p.button == PointerButton::Left => {
            let (t, w) = (theme(), room.peek().0);
            let at = scale.place(value.peek(), w, &t) + t.size.thumb.0 / 2.0;
            // Taken by the thumb it keeps its distance to the pointer, elsewhere it comes to it.
            let off = if (p.x - at).abs() <= t.size.thumb.0 / 2.0 + 2.0 { p.x - at } else { 0.0 };
            held.set(Some(off));
            let from = (p.wx - (p.x - at) + off, p.wy);
            let end = w - t.size.thumb.0;
            slide_along(thumb, from, (0.0, end));
            slide_along(bar, from, (bar_at(0.0, w, &t), bar_at(end, w, &t)));
            change(now, |n| n.state.press = true);
            set(scale.value(p.x - off, w, &t));
            true
        }
        Event::Move(p) => {
            let Some(off) = held.get() else { return false };
            set(scale.value(p.x - off, room.peek().0, &theme()));
            true
        }
        Event::Up(_) | Event::Cancel => {
            if held.take().is_some() {
                let_go(thumb);
                let_go(bar);
                change(now, |n| n.state.press = false);
            }
            true
        }
        Event::Key(k) => scale.key(k, value.peek()).is_some_and(|v| { if k.down { set(v) } true }),
        Event::Assist(Assist::SetNumber(v)) => {
            set(*v);
            true
        }
        _ => false,
    });
    wear(el, move |t| Face { opacity: t.face(Part::Groove, now.get().state).opacity, radius: t.radius.small, ..Face::NONE });
    el.children([groove().child(bar), thumb.child(dot)])
}

/// Two numbers between two others, the first never larger than the second.
#[cfg_attr(feature = "dev", track_caller)]
pub fn range_slider(from: Signal<f64>, to: Signal<f64>, limits: RangeInclusive<f64>, step: f64) -> El {
    let el = track().role(Role::Group);
    let scale = Scale { min: *limits.start(), max: *limits.end(), step };
    let now = control(el, |t, _| t.ink);
    let room = el.measured();
    let ends = [from, to];
    // Which thumb is held.
    let held = signal(None::<(usize, f32)>);
    let set = move |i: usize, v: f64| {
        let v = scale.near(v);
        ends[i].set(if i == 0 { v.min(to.peek()) } else { v.max(from.peek()) });
    };
    let thumbs: Vec<(El, Signal<Now>)> = (0..2).map(|i| {
        let el = col();
        let own = control(el, |t, _| t.ink);
        let state = move || State { press: held.get().is_some_and(|h| h.0 == i), disabled: now.get().state.disabled, ..own.get().state };
        let (el, dot) = thumb_of(el, state);
        el.focusable().role(Role::Slider).label(move || if i == 0 { theme().names.smallest } else { theme().names.largest }).disabled(move || now.get().state.disabled)
            .number(move || (ends[i].get(), if i == 0 { scale.min } else { from.get() }, if i == 1 { scale.max } else { to.get() })).semantics(|s| s.step = Some(scale.stride()))
            .on_event(move |e| match e {
                Event::Key(k) => scale.key(k, ends[i].peek()).is_some_and(|v| { if k.down { set(i, v) } true }),
                Event::Assist(Assist::SetNumber(v)) => {
                    set(i, *v);
                    true
                }
                _ => false,
            });
        effect(move || {
            let t = theme();
            el.offset((scale.place(ends[i].get(), room.get().0, &t), 0.0)).spring(t.moves.slide.calm());
        });
        (el.child(dot), own)
    }).collect();
    let bar = wear(col(), move |t| t.face(Part::Bar, now.get().state)).layer();
    effect(move || {
        let (t, w) = (theme(), room.get().0);
        let [a, b] = ends.map(|e| scale.place(e.get(), w, &t) + t.size.thumb.0 / 2.0);
        let (a, b) = (a.min(b), a.max(b));
        bar.w(b - a).pin(Some(a), Some(0.0), None, Some(0.0));
        // Right behind the thumb while that is dragged, together with it when it moves by itself.
        ui(|u| {
            u.nodes[bar.0 as usize].layer.as_mut().unwrap().1.glide = held.get().is_none().then_some(t.moves.slide.calm());
            u.dirty_props.insert(bar.0);
        });
    });
    let [a, b] = [thumbs[0].0, thumbs[1].0];
    el.on_event(move |e| match e {
        Event::Down(p) if p.button == PointerButton::Left => {
            let (t, w) = (theme(), room.peek().0);
            let half = t.size.thumb.0 / 2.0;
            let at = ends.map(|e| scale.place(e.peek(), w, &t) + half);
            // The nearer one. On top of each other: the one that can go there.
            let far = at.map(|a| (p.x - a).abs());
            let i = if far[0] == far[1] { ((p.x > at[0]) != t.rtl) as usize } else { (far[1] < far[0]) as usize };
            let off = if far[i] <= half + 2.0 { p.x - at[i] } else { 0.0 };
            held.set(Some((i, off)));
            let other = at[1 - i] - half;
            let room = if (i == 0) != t.rtl { (0.0, other) } else { (other, w - 2.0 * half) };
            slide_along([a, b][i].z(1), (p.wx - (p.x - at[i]) + off, p.wy), room);
            [a, b][1 - i].z(0);
            [a, b][i].focus();
            set(i, scale.value(p.x - off, w, &t));
            true
        }
        Event::Move(p) => {
            let Some((i, off)) = held.peek() else { return false };
            set(i, scale.value(p.x - off, room.peek().0, &theme()));
            true
        }
        Event::Up(_) | Event::Cancel => {
            if let Some((i, _)) = held.peek() {
                let_go([a, b][i]);
                held.set(None);
            }
            true
        }
        _ => false,
    });
    wear(el, move |t| Face { opacity: t.face(Part::Groove, now.get().state).opacity, ..Face::NONE });
    el.children([groove().child(bar), a, b])
}

fn track() -> El {
    // Places in here are counted from the left, whichever way the language runs.
    col().focusable().cursor(Cursor::Arrow).min_w(80.0).h(|| theme().size.thumb.1.max(20.0))
}
fn groove() -> El {
    let g = wear(col(), |t| t.face(Part::Groove, State::default())).pin(Some(0.0), None, Some(0.0), None).clip();
    fit(g, |t| Room { h: t.size.groove.into(), ..Default::default() })
}
fn thumb(state: impl Fn() -> State + Clone + 'static) -> (El, El) {
    thumb_of(col(), state)
}
/// The thumb and the dot in it.
fn thumb_of(el: El, state: impl Fn() -> State + Clone + 'static) -> (El, El) {
    fit(el.center(), |t| Room { w: t.size.thumb.0.into(), h: t.size.thumb.1.into(), ..Default::default() }).pin(Some(0.0), None, None, None).layer();
    // Its place moves with one spring and its size with another.
    let (s, s2) = (state.clone(), state.clone());
    let body = wear(col().fill(), move |t| t.face(Part::Thumb, s()));
    let dot = wear(col(), move |t| t.face(Part::ThumbDot, s2()));
    effect(move || {
        let (t, s) = (theme(), state());
        let [rest, hover, press] = t.size.thumb_dot;
        let big = hover.max(rest);
        dot.visible(big > 0.0);
        if big > 0.0 {
            dot.size(big, big).spring(t.moves.slide.calm()).scale(s.pick(rest, hover, press) / big);
        }
    });
    (el.child(body), dot)
}

/// Numbers to places and back.
#[derive(Clone, Copy)]
struct Scale {
    min: f64,
    max: f64,
    step: f64,
}
impl Scale {
    /// Left edge of the thumb for a value, on a track of width `w`.
    fn place(&self, v: f64, w: f32, t: &Tokens) -> f32 {
        let p = if self.max > self.min { ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        (w - t.size.thumb.0).max(0.0) * if t.rtl { 1.0 - p } else { p }
    }
    /// The value whose thumb has its middle at `x`.
    fn value(&self, x: f32, w: f32, t: &Tokens) -> f64 {
        let p = ((x - t.size.thumb.0 / 2.0) / (w - t.size.thumb.0).max(1.0)).clamp(0.0, 1.0) as f64;
        self.min + if t.rtl { 1.0 - p } else { p } * (self.max - self.min)
    }
    /// The nearest value there is.
    fn near(&self, v: f64) -> f64 {
        let v = if self.step > 0.0 { self.min + ((v - self.min) / self.step).round() * self.step } else { v };
        // Without the dust that adding up steps leaves behind.
        ((v * 1e9).round() / 1e9).clamp(self.min, self.max)
    }
    fn stride(&self) -> f64 {
        if self.step > 0.0 { self.step } else { (self.max - self.min) / 100.0 }
    }
    /// Where a key leads.
    fn key(&self, k: &KeyEvent, v: f64) -> Option<f64> {
        if k.mods.ctrl || k.mods.alt || k.mods.meta {
            return None;
        }
        Some(match step_of(k, theme().rtl)? {
            f64::NEG_INFINITY => self.min,
            f64::INFINITY => self.max,
            n => v + n * self.stride(),
        })
    }
}

/// Where a key leads from a value, for whatever else holds a number.
pub(super) fn keyed(k: &KeyEvent, v: f64, limits: RangeInclusive<f64>, step: f64) -> Option<f64> {
    let s = Scale { min: *limits.start(), max: *limits.end(), step };
    s.key(k, v).map(|v| s.near(v))
}

/// How far the full bar is moved, so that it ends in the middle of the thumb.
fn bar_at(at: f32, w: f32, t: &Tokens) -> f32 {
    let middle = at + t.size.thumb.0 / 2.0;
    if t.rtl { middle } else { middle - w }
}
