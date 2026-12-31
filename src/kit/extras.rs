//! Places to drop files, what stands where nothing is yet, groups of people, and tours through an app.

use super::*;
use crate::{app::Side, input::*, motion::Motion, scene::Cursor, system::FileDialog, task::{Timer, every}};
use std::{cell::{Cell, RefCell}, path::PathBuf, time::Duration};

/// Takes files that are dropped on it, and a click opens the dialog to choose them. `f` gets their paths.
/// `drop_zone("Drop pictures here", "or click to choose", |files| ..)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn drop_zone(words: impl Into<String>, about: impl Into<String>, f: impl Fn(Vec<PathBuf>) + 'static) -> El {
    let (f, about) = (Rc::new(f), about.into());
    let el = col().center().cursor(Cursor::Hand).role(Role::Button);
    let now = control(el, |t, _| t.ink);
    let drop = f.clone();
    let over = el.on_drop(move |d| if !d.files.is_empty() { drop(d.files) });
    fit(el, |t| Room { pad: [t.size.card_pad, t.size.card_pad * 1.3, t.size.card_pad, t.size.card_pad * 1.3], gap: 4.0, ..Default::default() });
    let hot = memo(move || over.get() || now.get().state.press);
    wear(el, move |t| {
        let s = now.get().state;
        let fill = if hot.get() { t.accent.soft } else { s.pick(Color::CLEAR, t.hover, t.hover) };
        Face { opacity: if s.disabled { t.disabled } else { 1.0 }, ..Face::new(fill, t.ink, t.radius.card) }
    });
    // A dashed line says that something can be put here.
    let edge = canvas(move |p| {
        let t = theme();
        let (c, r) = if hot.get() { (t.accent.fill, 1.5) } else { (t.edge.0.a(0.0).mix(t.ink, 0.3), 1.25) };
        let dash = Stroke::new(r).dash(&[6.0, 4.5], 0.0);
        p.stroke(&Path::new().round_rect(1.0, 1.0, p.w() - 2.0, p.h() - 2.0, t.radius.card.max(0.5)), dash, c);
    }).fill().click_through();
    let sign = glyph(icons::UPLOAD, move |t| if hot.get() { t.accent.ink } else { t.dim }).size(24.0, 24.0);
    // It comes up a little to meet what is held over it.
    let sign = sign.layer().spring(theme().moves.pop).offset(move || (0.0, if over.get() { -4.0 } else { 0.0 })).scale(move || if over.get() { 1.15 } else { 1.0 });
    let words = inked(typed(text(words.into()).text_align(0.5), |t| t.text.label), |t| t.ink);
    el.child(edge).children([sign, col().h(2.0), words]);
    if !about.is_empty() {
        el.child(note(about).text_align(0.5));
    }
    el.on_click(move || {
        let f = f.clone();
        FileDialog::open().many().show(move |files| if !files.is_empty() { f(files) });
    })
}

/// What stands where nothing is yet, and what to do about it:
/// `empty(PICTURE, "No pictures yet", "The ones you add will be here").child(button("Add some", add).primary())`
#[cfg_attr(feature = "dev", track_caller)]
pub fn empty(svg: &str, title: impl Into<String>, about: impl Into<String>) -> El {
    let el = fit(col().center().role(Role::Group), |t| Room { pad: [24.0; 4], gap: t.size.gap, ..Default::default() });
    let spot = wear(row().center().size(56.0, 56.0), |t| Face::new(t.well, t.dim, if t.radius.control == 0.0 { 0.0 } else { 18.0 }));
    let words = col().align(Align::Center).gap(2.0).children([
        heading(title.into()).text_align(0.5), typed(note(about.into()).text_align(0.5).max_w(300.0), |t| Words { size: t.text.control.size, ..t.text.note }),
    ]);
    el.children([spot.child(inked(icon(svg).size(26.0, 26.0), |t| t.dim)), words])
}

