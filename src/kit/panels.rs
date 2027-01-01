//! What asks for all attention: dialogs, alerts, sheets. And popups, which do not.

use super::*;
use crate::{app::Side, input::*, motion::Motion};
use std::cell::Cell;

type Click = Rc<dyn Fn()>;

/// A dialog being put together. Made by [`modal`], [`alert`] or [`sheet`], ends with `open`.
#[must_use = "call `open` to show it"]
pub struct Modal {
    title: String,
    about: String,
    icon: Option<(String, Mood)>,
    body: Option<Box<dyn FnOnce() -> El>>,
    actions: Vec<(String, Kind, Click)>,
    ready: Option<Box<dyn FnOnce(Signal<bool>)>>,
    width: Option<f32>,
    side: Option<Side>,
    alert: bool,
    closed: Option<Click>,
}

/// A dialog in the middle of the window, for something that has to be finished first:
///
/// ```no_run
/// # use hayai::{*, kit::*};
/// # let name = signal(String::new());
/// modal("Rename").body(move || labelled("Name", text_field(name))).ready(move || name.with(|n| !n.is_empty()))
///     .cancel().action("Rename", move || println!("{}", name.get())).open();
/// ```
/// Enter runs the action, Escape and a click outside close it.
pub fn modal(title: impl Into<String>) -> Modal {
    Modal { title: title.into(), about: String::new(), icon: None, body: None, actions: vec![], ready: None, width: None, side: None, alert: false, closed: None }
}
/// A question or a message that needs an answer. A click outside does not close it.
pub fn alert(title: impl Into<String>, about: impl Into<String>) -> Modal {
    Modal { alert: true, ..modal(title).about(about) }
}
/// A dialog that slides in from an edge of the window, for things that need room while the rest stays in sight.
pub fn sheet(side: Side, title: impl Into<String>) -> Modal {
    Modal { side: Some(side), ..modal(title) }
}

impl Modal {
    /// Words below the title.
    pub fn about(self, words: impl Into<String>) -> Modal {
        Modal { about: words.into(), ..self }
    }
    /// An icon above the title, in the colour of a mood.
    pub fn icon(self, svg: &str, mood: Mood) -> Modal {
        Modal { icon: Some((svg.into(), mood)), ..self }
    }
    /// What it is about. Scrolls when there is not enough room.
    pub fn body(self, build: impl FnOnce() -> El + 'static) -> Modal {
        Modal { body: Some(Box::new(build)), ..self }
    }
    /// How wide it is, or how high a sheet from above or below is.
    pub fn width(self, width: f32) -> Modal {
        Modal { width: Some(width), ..self }
    }
    /// A button that closes it and does nothing else.
    pub fn cancel(self) -> Modal {
        let name = theme().names.cancel;
        self.button(name, Kind::Plain, || ())
    }
    /// The button for what most people will want to do. It closes the dialog first, then runs `f`.
    pub fn action(self, name: impl Into<String>, f: impl Fn() + 'static) -> Modal {
        self.button(name, Kind::Primary, f)
    }
    /// The same for what cannot be undone. Enter does not press it by itself.
    pub fn danger(self, name: impl Into<String>, f: impl Fn() + 'static) -> Modal {
        self.button(name, Kind::Danger, f)
    }
    /// One more button.
    pub fn button(mut self, name: impl Into<String>, kind: Kind, f: impl Fn() + 'static) -> Modal {
        self.actions.push((name.into(), kind, Rc::new(f)));
        self
    }
    /// The action can only be pressed while this is true.
    pub fn ready<M>(self, on: impl Prop<bool, M> + 'static) -> Modal {
        Modal { ready: Some(Box::new(move |s| on.bind(move |v| s.set(v)))), ..self }
    }
    /// Called when it is gone, whatever closed it.
    pub fn on_close(self, f: impl Fn() + 'static) -> Modal {
        Modal { closed: Some(Rc::new(f)), ..self }
    }

