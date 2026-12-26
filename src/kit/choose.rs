//! On or off, and one of a few: switches, checkboxes, radio buttons, segments.

use super::*;
use crate::scene::Cursor;

/// A switch. Can be clicked and dragged. Name it with `.label("..")`, or put it into a `setting`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn toggle(on: Signal<bool>) -> El {
    let el = row().align(Align::Center).shrink(0.0).cursor(Cursor::Arrow).role(Role::Switch).checked(on);
    let now = control(el, |t, _| t.ink);
    let state = move || State { on: on.get(), ..now.get().state };
    fit(el, |t| Room { w: t.size.switch.0.into(), h: t.size.switch.1.into(), ..Default::default() });
    wear(el, move |t| t.face(Part::Switch, state()));
    let knob = wear(col(), move |t| t.face(Part::Knob, state())).layer();
    effect(move || {
        let (t, s) = (theme(), state());
        let z = t.size;
        let (w, h) = s.pick(z.knob[0], z.knob[1], z.knob[2]);
        // Bigger knobs grow around the middle of the one at rest, but stay inside at the outer edge.
        let gap = z.knob_gap - (h - z.knob[0].1) / 2.0;
        let x = if s.on { z.switch.0 - gap - w } else { gap };
        knob.size(w, h).pin(Some(x), None, None, None).glide(t.moves.slide);
    });
    // The way it was pushed counts, not where it was let go exactly.
    el.on_drag(Axis::X, move |d| match d.phase {
        Phase::Start => change(now, |n| n.state.press = true),
        Phase::Move if d.dx.abs() > 8.0 => on.set((d.dx > 0.0) != theme().rtl),
        Phase::Move => {}
        _ => change(now, |n| n.state.press = false),
    });
    el.on_click(move || on.update(|v| *v = !*v)).child(knob)
}

/// A checkbox with its text. `.mixed(..)` for one that stands for several.
#[cfg_attr(feature = "dev", track_caller)]
pub fn checkbox<M>(on: Signal<bool>, words: impl Prop<String, M>) -> El {
    let (el, now) = line_of(Role::Checkbox, words);
    el.checked(on).on_click(move || on.update(|v| *v = !*v));
    let state = move || State { on: on.get(), ..now.get().state };
    let mark = move |svg: &str, show: Signal<bool>| {
        let clip = fit(col(), |t| Room { h: (t.size.check * 0.72).into(), ..Default::default() }).clip();
        let i = inked(fit(icon(svg), |t| square(t.size.check * 0.72)), move |t| t.face(Part::Check, State { on: true, ..state() }).ink);
        // Drawn from its start to its end, by uncovering it.
        effect(move || {
            let (t, on) = (theme(), show.get());
            clip.w(if on { t.size.check * 0.72 } else { 0.0 }).glide(if on { t.moves.pop.calm() } else { t.moves.quick }).spring(t.moves.quick).opacity(if on { 1.0 } else { 0.0 });
        });
        fit(row().fill().align(Align::Center), |t| Room { pad: [t.size.check * 0.14, 0.0, 0.0, 0.0], ..Default::default() }).child(clip.child(i))
    };
    let (some, all) = (memo(move || now.get().state.mixed), memo(move || on.get() && !now.get().state.mixed));
    let square_ = wear(fit(col(), |t| square(t.size.check)).shrink(0.0), move |t| unfaded(t.face(Part::Check, state())));
    el.child_first(square_.children([mark(icons::CHECK, all), mark(icons::MINUS, some)]))
}

/// A row that is one control: something small, then words. Fades as a whole while disabled.
fn line_of<M>(role: Role, words: impl Prop<String, M>) -> (El, Signal<Now>) {
    let el = row().align(Align::Center).cursor(Cursor::Arrow).role(role).hug();
    let now = control(el, |t, _| t.ink);
    fit(el, |t| Room { gap: t.size.gap, pad: [0.0, 3.0, 0.0, 3.0], ..Default::default() }).radius(5.0);
    wear(el, move |t| Face { opacity: t.face(Part::Check, now.get().state).opacity, radius: t.radius.small, ..Face::NONE });
    let words = inked(typed(text(words), |t| Words { line: 1.4, ..t.text.body }), move |t| if now.get().state.disabled { t.off } else { t.ink });
    (el.child(words), now)
}
fn unfaded(f: Face) -> Face {
    Face { opacity: 1.0, ..f }
}

impl El {
    /// A checkbox that is neither on nor off, because it stands for several that differ.
    pub fn mixed<M>(self, on: impl Prop<bool, M>) -> El {
        let c = of(self).expect("`mixed` is for checkboxes of hayai::kit");
        on.bind(move |v| {
            change(c.now, |n| n.state.mixed = v);
            self.semantics(|s| s.mixed = v);
        });
        self
    }
}

