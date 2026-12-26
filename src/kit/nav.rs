//! Finding the way: sidebar, breadcrumbs, pages, steps.

use super::*;
use crate::{motion::Motion, scene::Cursor};

type Change = Rc<dyn Fn(El) -> El>;

/// A line of a sidebar. Made with [`entry`].
#[derive(Clone)]
pub struct Entry<T> {
    key: T,
    name: String,
    icon: Option<String>,
    color: Option<Color>,
    count: Option<Signal<String>>,
    depth: usize,
    change: Vec<Change>,
    takes: Option<Rc<dyn Fn(El) -> Signal<bool>>>,
}
/// `key` is what the sidebar's signal gets when it is chosen.
pub fn entry<T>(key: T, name: impl Into<String>) -> Entry<T> {
    Entry { key, name: name.into(), icon: None, color: None, count: None, depth: 0, change: vec![], takes: None }
}
impl<T> Entry<T> {
    /// An icon in front of the name.
    pub fn icon(self, svg: &str) -> Entry<T> {
        Entry { icon: Some(svg.into()), ..self }
    }
    /// A colour for the icon, to tell projects or calendars apart. Without an icon it is a dot.
    pub fn color(self, c: Color) -> Entry<T> {
        Entry { color: Some(c), ..self }
    }
    /// A number or a short word at the end. Nothing is shown while it is empty.
    pub fn badge<M>(self, words: impl Prop<String, M>) -> Entry<T> {
        let s = signal(String::new());
        words.bind(move |w| s.set(w));
        Entry { count: Some(s), ..self }
    }
    /// How deep it is in, as a folder in a folder.
    pub fn depth(self, depth: usize) -> Entry<T> {
        Entry { depth, ..self }
    }
    /// Takes what is dragged onto it from a [`drag_source`](El::drag_source) of the same type.
    pub fn takes<D: 'static>(self, f: impl Fn(&D) + 'static) -> Entry<T> {
        let f = Rc::new(f);
        let on = move |el: El| {
            let f = f.clone();
            el.drop_target(move |d: &D, _| f(d))
        };
        Entry { takes: Some(Rc::new(on)), ..self }
    }
    /// For anything else about the line, such as a menu: `.with(move |line| line.context_menu(..))`.
    pub fn with(mut self, f: impl Fn(El) -> El + 'static) -> Entry<T> {
        self.change.push(Rc::new(f));
        self
    }
}

enum Entries<T> {
    Fixed(Vec<Entry<T>>),
    Live(Box<dyn Fn() -> Vec<Entry<T>>>),
}
/// A group of lines in a sidebar. Made with [`section`] or [`live_section`].
pub struct Section<T> {
    name: String,
    entries: Entries<T>,
    tool: Option<El>,
    open: Option<Signal<bool>>,
}
/// Lines that belong together. With an empty name there is just some space above them.
pub fn section<T>(name: impl Into<String>, entries: impl IntoIterator<Item = Entry<T>>) -> Section<T> {
    Section { name: name.into(), entries: Entries::Fixed(entries.into_iter().collect()), tool: None, open: None }
}
/// Lines that come and go, such as folders: they are made again when a signal changes that `entries` read. What changes more
/// often than the lines, such as numbers, belongs into the closures of `badge`. Without lines the name goes away as well.
pub fn live_section<T>(name: impl Into<String>, entries: impl Fn() -> Vec<Entry<T>> + 'static) -> Section<T> {
    Section { name: name.into(), entries: Entries::Live(Box::new(entries)), tool: None, open: None }
}
impl<T> Section<T> {
    /// A click on its name hides and shows the lines.
    pub fn folds(self, open: Signal<bool>) -> Section<T> {
        Section { open: Some(open), ..self }
    }
    /// Something small next to the name, such as a button that adds a line. The name then stays even without lines.
    pub fn tool(self, el: El) -> Section<T> {
        Section { tool: Some(el), ..self }
    }
}

