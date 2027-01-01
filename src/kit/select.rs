//! One of many: a list that opens, with or without typing to find something in it.

use super::*;
use crate::{input::*, scene::Cursor, task::after, app::Side};
use std::time::Duration;

/// What can be chosen: values with their names. Made from arrays and lists of pairs, or a closure or signal of them.
#[derive(Clone)]
pub struct Choices<T>(Vec<(T, String)>);
impl<T, S: Into<String>, const N: usize> IntoProp<Choices<T>> for [(T, S); N] {
    fn into_prop(self) -> Choices<T> {
        Choices(self.into_iter().map(|(v, s)| (v, s.into())).collect())
    }
}
impl<T, S: Into<String>> IntoProp<Choices<T>> for Vec<(T, S)> {
    fn into_prop(self) -> Choices<T> {
        Choices(self.into_iter().map(|(v, s)| (v, s.into())).collect())
    }
}

/// The options, and which of them are shown in which order.
struct Options<T: 'static> {
    all: Signal<Rc<Vec<(T, String)>>>,
    shown: Signal<Rc<Vec<usize>>>,
    value: Signal<T>,
}
impl<T> Clone for Options<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Options<T> {}

impl<T: PartialEq + Clone> Options<T> {
    fn new<M>(value: Signal<T>, options: impl Prop<Choices<T>, M>) -> Options<T> {
        let (all, shown) = (signal(Rc::new(vec![])), signal(Rc::new(vec![])));
        options.bind(move |o| {
            shown.set(Rc::new((0..o.0.len()).collect()));
            all.update(|a| *a = Rc::new(o.0));
        });
        Options { all, shown, value }
    }
    fn chosen(&self) -> Option<usize> {
        self.all.with(|a| self.value.with(|v| a.iter().position(|o| o.0 == *v)))
    }
    fn name(&self, i: Option<usize>) -> String {
        self.all.with(|a| i.and_then(|i| a.get(i)).map(|o| o.1.clone()).unwrap_or_default())
    }
    fn pick(&self, i: usize) {
        if let Some(v) = self.all.peek().get(i).map(|o| o.0.clone()) {
            self.value.set(v);
        }
    }
    /// The option in a row of the list.
    fn at(&self, row: usize) -> Option<usize> {
        self.shown.with(|s| s.get(row).copied())
    }

    /// The list. `lit` is the row that Enter takes and where its element goes, for lists that do not have the focus themselves.
    fn panel(self, lit: Option<(Signal<usize>, Signal<Option<El>>)>, done: Rc<dyn Fn()>) -> El {
        let t = theme();
        let (size, pad) = (t.size.row, t.size.popup_pad);
        let count = move || self.shown.with(|s| s.len());
        let rows = list(count, size, move |i| {
            let el = row().align(Align::Center).role(Role::ListBoxOption).cursor(Cursor::Arrow).focus_ring(false);
            let now = control(el, |t, _| t.ink);
            let on = move || self.at(i).is_some() && self.at(i) == self.chosen();
            let here = lit.map(|(lit, _)| memo(move || lit.get() == i));
            let state = move || State { on: on(), focus: here.map_or_else(|| now.get().state.focus, |h| h.get()), hover: false, ..now.get().state };
            fit(el, |t| Room { pad: [t.size.field_pad - 2.0, 0.0, t.size.field_pad - 2.0, 0.0], gap: t.size.gap, ..Default::default() });
            wear(el, move |t| t.face(Part::Row, state()));
            // The pointer chooses when it moves, not when the list opens below it.
            el.on_event(move |e| {
                if let Event::Move(_) = e {
                    match lit {
                        Some(l) => l.0.set(i),
                        None if !now.peek().state.focus => _ = el.focus(),
                        None => {}
                    }
                }
                false
            });
            if let (Some(here), Some((_, at))) = (here, lit) {
                el.keep_focus();
                points_at(at, here, el);
            }
            let done = done.clone();
            let words = inked(typed(text(move || self.name(self.at(i))).one_line(), |t| Words { weight: t.text.body.weight, ..t.text.control }), move |t| t.face(Part::Row, state()).ink);
            let marked = move || if on() { 1.0 } else { 0.0 };
            // Where it stands depends on the look: before the words, behind them, or at the edge.
            let mark = move |tick: Tick, ink: fn(&Tokens, State) -> Color| glyph(icons::CHECK, move |t| ink(t, state())).opacity(marked).visible(move || theme().ways.tick == tick);
            let bar = wear(col().w(3.0).h(16.0), |t| Face::new(t.accent.fill, t.accent.on, ROUND)).pin(Some(0.0), None, None, None).opacity(marked).visible(|| theme().ways.tick == Tick::Bar);
            let (before, behind) = (mark(Tick::Start, |t, s| t.face(Part::Row, s).ink), mark(Tick::End, |t, _| t.accent.ink));
            el.selected(on).on_click(move || {
                // Without a pointer on it, as a screen reader clicks.
                if let Some((lit, _)) = lit {
                    lit.set(i);
                }
                if let Some(o) = self.at(i) {
                    self.pick(o);
                }
                done()
            }).children([bar, before, words.grow(), behind])
        });
        let rows = rows.pad(pad, pad).h(move || (count() as f32 * size + 2.0 * pad).min(9.5 * size + pad)).role(Role::ListBox).contain_scroll();
        let none = inked(typed(text(|| theme().names.nothing), |t| t.text.note), |t| t.dim).pad(t.size.field_pad + 3.0, 9.0).visible(move || count() == 0);
        wear(col().min_w(140.0).max_w(420.0), |t| t.face(Part::Popup, State::default())).children([rows.visible(move || count() > 0), none])
    }
}

