//! Movement that runs on the render thread: springs between looks, gliding to a new place or size,
//! coming and going, keyframes. The app only says what should happen; no frame needs it.

use crate::{
    base::{Loop, Spring, sane},
    scene::{Props, Shape},
};
use std::time::{Duration, Instant};

/// How an element differs from its normal look: where it comes from, goes to, or passes through.
///
/// `Motion::FADE.up(12.0).scale(0.96)` starts a little lower, smaller and invisible.
#[derive(Clone, Copy, PartialEq, Debug)]
#[must_use]
pub struct Motion {
    /// Logical pixels away from its place.
    pub x: f32,
    /// And down.
    pub y: f32,
    /// As a multiple of its size.
    pub scale: f32,
    /// Degrees.
    pub rotate: f32,
    /// Multiplies the element's own opacity.
    pub opacity: f32,
    /// How it gets back to its place.
    pub spring: Spring,
    /// Seconds to wait first.
    pub delay: f32,
    /// Whether it comes in at full speed and only slows down, instead of starting from standstill.
    pub swift: bool,
}

impl Motion {
    /// No difference at all.
    pub const NONE: Motion = Motion { x: 0.0, y: 0.0, scale: 1.0, rotate: 0.0, opacity: 1.0, spring: Spring::SNAPPY, delay: 0.0, swift: false };
    /// Invisible. What comes in with it starts at full speed, so that something of it is to be seen at once.
    pub const FADE: Motion = Motion { opacity: 0.0, swift: true, ..Motion::NONE };
    /// A short fade for pages and whatever else a click brings up: it can be read in the first picture.
    pub const APPEAR: Motion = Motion { opacity: 0.3, spring: Spring { response: 0.12, damping: 1.0 }, swift: true, ..Motion::NONE };
    /// This far from its place, to the right and down.
    pub const fn at(self, x: f32, y: f32) -> Motion {
        Motion { x, y, ..self }
    }
    /// Starts this much lower and moves up.
    pub const fn up(self, y: f32) -> Motion {
        Motion { y, ..self }
    }
    /// At a multiple of its size.
    pub const fn scale(self, scale: f32) -> Motion {
        Motion { scale, ..self }
    }
    /// Turned clockwise.
    pub const fn rotate(self, degrees: f32) -> Motion {
        Motion { rotate: degrees, ..self }
    }
    /// At a part of its opacity, 0 to 1.
    pub const fn opacity(self, opacity: f32) -> Motion {
        Motion { opacity, ..self }
    }
    /// Moves back with this spring.
    pub const fn spring(self, spring: Spring) -> Motion {
        Motion { spring, ..self }
    }
    /// Comes in at full speed and only slows down. From standstill, a spring shows next to nothing of what fades in for
    /// the first pictures. For `enter`; what leaves always starts from standstill.
    pub const fn swift(self) -> Motion {
        Motion { swift: true, ..self }
    }
    /// Waits this many seconds first. Growing delays let elements come in one after the other.
    pub const fn delay(self, seconds: f32) -> Motion {
        Motion { delay: seconds, ..self }
    }

    fn mix(a: &Motion, b: &Motion, k: f32) -> Motion {
        let m = |a: f32, b: f32| a + (b - a) * k;
        Motion { x: m(a.x, b.x), y: m(a.y, b.y), scale: m(a.scale, b.scale), rotate: m(a.rotate, b.rotate), opacity: m(a.opacity, b.opacity), ..*a }
    }
    /// Values for `Layer::anim` that look like this, for a layer that rests at `t`.
    pub(crate) fn over(&self, t: [f32; 5], scale: f32) -> [f32; 5] {
        let v = |v| sane(v, 1e6);
        [v(t[0] + self.x * scale), v(t[1] + self.y * scale), v(t[2] * self.scale), v(t[3] + self.rotate.to_radians()), v(t[4] * self.opacity)]
    }
}

/// Seconds that can be counted, whatever the app came up with.
fn sensible(seconds: f32) -> f32 {
    seconds.max(0.0).min(1e6)
}

/// How speed is spread over the way to a keyframe.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Ease {
    /// The same speed all the way.
    Linear,
    /// Starts slowly.
    In,
    /// Ends slowly.
    Out,
    /// Starts and ends slowly.
    #[default]
    InOut,
    /// Overshoots a little and comes back.
    Back,
    /// Stays, then jumps at the end.
    Hold,
}