/// One of a few, all of them visible: `radios(size, [(Size::S, "Small"), (Size::L, "Large")])`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn radios<T: PartialEq + Clone + 'static, S: Into<String>>(choice: Signal<T>, options: impl IntoIterator<Item = (T, S)>) -> El {
    let el = fit(col().role(Role::RadioGroup), |t| Room { gap: t.size.gap * 0.5, ..Default::default() });
    el.children(options.into_iter().map(|(value, words)| {
        let (el, now) = line_of(Role::Radio, words.into());
        let v = value.clone();
        let on = memo(move || choice.with(|c| *c == v));
        let state = move || State { on: on.get(), ..now.get().state };
        let dot = wear(col(), move |t| {
            let f = t.face(Part::Radio, state());
            Face::new(f.ink, f.ink, ROUND)
        }).layer();
        effect(move || {
            let (t, s) = (theme(), state());
            let [rest, hover, press] = t.size.dot;
            dot.size(rest, rest).spring(t.moves.pop).scale(if s.on { s.pick(rest, hover, press) / rest } else { 0.0 }).opacity(if s.on { 1.0 } else { 0.0 });
        });
        let ring = wear(fit(row().center(), |t| square(t.size.check)).shrink(0.0), move |t| unfaded(t.face(Part::Radio, state())));
        el.checked(on).on_click(move || choice.update(|c| *c = value.clone())).child_first(ring.child(dot))
    }))
}

/// One of a few next to each other, for views and modes. The area behind the chosen one glides.
#[cfg_attr(feature = "dev", track_caller)]
pub fn segmented<T: PartialEq + Clone + 'static, S: Into<String>>(choice: Signal<T>, options: impl IntoIterator<Item = (T, S)>) -> El {
    let el = row().role(Role::RadioGroup).shrink(0.0).hug();
    let now = control(el, |t, _| t.ink);
    fit(el, move |t| Room { h: t.size.control[now.get().scale as usize].into(), pad: [t.size.segment_gap; 4], ..Default::default() });
    wear(el, move |t| t.face(Part::Segments, State { press: false, hover: false, ..now.get().state }));
    let options: Vec<(T, String)> = options.into_iter().map(|(v, s)| (v, s.into())).collect();
    let values: Vec<T> = options.iter().map(|o| o.0.clone()).collect();
    let chosen = memo(move || choice.with(|c| values.iter().position(|v| v == c)));
    let parts: Vec<El> = options.into_iter().enumerate().map(|(i, (value, words))| {
        let el = row().center().grow().role(Role::Radio).cursor(Cursor::Arrow).checked(move || chosen.get() == Some(i));
        let own = control(el, |t, _| t.ink);
        fit(el, move |t| {
            let p = t.size.pad * [0.7, 1.0, 1.2][now.get().scale as usize];
            Room { pad: [p, 0.0, p, 0.0], ..Default::default() }
        });
        wear(el, |t| Face { radius: (t.radius.control - t.size.segment_gap).max(0.0), ..Face::NONE });
        let words = inked(typed(text(words).one_line(), move |t| {
            let w = button::sized(t.text.control, now.get().scale);
            Words { weight: if t.ways.strong && chosen.get() == Some(i) { 700.0 } else { w.weight }, ..w }
        }), move |t| {
            let on = chosen.get() == Some(i);
            let part = if on { Part::Segment } else { Part::Segments };
            let f = t.face(part, State { on, ..now.get().state });
            if !on && own.get().state.hover && !now.get().state.disabled { t.ink } else { f.ink }
        });
        el.on_click(move || choice.update(|c| *c = value.clone())).disabled(move || now.get().state.disabled).child(words)
    }).collect();
    // Follows the chosen part, wherever the layout puts it.
    let lit = wear(col(), move |t| unfaded(t.face(Part::Segment, State { on: true, ..now.get().state }))).click_through().layer().visible(false);
    let sizes: Vec<Signal<(f32, f32)>> = parts.iter().map(|p| p.measured()).collect();
    effect(move || {
        let t = theme();
        let Some(i) = chosen.get() else {
            lit.visible(false);
            return;
        };
        let g = t.size.segment_gap;
        let before: f32 = sizes[..i].iter().map(|s| s.get().0).sum();
        let (own, h) = sizes[i].get();
        lit.size(own, h).pin(Some(g + before), None, None, None).glide(t.moves.slide.calm()).visible(own > 0.0);
    });
    el.child(lit).children(parts)
}