    /// Shows it above the window that is in use.
    pub fn open(self) -> Overlay {
        untrack(|| self.put_up())
    }
    fn put_up(mut self) -> Overlay {
        let t = theme();
        let me: Rc<Cell<Option<Overlay>>> = Rc::default();
        let (side, closed) = (self.side, self.closed.take());
        let place = overlay(Anchor::Window).modal(t.shade).on_close(move || if let Some(f) = &closed { f() });
        let place = if self.alert { place.stays() } else { place };
        let place = match side {
            None => place.margin(24.0).motion(Motion::FADE.up(10.0).scale(0.97).spring(Spring { response: 0.3, damping: 0.86 })),
            Some(s) => {
                let far = self.width.unwrap_or(400.0).max(400.0) + 60.0;
                let (at, from) = match s {
                    Side::Left => ((Align::Start, Align::Stretch), (-far, 0.0)),
                    Side::Right => ((Align::End, Align::Stretch), (far, 0.0)),
                    Side::Above => ((Align::Center, Align::Start), (0.0, -far)),
                    Side::Below => ((Align::Center, Align::End), (0.0, far)),
                };
                // On Windows they are part of the edge, elsewhere they float in front of it.
                place.within(at.0, at.1).margin(if t.look == Look::Fluent { 0.0 } else { 10.0 }).motion(Motion::NONE.at(from.0, from.1).spring(Spring { response: 0.36, damping: 1.0 }))
            }
        };
        let m = me.clone();
        let o = place.open(move || self.build(m));
        me.set(Some(o));
        o
    }