/// Where one can go in the app. Put it into a [`split_view`], or give it a width.
///
/// `sidebar(page, [section("", [entry(Page::Inbox, "Inbox").icon(MAIL).badge(unread)]), section("Projects", projects)])`
#[cfg_attr(feature = "dev", track_caller)]
pub fn sidebar<T: PartialEq + Clone + 'static>(current: Signal<T>, sections: impl IntoIterator<Item = Section<T>>) -> El {
    let el = fit(col().scroll().role(Role::List).arrow_keys(Arrows::Column), |t| Room { pad: [10.0, 8.0, 10.0, 12.0], gap: t.size.gap * 1.75, ..Default::default() });
    el.children(sections.into_iter().enumerate().map(|(n, s)| {
        let (lines, some) = (col().gap(1.0), signal(true));
        match s.entries {
            Entries::Fixed(e) => _ = lines.children(e.into_iter().map(|e| line(e, current))),
            Entries::Live(f) => _ = lines.dynamic(move || {
                let all = f();
                some.set(!all.is_empty());
                all.into_iter().map(|e| line(e, current)).collect()
            }),
        }
        let mut kids = vec![];
        if !s.name.is_empty() {
            let tool = s.tool;
            let head = match s.open {
                Some(open) => fold::head(&s.name, open),
                None => fit(row(), move |_| Room { pad: [10.0, if n == 0 { 6.0 } else { 0.0 }, 10.0, 3.0], ..Default::default() }).child(caption(&s.name)),
            };
            kids.push(match tool {
                Some(tool) => row().align(Align::Center).children([head.grow(), tool.small()]),
                None => head,
            }.visible(move || tool.is_some() || some.get()));
        }
        kids.push(match s.open {
            Some(open) => fold::body(open, lines),
            None => lines,
        });
        col().children(kids)
    }))
}
pub(super) fn caption(name: &str) -> El {
    inked(typed(text(name).one_line(), |t| Words { weight: 600.0, ..t.text.note }), |t| t.dim)
}

fn line<T: PartialEq + Clone + 'static>(e: Entry<T>, current: Signal<T>) -> El {
    let el = row().align(Align::Center).role(Role::ListItem).cursor(Cursor::Arrow);
    let (now, key) = (control(el, |t, _| t.ink), e.key.clone());
    let on = memo(move || current.with(|c| *c == key));
    let over = e.takes.as_ref().map(|f| f(el));
    let face = move |t: &Tokens| {
        let f = t.face(Part::Nav, State { on: on.get(), ..now.get().state });
        if over.is_some_and(|o| o.get()) { f.wash(t.accent.fill.a(0.18)).line(t.accent.fill) } else { f }
    };
    let depth = e.depth as f32;
    fit(el, move |t| Room { h: (t.size.control[1] - 2.0).max(t.size.row).max((t.text.body.size * 2.15).round()).into(), pad: [10.0 + 16.0 * depth, 0.0, 9.0, 0.0], gap: 9.0, ..Default::default() });
    wear(el, face);
    let color = e.color;
    if let Some(svg) = &e.icon {
        el.child(glyph(svg, move |t| color.unwrap_or(if on.get() { face(t).ink } else { t.dim })));
    } else if let Some(c) = color {
        el.child(row().center().size(16.0, 16.0).shrink(0.0).child(col().size(9.0, 9.0).radius(4.5).bg(c)));
    }
    let words = typed(text(e.name.clone()).one_line(), move |t| Words { weight: if on.get() { t.text.control.weight.max(500.0) } else { t.text.body.weight }, ..t.text.control });
    el.child(inked(words, move |t| face(t).ink).grow());
    if let Some(n) = e.count {
        let words = typed(text(n).one_line().tabular(), |t| Words { weight: 560.0, ..t.text.note });
        el.child(inked(words, move |t| if on.get() { face(t).ink } else { t.dim }).visible(move || n.with(|n| !n.is_empty())));
        el.value(n);
    }
    mark(el, on);
    let key = e.key;
    el.label(e.name).selected(on).on_click(move || {
        current.update(|c| *c = key.clone());
        window::side_done();
    });
    e.change.iter().fold(el, |el, f| f(el))
}
/// The mark at the start of a chosen row, for looks that have one.
pub(super) fn mark(el: El, on: Signal<bool>) {
    el.child_if(move || on.get() && theme().face(Part::ItemMark, State::default()).fill != Fill::CLEAR, || {
        let bar = wear(col(), |t| t.face(Part::ItemMark, State::default())).size(3.0, 16.0);
        fit(row().fill().align(Align::Center).click_through(), |_| Room::default()).child(bar.transition(Motion::FADE.scale(0.4).spring(Spring { response: 0.2, damping: 1.0 })))
    });
}

