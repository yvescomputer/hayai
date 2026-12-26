//! Fields for text and numbers, and the rows that give them a name.

use super::*;
use crate::{input::*, scene::Cursor};
use std::ops::RangeInclusive;

/// Makes a field of `input`, `editor` or `number` look like one of the kit.
fn dress(el: El, lines: bool) -> El {
    let now = control(el, |t, _| t.ink);
    fit(el, move |t| {
        let (n, p) = (now.get(), t.size.field_pad);
        let pad = |i: usize| p + n.room[i];
        if !lines {
            return Room { h: t.size.control[n.scale as usize].into(), pad: [pad(0), 0.0, pad(1), 0.0], ..Default::default() };
        }
        let up = (t.size.control[1] - t.text.control.size * t.text.body.line) / 2.0;
        Room { pad: [pad(0), up, pad(1), up], ..Default::default() }
    });
    typed(el, move |t| if lines { Words { size: t.text.control.size, ..t.text.body } } else { Words { weight: t.text.body.weight, tracking: 0.0, ..button::sized(t.text.control, now.get().scale) } });
    inked(el, |t| t.ink);
    let e = el.editing();
    effect(move || {
        let wrong = e.error().is_some();
        change(now, |n| n.state.bad = wrong);
        el.semantics(|s| s.invalid = wrong);
    });
    effect(move || {
        let t = theme();
        el.hint_color(t.faint).caret(t.accent.fill, 1.5).selection_bg(t.selection);
    });
    // It shows the focus itself.
    wear(el, move |t| t.face(Part::Field, now.get().state)).focus_ring(false)
}

/// A line of text. Everything `input` can do works here too: `.hint()`, `.validate()`, `.format()`, `.password()`, `.on_submit()`.
/// `.icon(..)` and `.trailing(..)` put something into it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn text_field(text: impl Into<TextBuffer>) -> El {
    dress(input(text).min_w(60.0), false)
}

/// Text of several lines. It grows from 3 lines to 8, then scrolls: `.lines(..)` changes that.
#[cfg_attr(feature = "dev", track_caller)]
pub fn text_area(text: impl Into<TextBuffer>) -> El {
    dress(editor(text).lines(3, 8), true)
}

/// A field to search with: Escape and a small button empty it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn search_field(text: Signal<String>) -> El {
    let clear = field_button(icons::CLOSE, |t| t.names.clear, move || text.set(String::new()));
    text_field(text).icon(icons::SEARCH).trailing(clear.visible(move || text.with(|t| !t.is_empty()))).hint(|| theme().names.search).on_key(move |k| {
        let some = k.key == Key::Escape && text.with(|t| !t.is_empty());
        if some && k.down {
            text.set(String::new());
        }
        some
    })
}

/// A number: typed, stepped with the arrow keys or the small buttons, or dragged sideways.
#[cfg_attr(feature = "dev", track_caller)]
pub fn number_field(value: Signal<f64>, limits: RangeInclusive<f64>, step: f64) -> El {
    let (min, max) = (*limits.start(), *limits.end());
    let el = dress(number(value, limits, step).tabular().min_w(60.0), false);
    let go = move |by: f64| move || {
        let v = value.peek() + by * step;
        value.set(((v * 1e9).round() / 1e9).clamp(min, max));
    };
    let half = |b: El, off: f64| fit(b, |t| Room { w: (t.size.icon + 4.0).into(), h: ((t.size.control[1] - 6.0) / 2.0).into(), ..Default::default() }).disabled(move || value.get() == off);
    put_into_field(el, col().children([
        half(field_button(icons::UP, |t| t.names.more, go(1.0)), max), half(field_button(icons::DOWN, |t| t.names.less, go(-1.0)), min),
    ]), 1, true)
}

/// A small button in a field, which keeps the focus while it is pressed.
fn field_button(svg: &str, name: impl Fn(&Tokens) -> &'static str + 'static, f: impl Fn() + 'static) -> El {
    let el = row().center().cursor(Cursor::Arrow).skip_tab().keep_focus().label(move || name(&theme()));
    let now = control(el, |t, _| t.dim);
    fit(el, |t| square(t.size.control[1] - 10.0));
    wear(el, move |t| Face { radius: (t.radius.control - 5.0).max(0.0), scale: 1.0, ..t.face(Part::Button(Kind::Quiet), now.get().state) });
    // The field is not to take the press for one on its text.
    el.on_event(|e| matches!(e, Event::Down(_) | Event::Up(_))).on_click(f).child(glyph(svg, |t| t.dim))
}

/// A name above a field and room below for `.help(..)` or what is wrong. Takes the error of a field with `validate` by itself.
#[cfg_attr(feature = "dev", track_caller)]
pub fn labelled<M>(name: impl Prop<String, M>, el: El) -> El {
    let (help, error) = (signal(String::new()), signal(None::<String>));
    let caption = inked(typed(text(name), |t| t.text.label), |t| t.ink);
    el.labelled_by(caption);
    let field = el.is_field();
    if field {
        let e = el.editing();
        effect(move || error.set(e.error()));
        caption.on_event(move |e| {
            // Next to a field, its name is part of what can be pressed.
            let hit = matches!(e, Event::Down(_));
            if hit {
                el.focus();
            }
            hit
        });
    }
    let below = move || error.get().or_else(|| Some(help.get()).filter(|h| !h.is_empty()));
    let out = fit(col().children([caption, el]), |t| Room { gap: t.size.gap * 0.75, ..Default::default() });
    out.ext(|e| e.kit = Some(Rc::new(Control { now: signal(Now::default()), ink: Rc::new(|t, _| t.ink), notes: Some((help, error)), back: Default::default() })));
    effect(move || {
        let words = below().unwrap_or_default();
        el.semantics(|s| s.description = Some(words).filter(|w| !w.is_empty()));
    });
    out.child_if(move || below().is_some(), move || {
        let words = typed(text(move || below().unwrap_or_default()), |t| t.text.note);
        inked(words, move |t| if error.get().is_some() { t.bad.ink } else { t.dim }).live(Say::Polite).enter(crate::motion::Motion::FADE.up(-3.0))
    })
}

impl El {
    /// A few words below a `labelled` field that say what belongs there.
    pub fn help<M>(self, words: impl Prop<String, M>) -> El {
        let notes = of(self).and_then(|c| c.notes).expect("`help` is for `labelled` of hayai::kit");
        words.bind(move |w| notes.0.set(w));
        self
    }
    /// What is wrong, below a `labelled` field, instead of its help. `None`: nothing.
    pub fn problem<M>(self, words: impl Prop<Option<String>, M>) -> El {
        let notes = of(self).and_then(|c| c.notes).expect("`problem` is for `labelled` of hayai::kit");
        words.bind(move |w: Option<String>| {
            // The second child is what it is about.
            let bad = w.is_some();
            ui(|u| u.n(self.0).children.get(1).copied()).map(El).filter(|e| of(*e).is_some()).map(|e| e.invalid(bad));
            notes.1.set(w);
        });
        self
    }
}

/// A line of a settings page: what it is about, and at the end the control that sets it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn setting(name: impl Into<String>, about: impl Into<String>, control: El) -> El {
    let (about, name) = (about.into(), inked(typed(text(name.into()), |t| t.text.label), |t| t.ink));
    control.labelled_by(name);
    let mut words = vec![name];
    if !about.is_empty() {
        control.describe(about.clone());
        words.push(note(about));
    }
    fit(row().align(Align::Center).justify(Justify::Between), |t| Room { gap: t.size.space, ..Default::default() }).children([col().grow().gap(1.0).children(words), control])
}
