//! What all components share: knowing what is happening to them, and putting on what the look says.

use super::*;
use crate::{input::*, scene::{NativeGlass, System}, text::{Dir, Font}};
use std::cell::Cell;

/// What a component knows about itself.
pub(crate) struct Control {
    pub now: Signal<Now>,
    /// Colour of what is in it.
    pub ink: Rc<dyn Fn(&Tokens, State) -> Color>,
    /// Text below it: a help and an error, for `labelled`.
    pub notes: Option<(Signal<String>, Signal<Option<String>>)>,
    /// A `back_button`, and when it is there.
    pub back: Cell<Option<Signal<bool>>>,
}
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct Now {
    pub state: State,
    pub kind: Kind,
    pub scale: Scale,
    /// Room for what lies in a field, at its start and end.
    pub room: [f32; 2],
}
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Scale {
    Small,
    #[default]
    Regular,
    Large,
}

/// Called by `El::disabled`.
pub(crate) fn disabled(el: El, on: bool) {
    if let Some(c) = of(el) {
        change(c.now, |n| n.state.disabled = on);
    }
}
pub(super) fn of(el: El) -> Option<Rc<Control>> {
    ui(|u| u.n(el.0).ext.as_ref()?.kit.clone())
}

/// Tells readers only if something is different.
pub(super) fn change(s: Signal<Now>, f: impl FnOnce(&mut Now)) {
    let mut n = s.peek();
    f(&mut n);
    s.set(n);
}

/// Makes a component of an element: from now on it knows when it is hovered, pressed, focused and disabled.
pub(super) fn control(el: El, ink: impl Fn(&Tokens, State) -> Color + 'static) -> Signal<Now> {
    let (now, look) = (signal(Now::default()), super::now());
    el.on_hover(move |on| change(now, |n| n.state.hover = on)).on_focus(move |on| {
        if on {
            // The ring belongs to the look of what it is around.
            set_focus_ring(look.peek().ring);
        }
        change(now, |n| n.state.focus = on)
    });
    let pressed = move |on| change(now, |n| n.state.press = on);
    el.ext(|e| {
        e.on_press.push(Rc::new(pressed));
        e.kit = Some(Rc::new(Control { now, ink: Rc::new(ink), notes: None, back: Cell::new(None) }));
    });
    now
}

/// Keeps a value up to date until somebody else changes it: from then on it is theirs. `last` is what was put there,
/// `Some(None)` once it is theirs.
fn keep<T: PartialEq + Copy>(have: &mut T, last: &mut Option<Option<T>>, new: T) -> bool {
    let ours = last.is_none_or(|l| l == Some(*have));
    *last = Some(ours.then_some(new));
    let changed = ours && *have != new;
    if changed {
        *have = new;
    }
    changed
}