/// Where this is, from the top down. All but the last can be clicked. What does not fit goes into a menu.
/// `breadcrumbs(move || folders_of(path.get()), move |folder| path.set(folder))`
#[cfg_attr(feature = "dev", track_caller)]
pub fn breadcrumbs<T: Clone + 'static, M>(path: impl Prop<Vec<(T, String)>, M>, go: impl Fn(T) + 'static) -> El {
    let (all, go) = (signal(Rc::new(vec![])), Rc::new(go));
    path.bind(move |p| all.update(|a| *a = Rc::new(p)));
    let el = fit(row().align(Align::Center).role(Role::Group), |_| Room { gap: 1.0, ..Default::default() });
    let room = el.measured();
    el.dynamic(move || {
        let path = all.get();
        let last = path.len().saturating_sub(1);
        let crumb = |i: usize| {
            let (part, go) = (path[i].clone(), go.clone());
            let words = typed(text(part.1.clone()).one_line(), move |t| Words { weight: if i == last { t.text.label.weight.max(560.0) } else { t.text.body.weight }, ..t.text.control });
            if i == last {
                return row().shrink(0.0).pad(6.0, 3.0).child(inked(words, |t| t.ink).shrink(1.0));
            }
            let el = piece();
            let now = of(el).unwrap().now;
            row().align(Align::Center).shrink(0.0).mirror(|| theme().rtl).children([
                el.role(Role::Link).on_click(move || go(part.0.clone())).child(inked(words, move |t| if now.get().state.hover { t.ink } else { t.dim })), chevron(),
            ])
        };
        let parts: Vec<El> = (0..path.len()).map(crumb).collect();
        let sizes: Vec<Signal<(f32, f32)>> = parts.iter().map(|p| p.measured()).collect();
        // How many after the first are in the menu.
        let away = signal(0usize);
        effect(move || {
            let w = sizes.iter().map(|s| s.get().0 + 1.0).collect::<Vec<_>>();
            let (mut all, mut n, room) = (w.iter().sum::<f32>(), 0, room.get().0);
            while room > 0.0 && all + if n > 0 { 44.0 } else { 0.0 } > room + 1.0 && n + 2 < w.len() {
                n += 1;
                all -= w[n];
            }
            away.set(n);
        });
        // The last one may fill what the first and the menu leave, no more.
        if let [first, .., end] = parts[..] {
            let first = first.measured();
            effect(move || _ = end.max_w((room.get().0 - first.get().0 - 44.0).max(40.0)));
        }
        for (i, p) in parts.iter().enumerate() {
            p.visible(move || i == 0 || i > away.get());
        }
        let (go, p) = (go.clone(), path.clone());
        let more = piece().label(|| theme().names.more).child(glyph(icons::MORE, |t| t.dim)).menu(move || (1..=away.peek()).map(|i| {
            let (part, go) = (p[i].clone(), go.clone());
            item(part.1, move || go(part.0.clone()))
        }).collect());
        let more = row().align(Align::Center).shrink(0.0).mirror(|| theme().rtl).children([more, chevron()]).visible(move || away.get() > 0);
        let mut out = parts;
        out.insert(1.min(out.len()), more);
        out
    })
}
fn piece() -> El {
    let el = row().center().cursor(Cursor::Arrow).pad(6.0, 3.0);
    let now = control(el, |t, _| t.dim);
    wear(el, move |t| Face { radius: t.radius.control.min(6.0), scale: 1.0, ..t.face(Part::Button(Kind::Quiet), now.get().state) })
}
fn chevron() -> El {
    glyph(icons::RIGHT, |t| t.faint).size(14.0, 14.0).scale(|| if theme().rtl { -1.0 } else { 1.0 })
}