/// Keeps in `at` the row that is lit, as long as it is there.
pub(super) fn points_at(at: Signal<Option<El>>, here: Signal<bool>, row: El) {
    effect(move || if here.get() {
        at.set(Some(row));
        crate::reactive::on_cleanup(move || if at.alive() && at.peek() == Some(row) { at.set(None) });
    });
}

fn place(p: OverlayPlace) -> OverlayPlace {
    p.side(Side::Below).align(Align::Start).match_width().gap(5.0)
}
/// The chosen row of the list lies on the control, words on words, as in the menus of a Mac and of Windows.
fn place_over(p: OverlayPlace, h: f32, at: usize, t: &Tokens) -> OverlayPlace {
    let z = &t.size;
    // Further down in a long list the row is the last one seen.
    let above = z.popup_pad + at.min(8) as f32 * z.row;
    let mark = if t.ways.tick == Tick::Start { z.icon + z.gap } else { 0.0 };
    place(p).over(above + (h + z.row) / 2.0, z.popup_pad + mark - 2.0)
}
/// What shows that something opens.
fn chevron(i: usize) -> El {
    row().shrink(0.0).children([icons::CHOOSE, icons::DOWN].map(|svg| glyph(svg, move |t| if t.look == Look::Mac && i == 0 { t.ink } else { t.dim }).visible(move || theme().ways.opens[i] == svg)))
}

/// A button that shows what is chosen and opens a list of the other options: `select(size, [(Size::S, "Small"), (Size::L, "Large")])`.
/// Arrow keys, first letters, Home, End and Enter work in the list, of any length.
#[cfg_attr(feature = "dev", track_caller)]
pub fn select<T: PartialEq + Clone + 'static, M>(value: Signal<T>, options: impl Prop<Choices<T>, M>) -> El {
    let o = Options::new(value, options);
    let el = row().align(Align::Center).role(Role::ComboBox).cursor(Cursor::Arrow);
    let now = control(el, |t, s| t.face(Part::Button(Kind::Plain), s).ink);
    let open = signal(false);
    let state = move || State { open: open.get(), ..now.get().state };
    fit(el, move |t| Room { h: t.size.control[now.get().scale as usize].into(), pad: [t.size.field_pad, 0.0, t.size.field_pad - 3.0, 0.0], gap: t.size.gap, ..Default::default() });
    wear(el, move |t| Face { scale: 1.0, ..t.face(Part::Button(Kind::Plain), state()) });
    let words = typed(text(move || o.name(o.chosen())).one_line(), move |t| Words { weight: t.text.body.weight, ..button::sized(t.text.control, now.get().scale) });
    let words = inked(words, move |t| t.face(Part::Button(Kind::Plain), state()).ink);
    el.value(move || o.name(o.chosen())).expanded(open).on_click(move || open.set(true)).on_key(move |k| {
        let opens = matches!(k.key, Key::Down | Key::Up) && k.mods == Mods::default();
        if opens && k.down {
            open.set(true);
        }
        opens
    });
    let how = move |p| untrack(|| {
        let t = theme();
        let p = if t.ways.over { place_over(p, el.bounds().h, o.chosen().unwrap_or(0), &t) } else { place(p) };
        p.motion(quick())
    });
    el.popover(open, how, move || {
        let panel = o.panel(None, Rc::new(move || open.set(false))).labelled_by(el);
        let rows = El(ui(|u| u.n(panel.0).children[0]));
        let at = o.chosen().unwrap_or(0);
        // The list has to be there before one of its rows can have the focus.
        after(Duration::ZERO, move || rows.focus_row(at));
        panel
    });
    el.min_w(110.0).children([words.grow(), chevron(0)])
}
fn quick() -> crate::motion::Motion {
    crate::motion::Motion::FADE.scale(0.98).spring(Spring { response: 0.16, damping: 1.0 })
}