    fn build(self, me: Rc<Cell<Option<Overlay>>>) -> El {
        let close = move || if let Some(o) = me.get() { o.close() };
        let close: Click = Rc::new(close);
        let t = theme();
        let upright = !matches!(self.side, Some(Side::Above | Side::Below));
        let el = wear(col().role(if self.alert { Role::AlertDialog } else { Role::Dialog }).focus_ring(false), move |t| t.face(Part::Dialog, State::default()));
        match (upright, self.width) {
            (true, w) => el.w(w.unwrap_or(match (self.side, self.alert) { (Some(_), _) => 400.0, (_, true) => 360.0, _ => 440.0 })),
            (false, None) => el.w(720.0),
            (false, Some(h)) => el.w(720.0).h(h),
        };
        let around = |t: &Tokens| match t.look {
            Look::Fluent => 24.0,
            Look::Mac => 20.0,
            _ => t.size.card_pad + 2.0,
        };
        let sides = |e: El, top: f32, bottom: f32| fit(e, move |t| Room { pad: [around(t), top, around(t), bottom], ..Default::default() });
        // Mac and Windows give all buttons the same width; Windows has the one that matters first.
        let (wide, turned) = (self.side.is_none() && wide_look(t.look), t.look == Look::Fluent);
        let centered = self.alert && !wide_look(t.look) && self.icon.is_some();

        let name = heading(self.title.clone()).text_align(if centered { 0.5 } else { 0.0 });
        el.labelled_by(name);
        let mut head = vec![];
        if let Some((svg, mood)) = &self.icon {
            let mood = *mood;
            let i = inked(icon(svg).size(22.0, 22.0), move |t| t.mood(mood).ink);
            let spot = wear(row().center().size(44.0, 44.0).align_self(if centered { Align::Center } else { Align::Start }), move |t| Face { radius: if t.radius.control == 0.0 { 0.0 } else { 14.0 }, ..Face::new(t.mood(mood).soft, t.ink, 14.0) });
            head.push(spot.child(i));
            head.push(col().h(6.0));
        }
        head.push(name);
        if !self.about.is_empty() {
            let words = inked(typed(text(self.about.clone()), |t| Words { size: t.text.control.size, ..t.text.body }), |t| if t.look == Look::Fluent { t.ink } else { t.dim });
            el.describe(self.about.clone());
            head.push(words.text_align(if centered { 0.5 } else { 0.0 }));
        }
        let pad = around(&t);
        el.child(sides(col().gap(4.0), pad, if self.body.is_some() { 14.0 } else { 6.0 }).children(head));

        let ready = signal(true);
        if let Some(bind) = self.ready {
            bind(ready);
        }
        let mut main = None;
        let mut buttons: Vec<(El, bool)> = self.actions.into_iter().map(|(name, kind, f)| {
            let c = close.clone();
            let run: Click = Rc::new(move || {
                c();
                f()
            });
            let r = run.clone();
            let b = button(name, move || r());
            change(b.control("action").now, |n| n.kind = kind);
            if kind == Kind::Primary {
                b.disabled(move || !ready.get());
                main = Some(run);
            }
            let b = if t.look == Look::Mac { b.large() } else { b };
            (if wide { b.grow().w(0.0) } else { b.min_w(76.0) }, kind != Kind::Plain)
        }).collect();
        if turned {
            buttons.reverse();
        }
        // Without anything else to use, the harmless button has the keyboard.
        let first = buttons.iter().find(|b| !b.1).or(buttons.first()).map(|b| b.0);
        if let Some(build) = self.body {
            let inside = build();
            el.child(sides(col().scroll().contain_scroll().shrink(1.0), 4.0, 8.0).child(inside));
            if self.side.is_some() {
                el.child(col().grow());
            }
        } else if let Some(b) = first {
            b.autofocus();
        }
        if !buttons.is_empty() {
            let foot = row().justify(Justify::End).gap(8.0).mirror(|| theme().rtl).children(buttons.into_iter().map(|b| b.0));
            // Windows has a band of its own for them.
            if t.face(Part::Foot, State::default()).fill != Fill::CLEAR {
                let line = col().h(1.0).pin(Some(0.0), Some(0.0), Some(0.0), None).bg(|| theme().face(Part::Foot, State::default()).line.1);
                let r = (t.face(Part::Dialog, State::default()).radius - 1.0).max(0.0);
                let band = wear(col(), |t| Face { line: Face::NONE.line, ..t.face(Part::Foot, State::default()) }).radius_each(0.0, 0.0, r, r).pin(Some(1.0), Some(0.0), Some(1.0), Some(1.0));
                el.child(col().h(pad - 12.0));
                el.child(sides(col(), pad, pad).children([band, line, foot]));
            } else {
                el.child(sides(col(), 12.0, pad).child(foot));
            }
        } else {
            el.child(col().h(pad));
        }
        if self.side.is_some() {
            let c = close.clone();
            // Last, so that the keyboard starts with what matters.
            let x = icon_button(icons::CLOSE, t.names.close, move || c());
            el.child(row().pin(None, Some(pad - 7.0), Some(12.0), None).mirror(|| theme().rtl).child(x));
        }
        el.on_key(move |k| {
            if k.mods != Mods::default() {
                return false;
            }
            match (k.key, &main) {
                (Key::Escape, _) => if k.down { close() },
                (Key::Enter, Some(f)) => if k.down && !k.repeat && ready.peek() { f() },
                _ => return false,
            }
            true
        })
    }
}

/// Buttons share the width, and words start at the left also in questions.
fn wide_look(l: Look) -> bool {
    matches!(l, Look::Mac | Look::Fluent)
}

impl El {
    /// A panel next to this element with anything in it, while `open` is true:
    /// `button("Filter", move || open.set(true)).popup(open, Side::Below, || col().children([..]))`
    pub fn popup(self, open: Signal<bool>, side: Side, build: impl Fn() -> El + 'static) -> El {
        self.popup_at(open, side, Align::Center, build)
    }
    /// The same with its edge along that of the element: where the reading starts for `Align::Start`.
    pub(super) fn popup_at(self, open: Signal<bool>, side: Side, align: Align, build: impl Fn() -> El + 'static) -> El {
        let from = move || match align {
            Align::Start if theme().rtl => Align::End,
            a => a,
        };
        self.popover(open, move |p| p.side(side).align(from()).gap(8.0), move || {
            let el = fit(col().role(Role::Dialog).labelled_by(self), |t| Room { pad: [t.size.card_pad * 0.8; 4], gap: t.size.gap, ..Default::default() });
            wear(el, |t| t.face(Part::Popup, State::default())).child(build())
        })
    }
}
