//! Buttons.

use super::*;

/// A button that calls `f`. `.primary()`, `.danger()`, `.quiet()` say what it is for, `.icon(..)` puts an icon in front,
/// `.loading(..)` shows that it is at work, `.small()` and `.large()` change its size.
#[cfg_attr(feature = "dev", track_caller)]
pub fn button<M>(words: impl Prop<String, M>, f: impl Fn() + 'static) -> El {
    let (el, now) = base(f, Kind::Plain, |t, n| Room { h: t.size.control[n.scale as usize].into(), pad: side_pad(t, n), gap: t.size.gap * 0.875, ..Default::default() });
    let label = typed(text(words).one_line(), move |t| sized(t.text.control, now.get().scale));
    el.child(inked(label, move |t| ink(t, now.get())))
}

/// A square button that shows only an icon. `name` is what it does, for screen readers, and shown when the pointer rests on it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn icon_button(svg: &str, name: impl Into<String>, f: impl Fn() + 'static) -> El {
    let (el, now) = base(f, Kind::Quiet, |t, n| square(t.size.control[n.scale as usize]));
    let name: String = name.into();
    el.label(name.clone()).tooltip(name).child(glyph(svg, move |t| ink(t, now.get())))
}

fn side_pad(t: &Tokens, n: Now) -> [f32; 4] {
    let p = t.size.pad * [0.75, 1.0, 1.25][n.scale as usize];
    [p, 0.0, p, 0.0]
}
pub(super) fn sized(w: Words, s: Scale) -> Words {
    Words { size: w.size + [-1.0, 0.0, 1.0][s as usize], ..w }
}
fn ink(t: &Tokens, n: Now) -> Color {
    t.face(Part::Button(n.kind), State { busy: false, ..n.state }).ink.a(if n.state.busy { 0.0 } else { 1.0 })
}

fn base(f: impl Fn() + 'static, kind: Kind, size: impl Fn(&Tokens, Now) -> Room + 'static) -> (El, Signal<Now>) {
    let el = row().center().hug().shrink(0.0).cursor(crate::scene::Cursor::Arrow);
    let slot: Rc<OnceCell<Signal<Now>>> = Rc::default();
    let s = slot.clone();
    let now = control(el, move |t, state| ink(t, Now { state, ..s.get().unwrap().get() }));
    _ = slot.set(now);
    change(now, |n| n.kind = kind);
    fit(el, move |t| size(t, now.get()));
    wear(el, move |t| {
        let n = now.get();
        let f = t.face(Part::Button(n.kind), n.state);
        if n.scale == Scale::Large { Face { radius: t.radius.large, ..f } } else { f }
    });
    let f = carry(move |()| f());
    (el.on_click(move || if !now.peek().state.busy { f(()) }), now)
}

impl El {
    /// The button is at work: a spinner takes the place of its words, it keeps its size and takes no clicks.
    pub fn loading<M>(self, on: impl Prop<bool, M>) -> El {
        let c = of(self).expect("`loading` is for buttons of hayai::kit");
        let (now, ink) = (c.now, c.ink.clone());
        on.bind(move |v| {
            change(now, |n| n.state.busy = v);
            self.semantics(|s| s.busy = v);
        });
        self.child_if(move || now.get().state.busy, move || {
            let ink = ink.clone();
            let turning = progress::spinner_in(move |t| ink(t, State { busy: false, ..now.get().state }).a(1.0));
            // In the middle, on top of the words that are not seen meanwhile.
            row().fill().center().click_through().child(turning)
        })
    }
}