impl Ease {
    fn at(self, t: f32) -> f32 {
        let u = 1.0 - t;
        match self {
            Ease::Linear => t,
            Ease::In => t * t * t,
            Ease::Out => 1.0 - u * u * u,
            Ease::InOut if t < 0.5 => 4.0 * t * t * t,
            Ease::InOut => 1.0 - 4.0 * u * u * u,
            Ease::Back => 1.0 + u * u * (1.70158 - 2.70158 * u),
            Ease::Hold => (t >= 1.0) as u32 as f32,
        }
    }
}

/// A movement through several looks, one after the other. See `El::play`.
///
/// `Keys::new().to(0.1, Motion::NONE.scale(1.2)).to(0.3, Motion::NONE)` pops once.
#[derive(Clone, PartialEq, Debug)]
#[must_use = "play it with `El::play`"]
pub struct Keys {
    from: Motion,
    steps: Vec<(f32, Ease, Motion)>,
    /// 0 is forever.
    times: u32,
    mirror: bool,
    delay: f32,
}

impl Default for Keys {
    fn default() -> Self {
        Keys::new()
    }
}

impl Keys {
    /// From the normal look, once.
    pub fn new() -> Keys {
        Keys { from: Motion::NONE, steps: vec![], times: 1, mirror: false, delay: 0.0 }
    }
    /// Starts from this look instead of the normal one.
    pub fn from(m: Motion) -> Keys {
        Keys { from: m, ..Keys::new() }
    }
    /// Reaches `m` after this many more seconds.
    pub fn to(self, seconds: f32, m: Motion) -> Keys {
        self.ease(seconds, Ease::InOut, m)
    }
    /// Like `to`, with another way to get there.
    pub fn ease(mut self, seconds: f32, ease: Ease, m: Motion) -> Keys {
        self.steps.push((sensible(seconds), ease, m));
        self
    }
    /// Stays as it is for a while.
    pub fn wait(self, seconds: f32) -> Keys {
        let last = self.steps.last().map_or(self.from, |s| s.2);
        self.ease(seconds, Ease::Linear, last)
    }
    /// Plays this many times.
    pub fn times(self, n: u32) -> Keys {
        Keys { times: n.max(1), ..self }
    }
    /// Plays until `El::stop_playing`.
    pub fn forever(self) -> Keys {
        Keys { times: 0, ..self }
    }
    /// Every second round runs backwards.
    pub fn mirror(self) -> Keys {
        Keys { mirror: true, ..self }
    }
    /// Waits this many seconds before the first round.
    pub fn delay(self, seconds: f32) -> Keys {
        Keys { delay: sensible(seconds), ..self }
    }
    fn round(&self) -> f32 {
        self.steps.iter().map(|s| s.0).sum()
    }
    /// How long it all takes. None if it never ends.
    pub fn seconds(&self) -> Option<f32> {
        (self.times > 0).then(|| self.delay + self.round() * self.times as f32)
    }
    /// The look at a time, or None once it is over.
    pub(crate) fn at(&self, t: f64) -> Option<Motion> {
        if t < self.delay as f64 {
            return Some(self.from);
        }
        let (n, mut t, round) = self.turn(t)?;
        if self.mirror && n % 2 == 1 {
            t = round - t;
        }
        let mut from = &self.from;
        for (d, ease, m) in &self.steps {
            if t < *d {
                return Some(Motion::mix(from, m, ease.at(t / d)));
            }
            t -= d;
            from = m;
        }
        Some(*from)
    }
    /// Which round it is, how far into it, and how long rounds are. None after the last one.
    fn turn(&self, t: f64) -> Option<(u64, f32, f32)> {
        let (t, round) = (t - self.delay as f64, self.round().max(0.0001));
        let n = (t / round as f64) as u64;
        (self.times == 0 || n < self.times as u64).then_some((n, (t - n as f64 * round as f64) as f32, round))
    }
    /// For how many seconds nothing changes from `t` on. None once it is over, or while it moves.
    fn still(&self, t: f64) -> Option<f32> {
        if t < self.delay as f64 {
            return Some((self.delay as f64 - t) as f32);
        }
        if self.mirror {
            return None;
        }
        let (mut t, mut from, mut sum) = (self.turn(t)?.1, &self.from, 0.0);
        for (d, ease, m) in &self.steps {
            let same = m == from || *ease == Ease::Hold;
            if same && (t < *d || sum > 0.0) {
                sum += d - t.max(0.0);
            } else if t < *d {
                return (sum > 0.0).then_some(sum);
            }
            (t, from) = (t - d, m);
        }
        (sum > 0.0).then_some(sum)
    }
}