/// Several people, one over the edge of the next. Those after `most` become a number: `avatars(names, 4)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn avatars<M>(names: impl Prop<Vec<String>, M>, most: usize) -> El {
    let all = signal(vec![]);
    names.bind(move |n| all.set(n));
    let one = |inside: El| {
        // The ring is a piece of what lies below.
        wear(row().center().size(32.0, 32.0).pin(Some(-2.0), Some(-2.0), None, None), |t| Face::new(t.surface, t.ink, ROUND)).child(inside)
    };
    row().hug().align(Align::Center).role(Role::Group).dynamic(move || {
        let names = all.get();
        let n = if names.len() > most.max(1) { most.max(1) } else { names.len() };
        let mut out: Vec<El> = names[..n].iter().map(|a| one(avatar(a).size(28.0, 28.0))).collect();
        if names.len() > n {
            let more = format!("+{}", names.len() - n);
            let words = typed(text(more).one_line(), |t| Words { size: 10.5, weight: 640.0, ..t.text.note });
            out.push(one(wear(row().center().size(28.0, 28.0), |t| Face::new(t.well.over(t.surface), t.ink, ROUND)).child(inked(words, |t| t.dim)).label(names[n..].join(", ")).role(Role::Image)));
        }
        let last = out.len().saturating_sub(1);
        out.into_iter().enumerate().map(|(i, e)| col().size(if i == last { 28.0 } else { 23.0 }, 28.0).shrink(0.0).child(e)).collect()
    })
}

// ---- Tours ----

/// One thing a [`tour`] shows. Made with [`stop`].
pub struct Stop {
    el: El,
    title: String,
    about: String,
    side: Side,
}
/// A place in a [`tour`]: the element it is about, and what to say about it.
pub fn stop(el: El, title: impl Into<String>, about: impl Into<String>) -> Stop {
    Stop { el, title: title.into(), about: about.into(), side: Side::Below }
}
impl Stop {
    /// Where the words are, if there is room.
    pub fn side(self, side: Side) -> Stop {
        Stop { side, ..self }
    }
}

/// Shows people around: everything gets darker but one element after the other, with a few words next to it.
/// `tour([stop(new, "Start here", "This makes a new document"), stop(search, "Find it again", "By name or by what is in it")])`
/// Next, the arrow keys and Enter go on, Escape and Skip end it. `done` is told either way.
pub fn tour(stops: impl IntoIterator<Item = Stop>, done: impl Fn() + 'static) {
    let stops: Rc<Vec<Stop>> = Rc::new(stops.into_iter().filter(|s| s.el.window().is_some()).collect());
    if stops.is_empty() {
        return done();
    }
    let t = theme();
    let shade = t.shade.a((t.shade.f()[3] * 1.2).min(0.7));
    let hole = signal((Rect::default(), 8.0));
    let at = signal(0usize);
    let look = {
        let stops = stops.clone();
        move || {
            let el = stops[at.peek()].el;
            let r = ui(|u| u.n(el.0).radius);
            let b = el.bounds();
            let new = (Rect { x: b.x - 5.0, y: b.y - 5.0, w: b.w + 10.0, h: b.h + 10.0 }, if r > 0.0 { r + 5.0 } else { 4.0 });
            if hole.peek() != new {
                hole.set(new);
            }
        }
    };
    let cover = overlay(Anchor::Window).within(Align::Stretch, Align::Stretch).margin(0.0).modal(Color::CLEAR).stays().no_focus().motion(Motion::FADE.spring(t.moves.slide.calm())).open(move || {
        let light = col().glide(theme().moves.slide.calm());
        effect(move || {
            let (r, radius) = hole.get();
            light.pin(Some(r.x), Some(r.y), None, None).size(r.w, r.h).radius(radius);
        });
        // Its shadow is everything around it.
        ui(|u| u.nodes[light.0 as usize].set_shadow(Some(Shadow { color: shade, x: 0.0, y: 0.0, blur: 0.0, spread: 6000.0 })));
        col().clip().child(light)
    });
    let bubble: Rc<RefCell<Option<Overlay>>> = Rc::default();
    // What it is about may scroll or move meanwhile.
    let follow: Timer = { let look = look.clone(); every(Duration::from_millis(80), look) };
    let done = Rc::new(done);
    let ended = Rc::new(Cell::new(false));
    let b = bubble.clone();
    let end: Rc<dyn Fn()> = Rc::new(move || if !ended.replace(true) {
        follow.stop();
        if let Some(b) = b.borrow_mut().take() {
            b.close();
        }
        cover.close();
        done();
    });
    show(stops, at, Rc::new(look), bubble, end);
}