/// Steps through many pages. `page` counts from 0. As wide for page 1 as for page 500, so nothing moves under the pointer.
#[cfg_attr(feature = "dev", track_caller)]
pub fn pagination<M>(page: Signal<usize>, count: impl Prop<usize, M>) -> El {
    let n = signal(0);
    count.bind(move |c: usize| n.set(c));
    let at = memo(move || page.get().min(n.get().max(1) - 1));
    let step = |svg: &str, name: &'static str, off: Signal<bool>, by: isize| {
        icon_button(svg, name, move || page.set(at.peek().saturating_add_signed(by).min(n.peek().max(1) - 1))).disabled(off)
    };
    let names = theme().names;
    let el = fit(row().align(Align::Center).hug().role(Role::Toolbar).label(names.page), |_| Room { gap: 2.0, ..Default::default() });
    let (first, last) = (memo(move || at.get() == 0), memo(move || at.get() + 1 >= n.get()));
    let (back, next) = (step(icons::LEFT, names.back, first, -1), step(icons::RIGHT, names.next, last, 1));
    for b in [back, next] {
        b.scale(|| if theme().rtl { -1.0 } else { 1.0 });
    }
    let slots = memo(move || slots(at.get(), n.get()));
    el.child(back).children((0..7).map(|i| {
        let el = row().center().shrink(0.0).cursor(Cursor::Arrow);
        let now = control(el, |t, _| t.ink);
        let own = move || slots.get()[i];
        let on = memo(move || own() == Slot::Page(at.get()));
        fit(el, |t| Room { h: t.size.control[1].into(), pad: [6.0, 0.0, 6.0, 0.0], ..Default::default() }).min_w(34.0);
        let face = move |t: &Tokens| if on.get() { Face { radius: t.radius.control, ..t.face(Part::Item, State { on: true, focus: true, ..Default::default() }) } } else { Face { scale: 1.0, ..t.face(Part::Button(Kind::Quiet), now.get().state) } };
        wear(el, face);
        let words = move || match own() {
            Slot::Page(p) => (p + 1).to_string(),
            _ => "\u{2026}".into(),
        };
        el.label(move || format!("{} {}", theme().names.page, words())).selected(on).disabled(move || own() == Slot::Gap).visible(move || own() != Slot::None)
            .on_click(move || if let Slot::Page(p) = slots.peek()[i] { page.set(p) })
            .child(inked(typed(text(words).tabular(), |t| t.text.control), move |t| if own() == Slot::Gap { t.dim } else { face(t).ink }))
    })).child(next)
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Slot {
    Page(usize),
    Gap,
    None,
}
/// The first and the last page, those around `at`, and gaps.
fn slots(at: usize, n: usize) -> [Slot; 7] {
    std::array::from_fn(|i| match i {
        _ if n <= 7 => if i < n { Slot::Page(i) } else { Slot::None },
        0 => Slot::Page(0),
        6 => Slot::Page(n - 1),
        _ if at < 4 => if i < 5 { Slot::Page(i) } else { Slot::Gap },
        _ if at + 4 >= n => if i > 1 { Slot::Page(n + i - 7) } else { Slot::Gap },
        1 | 5 => Slot::Gap,
        _ => Slot::Page(at + i - 3),
    })
}

/// How far someone is on a way with a few steps: `steps(at, ["Address", "Payment", "Review"])`. `at` counts from 0;
/// with as many as there are steps, all are done.
#[cfg_attr(feature = "dev", track_caller)]
pub fn steps<S: Into<String>, M>(at: impl Prop<usize, M>, names: impl IntoIterator<Item = S>) -> El {
    let now = signal(0);
    at.bind(move |a| now.set(a));
    let names: Vec<String> = names.into_iter().map(Into::into).collect();
    let last = names.len().saturating_sub(1);
    let el = fit(row().align(Align::Center).role(Role::List), |t| Room { gap: t.size.gap + 2.0, ..Default::default() });
    el.children(names.into_iter().enumerate().flat_map(|(i, name)| {
        let state = move || State { on: now.get() >= i, ..Default::default() };
        let done = memo(move || now.get() > i);
        let dot = wear(row().center().size(26.0, 26.0).shrink(0.0), move |t| Face { radius: if t.radius.control == 0.0 { 0.0 } else { ROUND }, shadow: None, ..if state().on { t.face(Part::Button(Kind::Primary), State::default()) } else { Face::new(t.well, t.dim, ROUND) } });
        let ink = move |t: &Tokens| if state().on { t.face(Part::Button(Kind::Primary), State::default()).ink } else { t.dim };
        let quick = Motion::FADE.scale(0.6).spring(Spring { response: 0.25, damping: 0.7 });
        // The number and the tick are on top of each other while one goes and the other comes.
        dot.child_if(move || !done.get(), move || row().fill().center().transition(quick).child(inked(typed(text((i + 1).to_string()), |t| Words { weight: 640.0, ..t.text.note }), ink)))
            .child_if(done, move || row().fill().center().transition(quick).child(glyph(icons::CHECK, ink).size(14.0, 14.0)));
        let words = inked(typed(text(name.clone()).one_line(), |t| t.text.label), move |t| if now.get() == i { t.ink } else { t.dim });
        let step = row().align(Align::Center).gap(8.0).shrink(0.0).mirror(|| theme().rtl).role(Role::ListItem).label(name).selected(move || now.get() == i).children([dot, words]);
        step.checked(done);
        let line = (i < last).then(|| {
            let full = wear(col().fill(), |t| t.face(Part::Bar, State::default())).layer();
            let groove = wear(col().h(2.0).grow().min_w(16.0).clip(), |t| t.face(Part::Groove, State::default())).child(full);
            let room = groove.measured();
            effect(move || {
                let (t, w) = (theme(), room.get().0);
                full.spring(t.moves.slide.calm()).offset((if done.get() { 0.0 } else if t.rtl { w } else { -w }, 0.0));
            });
            groove
        });
        std::iter::once(step).chain(line)
    }))
}