/// Draws an element as `face` says, now and whenever that changes. What the app sets on it afterwards stays.
pub(super) fn wear(el: El, face: impl Fn(&Tokens) -> Face + 'static) -> El {
    let (mut fill, mut radii, mut smooth, mut border, mut shadow, mut more) = (None, None, None, None, None, None);
    let (mut opacity, mut scale, mut material, mut native) = (None, None, None, false);
    let wash: Cell<Option<El>> = Cell::new(None);
    effect(move || {
        let t = theme();
        let mut f = face(&t);
        if f.native {
            f.material = f.material.map(|m| system_material(m, t.dark));
        }
        let line = (f.line.0 > 0.0 && (f.line.1, f.line.2) != (Color::CLEAR, Color::CLEAR)).then_some(f.line);
        ui(|u| {
            let n = &mut u.nodes[el.0 as usize];
            let mut f_now = n.fill();
            let mut put = keep(&mut f_now, &mut fill, f.fill);
            if put {
                n.set_fill(f_now);
            }
            let mut r_now = n.radii();
            if keep(&mut r_now, &mut radii, [f.radius; 4]) {
                n.set_radii(r_now);
                put = true;
            }
            put |= keep(&mut n.smoothing, &mut smooth, t.smooth);
            let mut b_now = n.border();
            if keep(&mut b_now, &mut border, line) {
                n.set_border(b_now);
                put = true;
            }
            let mut s_now = n.shadow();
            if keep(&mut s_now, &mut shadow, f.shadow) {
                n.set_shadow(s_now);
                put = true;
            }
            if more.is_some() || f.far.is_some() || f.inner.is_some() || f.foot.is_some() {
                let list = &mut n.ext().shadows;
                let kinds = [Falls::Out, Falls::In, Falls::Edge];
                let mut have = kinds.map(|k| list.iter().find(|s| s.0 == k).map(|s| s.1));
                if keep(&mut have, &mut more, [f.far, f.inner, f.foot.map(|(w, c)| tokens::shade(c, -w, 0.0))]) {
                    *list = have.into_iter().zip(kinds).filter_map(|(s, k)| Some((k, s?))).collect();
                    put = true;
                }
            }
            if put {
                u.mark_paint(el.0);
            }
            if (f.opacity, f.scale, f.material) != (1.0, 1.0, None) || opacity.is_some() {
                u.ensure_layer(el.0);
                let p = &mut u.nodes[el.0 as usize].layer.as_mut().unwrap().1;
                p.spring = p.spring.or(Some(t.moves.quick));
                if std::mem::replace(&mut native, f.native) != f.native {
                    p.system = f.native.then(|| System::Glass(NativeGlass::default()));
                    u.mark_props(el.0);
                }
                let p = &mut u.nodes[el.0 as usize].layer.as_mut().unwrap().1;
                if keep(&mut p.opacity, &mut opacity, f.opacity) | keep(&mut p.scale, &mut scale, f.scale) | keep(&mut p.material, &mut material, f.material) {
                    u.mark_props(el.0);
                    if f.material.is_some() {
                        u.mark_paint(el.0);
                    }
                }
            }
        });
        // Made when it is first needed, and only seen or unseen afterwards.
        let on = f.wash.0 >> 24 != 0;
        let w = wash.get().or_else(|| on.then(|| {
            let w = col().fill().click_through().spring(t.moves.quick).enter(crate::motion::Motion::FADE.spring(t.moves.quick));
            wash.set(Some(w));
            el.layer().child(w);
            w
        }));
        if let Some(w) = w {
            if on {
                let (r, smooth) = ui(|u| (u.n(el.0).radii(), u.n(el.0).smoothing));
                w.bg(f.wash).radius_each(r[0], r[1], r[2], r[3]).smooth(smooth);
            }
            w.opacity(if on { 1.0 } else { 0.0 });
        }
    });
    el
}

/// The lengths of a component.
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) struct Room {
    pub w: Len,
    pub h: Len,
    pub pad: [f32; 4],
    pub gap: f32,
}
pub(super) fn fit(el: El, f: impl Fn(&Tokens) -> Room + 'static) -> El {
    let (mut w, mut h, mut pad, mut gap) = (None, None, None, None);
    effect(move || {
        let t = theme();
        let f = f(&t);
        ui(|u| el.style_in(u, |s| {
            s.mirror = t.rtl;
            keep(&mut s.w, &mut w, crate::ui::PLen::from_len(f.w));
            keep(&mut s.h, &mut h, crate::ui::PLen::from_len(f.h));
            keep(&mut s.pad, &mut pad, f.pad);
            keep(&mut s.gap, &mut gap, [f.gap; 2]);
        }));
    });
    el
}
pub(super) fn square(v: f32) -> Room {
    Room { w: v.into(), h: v.into(), ..Default::default() }
}

/// How a text or field is set, except for its colour.
pub(super) fn typed(el: El, f: impl Fn(&Tokens) -> Words + 'static) -> El {
    typed_in(el, |t| t.font, f)
}
pub(super) fn typed_in(el: El, family: impl Fn(&Tokens) -> Font + 'static, f: impl Fn(&Tokens) -> Words + 'static) -> El {
    let (mut size, mut weight, mut line, mut tracking, mut font, mut dir) = (None, None, None, None, None, None);
    effect(move || {
        let t = theme();
        let (w, family) = (f(&t), family(&t));
        el.set_text(|s| {
            // Words of any language start at the right there.
            keep(&mut s.dir, &mut dir, if t.rtl { Dir::Rtl } else { Dir::Auto }) | keep(&mut s.size, &mut size, w.size) | keep(&mut s.weight, &mut weight, w.weight) | keep(&mut s.line_height, &mut line, w.line)
                | keep(&mut s.tracking, &mut tracking, w.tracking) | keep(&mut s.font, &mut font, family)
        });
    });
    el
}
/// The colour of a text or an icon.
pub(super) fn inked(el: El, f: impl Fn(&Tokens) -> Color + 'static) -> El {
    let (mut last, mut last_own) = (None, None);
    effect(move || {
        let c = f(&theme());
        ui(|u| {
            let n = &mut u.nodes[el.0 as usize];
            let changed = match n.text {
                Some(t) => keep(&mut u.nodes.text_of_mut(Some(t)).unwrap().1.color, &mut last, c),
                None => keep(&mut n.ext().color, &mut last_own, Some(c)),
            };
            if changed {
                u.mark_paint(el.0);
            }
        });
    });
    el
}