fn show(stops: Rc<Vec<Stop>>, at: Signal<usize>, look: Rc<dyn Fn()>, bubble: Rc<RefCell<Option<Overlay>>>, end: Rc<dyn Fn()>) {
    let (i, n) = (at.peek(), stops.len());
    let s = &stops[i];
    s.el.reveal();
    look();
    let go = {
        let (stops, look, bubble, end) = (stops.clone(), look, bubble.clone(), end.clone());
        Rc::new(move |to: Option<usize>| {
            let Some(to) = to.filter(|t| *t < stops.len()) else { return end() };
            let old = bubble.borrow_mut().take();
            at.set(to);
            if let Some(o) = old {
                o.close();
            }
            show(stops.clone(), at, look.clone(), bubble.clone(), end.clone());
        })
    };
    let (title, about) = (s.title.clone(), s.about.clone());
    // Closed by Escape: that ends it. Closed for the next one: that is there already.
    let (e, own) = (end.clone(), at);
    let place = overlay(s.el).side(s.side).gap(14.0).margin(12.0).stays().motion(Motion::FADE.up(6.0).scale(0.97).spring(theme().moves.pop)).on_close(move || if own.peek() == i { e() });
    let o = place.open(move || {
        let names = theme().names;
        let head = heading(title);
        let words = typed(note(about), |t| Words { size: t.text.control.size, ..t.text.note });
        let dots = row().gap(5.0).align(Align::Center).children((0..n).map(|d| col().size(if d == i { 14.0 } else { 6.0 }, 6.0).radius(3.0).bg(move || if d == i { theme().accent.fill } else { theme().ink.a(0.2) })));
        let mut buttons = vec![dots.label(format!("{} / {n}", i + 1)).role(Role::Status), col().grow()];
        let (a, b, c) = (go.clone(), go.clone(), go.clone());
        if i > 0 {
            buttons.push(button(names.back, move || a(Some(i - 1))).quiet().small());
        } else if n > 1 {
            buttons.push(button(names.skip, move || a(None)).quiet().small());
        }
        buttons.push(button(if i + 1 < n { names.next } else { names.done }, move || b(Some(i + 1))).primary().small().autofocus());
        let el = fit(col().role(Role::Dialog).labelled_by(head).max_w(300.0).min_w(240.0), |t| Room { pad: [t.size.card_pad, t.size.card_pad * 0.8, t.size.card_pad * 0.8, t.size.card_pad * 0.8], gap: 4.0, ..Default::default() });
        wear(el, |t| t.face(Part::Dialog, State::default())).children([head, words, col().h(6.0), row().align(Align::Center).gap(6.0).children(buttons)]).on_key(move |k| {
            let (fwd, back) = if theme().rtl { (Key::Left, Key::Right) } else { (Key::Right, Key::Left) };
            let to = match k.key {
                Key::Escape => None,
                k if k == fwd => Some(i + 1).filter(|t| *t < n).or(Some(i)),
                k if k == back => Some(i.saturating_sub(1)),
                _ => return false,
            };
            if k.down && to != Some(i) {
                c(to);
            }
            true
        })
    });
    *bubble.borrow_mut() = Some(o);
}
