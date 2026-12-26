//! What is under way: bars, rings, spinners, and shapes where something will be.

use super::*;
use crate::{system::system, motion::{Ease, Keys, Motion}, ui::{Cap, Path, Stroke}};

/// How far something is, 0 to 1. `None` while nobody knows: `progress(move || total.get().map(|t| done.get() / t))`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn progress<M>(part: impl Prop<Option<f32>, M>) -> El {
    let value = follow(part);
    let el = fit(col(), |t| Room { h: t.size.progress.into(), ..Default::default() }).clip().role(Role::Progress);
    let groove = wear(fit(col().fill(), |t| Room { h: t.size.track.into(), ..Default::default() }), |t| t.face(Part::Groove, State::default()));
    effect(move || {
        let z = theme().size;
        groove.pin(Some(0.0), Some((z.progress - z.track) / 2.0), Some(0.0), None);
    });
    let bar = wear(col().fill(), |t| t.face(Part::Bar, State::default())).layer();
    let (room, known) = (el.measured(), memo(move || value.get().is_some()));
    effect(move || {
        let (t, w) = (theme(), room.get().0);
        if known.get() {
            // The bar is as long as the groove and pushed out of it by what is missing.
            let missing = (value.get().unwrap_or(0.0) - 1.0) * w;
            bar.stop_playing().spring(t.moves.slide.calm()).offset((if t.rtl { -missing } else { missing }, 0.0));
        } else if calm() {
            // Breathes instead.
            bar.offset((0.0, 0.0)).play(Keys::from(Motion::FADE).ease(1.0, Ease::InOut, Motion::NONE).ease(1.0, Ease::InOut, Motion::FADE).forever());
        } else if w > 0.0 {
            // A piece of the bar that runs through.
            bar.offset((0.0, 0.0)).play(Keys::from(Motion::NONE.at(-w, 0.0)).ease(1.3, Ease::InOut, Motion::NONE.at(w, 0.0)).wait(0.15).forever());
        }
    });
    tell(wear(el, |t| Face { radius: t.face(Part::Bar, State::default()).radius, ..Face::NONE }).children([groove, bar]), value)
}

/// The same as a ring.
#[cfg_attr(feature = "dev", track_caller)]
pub fn progress_ring<M>(part: impl Prop<Option<f32>, M>) -> El {
    let value = follow(part);
    let el = fit(row().center(), |t| square(t.size.control[2])).shrink(0.0).role(Role::Progress);
    let ring = canvas(move |p| {
        let (t, v) = (theme(), value.get());
        let (r, w) = (p.w().min(p.h()) / 2.0, (p.w() / 11.0).max(2.0));
        let bar = Color(t.face(Part::Bar, State::default()).fill.colors[0]);
        // Windows shows no groove.
        if t.ways.wait != Wait::Arc {
            p.ring(p.w() / 2.0, p.h() / 2.0, r, w, Color(t.face(Part::Groove, State::default()).fill.colors[0]));
        }
        let turn = v.unwrap_or(0.25).clamp(0.0, 1.0) * 360.0;
        if turn > 0.0 {
            p.stroke(&Path::new().arc(p.w() / 2.0, p.h() / 2.0, r - w / 2.0, -90.0, turn.min(359.99)), Stroke::new(w).cap(Cap::Round), bar);
        }
    }).fill().layer();
    effect(move || {
        let on = value.get().is_none();
        ring.props(|p| p.looping = on.then_some(Loop::Spin { period: 1.1 }));
    });
    tell(el.child(ring), value)
}

/// Less motion, now and when the desktop says so later.
pub(super) fn calm() -> bool {
    _ = system().reduced_motion.get();
    reduced_motion()
}
fn follow<M>(part: impl Prop<Option<f32>, M>) -> Signal<Option<f32>> {
    let s = signal(None);
    part.bind(move |v: Option<f32>| s.set(v.map(|v| v.clamp(0.0, 1.0))));
    s
}
/// What screen readers say about it.
fn tell(el: El, value: Signal<Option<f32>>) -> El {
    effect(move || {
        let v = value.get();
        el.semantics(|s| (s.busy, s.number) = (v.is_none(), v.map(|v| ((v * 100.0).round() as f64, 0.0, 100.0))));
    });
    el
}

/// Turns while something is at work that has no progress to show.
#[cfg_attr(feature = "dev", track_caller)]
pub fn spinner() -> El {
    let el = spinner_in(|t| if t.ways.wait == Wait::Arc { t.accent.fill } else { t.dim }).role(Role::Progress).semantics(|s| s.busy = true);
    el.label(|| theme().names.loading)
}
pub(super) fn spinner_in(ink: impl Fn(&Tokens) -> Color + 'static) -> El {
    let el = fit(col(), |t| square(t.size.icon)).shrink(0.0);
    let arc = canvas(move |p| {
        let t = theme();
        let (c, r) = (ink(&t), p.w() / 2.0);
        let w = (p.w() / 8.0).max(1.5);
        match t.ways.wait {
            Wait::Comet => {}
            Wait::Arc => return p.stroke(&Path::new().arc(r, r, r - w / 2.0, -90.0, 130.0), Stroke::new(w).cap(Cap::Round), c),
            Wait::Petals => {
                for i in 0..8 {
                    let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    let at = |d: f32| (r + sin * d, r - cos * d);
                    let line = Path::new().move_to(at(r * 0.52).0, at(r * 0.52).1).line_to(at(r - w / 2.0).0, at(r - w / 2.0).1);
                    p.stroke(&line, Stroke::new(w).cap(Cap::Round), c.a(c.f()[3] * (0.2 + i as f32 * 0.8 / 7.0)));
                }
                return;
            }
        }
        // A comet: the tail fades out behind the head.
        let tail = Fill::conic((0.5, 0.5), 0.0, &[(0.0, c.a(0.0)), (0.75, c), (1.0, c)]);
        p.stroke(&Path::new().arc(r, r, r - w / 2.0, -80.0, 270.0), Stroke::new(w).cap(Cap::Round), tail);
    });
    let arc = arc.fill().layer();
    effect(move || {
        let petals = theme().ways.wait == Wait::Petals;
        arc.stop_playing().props(|p| p.looping = (!petals).then_some(Loop::Spin { period: 0.8 }));
        if petals {
            // Not a turn, but one petal after the other. Nothing is drawn between the steps.
            let turned = |i: i32| Motion { rotate: i as f32 * 45.0, ..Motion::NONE };
            arc.play((1..=8).fold(Keys::from(turned(0)), |k, i| k.ease(0.1, Ease::Hold, turned(i))).forever());
        }
    });
    el.child(arc)
}

/// The shape of something that is still on its way: `skeleton().size(120.0, 14.0)`. A light runs over it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn skeleton() -> El {
    let el = wear(col().clip(), |t| t.face(Part::Skeleton, State::default())).semantics(|s| s.hidden = true);
    let shine = col().fill().bg(|| {
        let t = theme();
        let c = if t.dark { rgb(0xFFFFFF).a(0.07) } else { rgb(0xFFFFFF).a(0.6) };
        Fill::linear((0.0, 0.0), (1.0, 0.15), &[(0.0, c.a(0.0)), (0.5, c), (1.0, c.a(0.0))])
    }).layer();
    let room = el.measured();
    effect(move || {
        let w = room.get().0;
        let still = calm();
        shine.stop_playing().visible(!still);
        if w > 0.0 && !still {
            shine.play(Keys::from(Motion::NONE.at(-w, 0.0)).ease(1.4, Ease::InOut, Motion::NONE.at(w, 0.0)).wait(0.5).forever());
        }
    });
    el.child(shine)
}