/// A small number that goes up and down with two buttons: `stepper(guests, 1.0..=8.0, 1.0).label("Guests")`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn stepper(value: Signal<f64>, limits: std::ops::RangeInclusive<f64>, step: f64) -> El {
    let (min, max) = (*limits.start(), *limits.end());
    let el = row().align(Align::Center).hug().shrink(0.0).focusable().role(Role::SpinButton);
    let now = control(el, |t, _| t.ink);
    fit(el, |t| Room { h: t.size.control[1].into(), pad: [t.size.segment_gap; 4], ..Default::default() });
    wear(el, move |t| t.face(Part::Segments, State { hover: false, press: false, ..now.get().state }));
    let go = move |by: f64| value.set((((value.peek() + by * step) * 1e9).round() / 1e9).clamp(min, max));
    let half = |svg: &str, by: f64, end: f64| {
        let b = row().center().shrink(0.0).cursor(Cursor::Arrow).semantics(|s| s.hidden = true);
        let own = control(b, |t, _| t.ink);
        fit(b, |t| square(t.size.control[1] - 2.0 * t.size.segment_gap));
        wear(b, move |t| Face { radius: (t.radius.control - t.size.segment_gap).max(0.0), scale: 1.0, ..t.face(Part::Button(Kind::Plain), own.get().state) });
        b.disabled(move || value.get() == end || now.get().state.disabled).on_click(move || go(by)).child(glyph(svg, |t| t.ink))
    };
    let digits = move || {
        let places = (0..6).find(|p| ((step * 10f64.powi(*p)).round() - step * 10f64.powi(*p)).abs() < 1e-9).unwrap_or(6) as usize;
        format!("{:.places$}", value.get())
    };
    let words = inked(typed(text(digits).tabular().text_align(0.5).min_w(38.0), |t| t.text.control), |t| t.ink);
    el.number(move || (value.get(), min, max)).semantics(|s| s.step = Some(step)).on_event(move |e| match e {
        Event::Key(k) => slider::keyed(k, value.peek(), limits.clone(), step).is_some_and(|v| { if k.down { value.set(v) } true }),
        Event::Assist(Assist::SetNumber(v)) => {
            value.set(v.clamp(min, max));
            true
        }
        _ => false,
    }).children([half(icons::MINUS, -1.0, min), words, half(icons::PLUS, 1.0, max)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_around_the_current_one() {
        let show = |at, n| slots(at, n).map(|s| match s {
            Slot::Page(p) => (p + 1).to_string(),
            Slot::Gap => "-".into(),
            Slot::None => String::new(),
        }).join(" ");
        assert_eq!(show(0, 3).trim(), "1 2 3");
        assert_eq!(show(6, 7), "1 2 3 4 5 6 7");
        assert_eq!(show(0, 20), "1 2 3 4 5 - 20");
        assert_eq!(show(4, 20), "1 - 4 5 6 - 20");
        assert_eq!(show(15, 20), "1 - 15 16 17 - 20");
        assert_eq!(show(16, 20), "1 - 16 17 18 19 20");
        assert_eq!(show(4, 8), "1 - 4 5 6 7 8");
        for at in 0..30 {
            assert!(slots(at, 30).contains(&Slot::Page(at)), "{at}");
        }
    }
}