/// An icon as large as the look wants icons to be.
pub(super) fn glyph(svg: &str, f: impl Fn(&Tokens) -> Color + 'static) -> El {
    inked(fit(icon(svg), |t| square(t.size.icon)), f).shrink(0.0)
}

/// Handles left and right as seen, so that in right-to-left looks they change places.
pub(super) fn step_of(k: &KeyEvent, rtl: bool) -> Option<f64> {
    let big = if k.mods.shift { 10.0 } else { 1.0 };
    let v = match k.key {
        Key::Right if rtl => -1.0,
        Key::Left if rtl => 1.0,
        Key::Right | Key::Up => 1.0,
        Key::Left | Key::Down => -1.0,
        Key::PageUp => return Some(10.0),
        Key::PageDown => return Some(-10.0),
        Key::Home => return Some(f64::NEG_INFINITY),
        Key::End => return Some(f64::INFINITY),
        _ => return None,
    };
    Some(v * big)
}

impl El {
    pub(super) fn control(self, what: &str) -> Rc<Control> {
        of(self).unwrap_or_else(|| panic!("`{what}` is for components of hayai::kit"))
    }
    fn kind(self, k: Kind, what: &str) -> El {
        change(self.control(what).now, |n| n.kind = k);
        self
    }
    /// Sets anything on an element from the look, again whenever the look changes: `el.themed(|e, t| { e.radius(t.radius.card); })`
    pub fn themed(self, f: impl Fn(El, &Tokens) + 'static) -> El {
        effect(move || f(self, &theme()));
        self
    }
    /// A button for what most people will want to do here. One per place.
    pub fn primary(self) -> El {
        self.kind(Kind::Primary, "primary")
    }
    /// A button for what cannot be undone.
    pub fn danger(self) -> El {
        self.kind(Kind::Danger, "danger")
    }
    /// A button that shows its area only under the pointer.
    pub fn quiet(self) -> El {
        self.kind(Kind::Quiet, "quiet")
    }
    /// Smaller than usual: buttons, fields, segments, selects.
    pub fn small(self) -> El {
        change(self.control("small").now, |n| n.scale = Scale::Small);
        self
    }
    /// Larger than usual: buttons, fields, segments, selects.
    pub fn large(self) -> El {
        change(self.control("large").now, |n| n.scale = Scale::Large);
        self
    }
    /// Marks the value of a component as wrong. Fields with `validate` do so themselves.
    pub fn invalid<M>(self, on: impl Prop<bool, M>) -> El {
        let now = self.control("invalid").now;
        on.bind(move |v| {
            change(now, |n| n.state.bad = v);
            self.semantics(|s| s.invalid = v);
        });
        self
    }
    /// An icon at the start of a button, link or field, in its colour.
    pub fn icon(self, svg: &str) -> El {
        let c = self.control("icon");
        let (now, ink, field) = (c.now, c.ink.clone(), self.is_field());
        let i = glyph(svg, move |t| if field { t.faint } else { ink(t, now.get().state) });
        if field { put_into_field(self, i, 0, false) } else { self.child_first(i) }
    }
    /// Something at the end of a button or field, such as a key or a unit.
    pub fn trailing(self, el: El) -> El {
        if self.is_field() { put_into_field(self, el, 1, of(el).is_some()) } else { self.child(el) }
    }
}

/// Pins something into a field and keeps the text clear of it. `side`: 0 start, 1 end. Buttons fill the field's height.
pub(super) fn put_into_field(field: El, el: El, side: usize, button: bool) -> El {
    let now = field.control("icon").now;
    let slot = row().align(Align::Center).layer().child(el);
    let size = slot.measured();
    effect(move || {
        let t = theme();
        let pad = t.size.field_pad;
        let edge = if button { (t.size.control[1] - size.get().1) / 2.0 } else { pad };
        slot.pin((side == 0).then_some(edge), None, (side == 1).then_some(edge), None).cursor(crate::scene::Cursor::Arrow);
        change(now, |n| n.room[side] = size.get().0 + if button { 0.0 } else { t.size.gap });
    });
    field.child(slot)
}