/// Keyframes that are being played.
pub(crate) struct Play {
    pub keys: std::sync::Arc<Keys>,
    /// How long they have been running.
    pub at: f64,
}
impl Play {
    pub fn new(keys: std::sync::Arc<Keys>) -> Play {
        Play { keys, at: 0.0 }
    }
}

impl Spring {
    /// Roughly how many seconds it takes until nobody sees it move any more.
    pub fn seconds(self) -> f32 {
        let z = self.damping.clamp(0.05, 1.0);
        (self.response / z * if z > 0.9 { 1.5 } else { 1.1 }).max(0.0).min(60.0)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Anim {
    pub now: f32,
    pub vel: f32,
}

impl Anim {
    pub fn at(now: f32) -> Anim {
        Anim { now, vel: 0.0 }
    }
    /// Moves towards `t`. Returns whether it still moves.
    #[inline(always)]
    pub fn step(&mut self, s: Spring, t: f32, eps: f32, dt: f32) -> bool {
        // Numbers that make no sense would never arrive.
        if (self.now - t).abs() <= eps && self.vel.abs() <= eps * 10.0 || !(self.now - t).is_finite() {
            *self = Anim::at(t);
            return false;
        }
        s.step(&mut self.now, &mut self.vel, t, dt);
        true
    }
}

/// What a layer's springs aim for: offset x, offset y, scale, rotation, opacity.
pub(crate) fn targets(p: &Props) -> [f32; 5] {
    [p.dx, p.dy, p.scale, p.rotate, p.opacity]
}

/// A layer on its way to a new place or size: how much is missing in x, y, width and height.
#[derive(Default)]
pub(crate) struct Glide {
    pub off: [Anim; 4],
    /// Usually 0. While flying to another element: the way there.
    pub to: [f32; 4],
    /// Came from another place on screen, and is in front of everything on its way.
    pub flying: bool,
}

/// The movement of one layer.
#[derive(Default)]
pub(crate) struct Moves {
    pub anim: [Anim; 5],
    /// Used instead of the layer's own spring until it rests, for coming and going.
    pub how: Option<Spring>,
    /// Seconds before anything starts to move.
    pub hold: f32,
    /// Nothing was drawn since then, because nothing changes for a while or it is out of view.
    asleep: Option<Instant>,
    /// It goes on for ever but rests, because nobody could see it.
    pub unseen: bool,
    pub glide: Option<Box<Glide>>,
    pub play: Option<Play>,
    /// While following the pointer: where its middle was when that began, and how far it is pulled now.
    pub held: Option<[f32; 2]>,
    pub pulled: [f32; 2],
    /// Starts on top of this place on screen, or flies there.
    pub from: Option<[f32; 4]>,
    pub to: Option<[f32; 4]>,
}

impl Moves {
    pub fn rest(&mut self, p: &Props) {
        self.anim = targets(p).map(Anim::at);
        self.how = None;
    }
    pub fn flies(&self) -> bool {
        self.from.is_some() || self.glide.as_ref().is_some_and(|g| g.flying)
    }
    pub fn missing(&self) -> [f32; 4] {
        self.glide.as_ref().map_or([0.0; 4], |g| g.off.map(|a| a.now))
    }
    /// The layer moved or changed its size: keep it where it is and let it glide.
    pub fn moved(&mut self, by: [f32; 4]) {
        if by.iter().any(|v| v.abs() > 0.01) {
            let g = self.glide.get_or_insert_default();
            for (a, d) in g.off.iter_mut().zip(by) {
                a.now += d;
            }
        }
    }
    /// Returns whether anything still moves, and when something that stands still goes on. With `calm`, only
    /// opacity takes its time. What never ends rests while it is not `seen`.
    pub fn advance(&mut self, p: &Props, dt: f32, calm: bool, seen: bool, now: Instant) -> (bool, Option<Instant>) {
        let passed = self.asleep.take().map_or(dt, |s| now.duration_since(s).as_secs_f32());
        let mut wait = f32::INFINITY;
        self.unseen = !seen && self.endless(p);
        let mut moving = seen && p.looping.is_some_and(|l| !calm || matches!(l, Loop::Spin { .. }));
        if let Some(k) = &mut self.play {
            k.at += passed as f64;
            if k.keys.at(k.at).is_none() {
                self.play = None;
                moving = true;
            } else if let Some(s) = k.keys.still(k.at).filter(|s| *s > 0.03) {
                wait = s;
            } else {
                moving |= seen || k.keys.times > 0;
            }
        }
        if self.hold > 0.0 {
            self.hold -= passed;
            if self.hold > 0.03 { wait = wait.min(self.hold) } else { moving = true }
        } else {
            moving |= self.springs(p, dt, calm);
        }
        if !moving && (self.play.is_some() || self.hold > 0.0) {
            self.asleep = Some(now);
        }
        (moving, wait.is_finite().then(|| now + Duration::from_secs_f32(wait.min(1e6))))
    }
    /// Never ends by itself.
    pub fn endless(&self, p: &Props) -> bool {
        p.looping.is_some() || self.play.as_ref().is_some_and(|k| k.keys.times == 0)
    }
    fn springs(&mut self, p: &Props, dt: f32, calm: bool) -> bool {
        let mut moving = false;
        if let Some(s) = self.how.or(p.spring) {
            let eps = [0.05, 0.05, 0.0005, 0.0005, 0.002];
            let mut any = false;
            for (i, (a, t)) in self.anim.iter_mut().zip(targets(p)).enumerate() {
                if calm && i < 4 {
                    *a = Anim::at(t);
                } else {
                    any |= a.step(s, t, eps[i], dt);
                }
            }
            if !any {
                self.how = None;
            }
            moving |= any;
        }
        if let Some(g) = &mut self.glide {
            let s = p.glide.unwrap_or(Spring::SMOOTH);
            let mut any = false;
            for (a, t) in g.off.iter_mut().zip(g.to) {
                if calm {
                    any |= a.now != t; // it is somewhere else, if only once
                    *a = Anim::at(t);
                } else {
                    any |= a.step(s, t, 0.05, dt);
                }
            }
            if !any && self.to.is_none() {
                self.glide = None;
            }
            moving |= any;
        }
        moving
    }
}

/// A layer's own boxes while its size is changing.
pub(crate) fn resized(s: &Shape, by: [f32; 2]) -> Shape {
    let mut s = *s;
    s.rect[2] = (s.rect[2] + by[0]).max(0.0);
    s.rect[3] = (s.rect[3] + by[1]).max(0.0);
    let max = s.rect[2].min(s.rect[3]) / 2.0;
    s.radii = s.radii.map(|r| r.min(max));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_pass_through_every_look() {
        let k = Keys::new().ease(1.0, Ease::Linear, Motion::NONE.at(10.0, 0.0)).wait(1.0).ease(1.0, Ease::Linear, Motion::FADE);
        assert_eq!(k.at(0.5).unwrap().x, 5.0);
        assert_eq!(k.at(1.5).unwrap().x, 10.0);
        assert_eq!(k.at(2.5).unwrap().opacity, 0.5);
        assert!(k.at(3.1).is_none());
        assert_eq!(k.seconds(), Some(3.0));
        let k = Keys::new().ease(1.0, Ease::Linear, Motion::NONE.at(10.0, 0.0)).mirror().forever().delay(1.0);
        assert_eq!(k.at(0.5).unwrap().x, 0.0);
        assert!((k.at(2.25).unwrap().x - 7.5).abs() < 0.001);
        assert!((k.at(3.25).unwrap().x - 2.5).abs() < 0.001);
        assert_eq!(k.seconds(), None);
    }

    #[test]
    fn nothing_is_drawn_while_keyframes_stand_still() {
        let k = Keys::new().wait(0.5).to(0.1, Motion::FADE).wait(0.3).to(0.1, Motion::NONE).times(2);
        let near = |t: f64, s: Option<f32>| assert!(match (k.still(t), s) { (Some(a), Some(b)) => (a - b).abs() < 0.001, (a, b) => a == b }, "{t}: {:?}", k.still(t));
        near(0.1, Some(0.4));
        near(0.55, None);
        near(0.7, Some(0.2));
        near(1.2, Some(0.3));
        near(2.1, None);
    }

    #[test]
    fn eases_start_and_end_where_they_should() {
        for e in [Ease::Linear, Ease::In, Ease::Out, Ease::InOut, Ease::Back, Ease::Hold] {
            assert!(e.at(0.0).abs() < 0.001 && (e.at(1.0) - 1.0).abs() < 0.001, "{e:?}");
        }
    }

    #[test]
    fn springs_rest_after_the_time_they_say() {
        for s in [Spring::SNAPPY, Spring::SMOOTH, Spring::BOUNCY] {
            let mut a = Anim::at(1.0);
            a.step(s, 0.0, 0.0001, s.seconds());
            assert!(a.now.abs() < 0.01, "{s:?} {}", a.now);
        }
    }
}