/// A field that finds options while one types. What is chosen is always one of them.
#[cfg_attr(feature = "dev", track_caller)]
pub fn combobox<T: PartialEq + Clone + 'static, M>(value: Signal<T>, options: impl Prop<Choices<T>, M>) -> El {
    let o = Options::new(value, options);
    let (typed, open, lit, at) = (signal(o.name(o.chosen())), signal(false), signal(0usize), signal(None));
    let el = field::text_field(typed).role(Role::ComboBox).expanded(open).active_item(move || at.get().filter(|_| open.get() && o.shown.with(|s| !s.is_empty())));
    let now = el.control("combobox").now;
    let reset = move || typed.set(o.name(o.chosen()));
    // Someone else chose something.
    effect(move || {
        let name = o.name(o.chosen());
        if !now.peek().state.focus {
            typed.set(name);
        }
    });
    let show = move |all: bool| {
        let want = if all { String::new() } else { typed.peek().trim().to_lowercase() };
        let mut found: Vec<(bool, usize)> = o.all.peek().iter().enumerate().filter_map(|(i, c)| {
            let at = c.1.to_lowercase().find(&want)?;
            Some((at > 0, i))
        }).collect();
        // Those that begin with it first.
        found.sort();
        o.shown.set(Rc::new(found.into_iter().map(|f| f.1).collect()));
        lit.set(if all { o.chosen().unwrap_or(0) } else { 0 });
        open.set(true);
    };
    let take = move || {
        if let Some(i) = o.at(lit.peek()) {
            o.pick(i);
        }
        reset();
        open.set(false);
        el.editing().run(EditCommand::SelectAll);
    };
    el.on_change(move |_| show(false)).on_focus(move |on| if on {
        el.editing().run(EditCommand::SelectAll);
    } else {
        open.set(false);
        reset();
    });
    el.on_event(move |e| {
        match e {
            Event::Down(_) if !open.peek() => {
                show(true);
                // Typing replaces what is there, also after a click, which puts the cursor somewhere first.
                after(Duration::ZERO, move || _ = el.editing().run(EditCommand::SelectAll));
            }
            Event::Key(k) if k.down && k.mods == Mods::default() => match k.key {
                Key::Down | Key::Up if !open.peek() => show(true),
                Key::Down | Key::Up => {
                    let n = o.shown.with(|s| s.len()).max(1);
                    lit.update(|l| *l = (*l + if k.key == Key::Down { 1 } else { n - 1 }) % n);
                }
                Key::Enter if open.peek() => take(),
                Key::Escape if open.peek() => {
                    open.set(false);
                    reset();
                }
                _ => return false,
            },
            _ => return false,
        }
        matches!(e, Event::Key(_))
    });
    let chevron = chevron(1).click_through();
    el.trailing(chevron).popover(open, |p| place(p).no_focus().stays().motion(quick()), move || {
        let panel = o.panel(Some((lit, at)), Rc::new(take)).labelled_by(el);
        let rows = El(ui(|u| u.n(panel.0).children[0]));
        effect(move || {
            let i = lit.get();
            rows.show_row(i);
        });
        panel
    })
}
