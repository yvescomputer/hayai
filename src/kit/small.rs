//! Small things: text in the sizes of the look, cards, badges, avatars, links, keys.

use super::*;
use crate::{app::{request, set_background, this_window}, scene::{Cursor, Request}, text::Font};

/// The root of a window: its background is that of the look.
#[cfg_attr(feature = "dev", track_caller)]
pub fn page() -> El {
    let win = this_window();
    // Nothing is filled here, so that a window's own backdrop stays visible.
    effect(move || set_background(win, theme().back));
    fit(col(), |_| Room::default())
}

/// The title of a page.
#[cfg_attr(feature = "dev", track_caller)]
pub fn title<M>(words: impl Prop<String, M>) -> El {
    inked(typed(text(words), |t| t.text.title), |t| t.ink).semantics(|s| (s.role, s.level) = (Role::Heading, 1))
}
/// The heading of a group.
#[cfg_attr(feature = "dev", track_caller)]
pub fn heading<M>(words: impl Prop<String, M>) -> El {
    inked(typed(text(words), |t| t.text.heading), |t| t.ink).semantics(|s| (s.role, s.level) = (Role::Heading, 2))
}
/// Text to read.
#[cfg_attr(feature = "dev", track_caller)]
pub fn body<M>(words: impl Prop<String, M>) -> El {
    inked(typed(text(words), |t| t.text.body), |t| t.ink)
}
/// Small and quiet.
#[cfg_attr(feature = "dev", track_caller)]
pub fn note<M>(words: impl Prop<String, M>) -> El {
    inked(typed(text(words), |t| t.text.note), |t| t.dim)
}

/// An area for things that belong together.
#[cfg_attr(feature = "dev", track_caller)]
pub fn card(inside: impl IntoIterator<Item = El>) -> El {
    let el = fit(col(), |t| Room { pad: [t.size.card_pad; 4], gap: t.size.space, ..Default::default() });
    wear(el, |t| t.face(Part::Card, State::default())).children(inside)
}

/// A thin outline around something with straight corners of its own, such as a list or a table: `frame(list.h(300.0))`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn frame(inside: El) -> El {
    let el = fit(col(), |_| Room { pad: [1.0; 4], ..Default::default() }).clip();
    wear(el, |t| Face::new(Color::CLEAR, t.ink, t.radius.card.min(12.0)).line(t.line)).child(inside.grow().shrink(1.0))
}

/// A thin line between things below each other, or in a row, between things side by side with `.w(1.0)`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn divider() -> El {
    col().min_h(1.0).min_w(1.0).shrink(0.0).bg(|| theme().line).role(Role::Separator)
}

/// A word or number with a mood: `badge("Paid", Mood::Good)`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn badge<M>(words: impl Prop<String, M>, mood: Mood) -> El {
    let el = fit(row().center().shrink(0.0).hug(), |t| Room { h: (t.text.note.size * 1.7).round().into(), pad: [t.text.note.size * 0.7, 0.0, t.text.note.size * 0.7, 0.0], ..Default::default() });
    let words = typed(text(words).one_line(), |t| Words { size: t.text.note.size - 0.5, weight: t.text.control.weight, ..t.text.note });
    wear(el, move |t| t.face(Part::Badge(mood), State::default())).child(inked(words, move |t| t.face(Part::Badge(mood), State::default()).ink))
}

/// Someone's initials on a colour that is always the same for that name. `avatar("Mika Tanaka").size(40.0, 40.0)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn avatar(name: &str) -> El {
    // Whole characters as people see them: a flag or a family is made of several.
    let first = |w: &str| w[..crate::text::next_grapheme(w, 0)].to_uppercase();
    let words: Vec<&str> = name.split_whitespace().collect();
    // A name that begins with a picture shows only that.
    let words = if words.first().is_some_and(|w| w.starts_with(|c: char| c as u32 > 0x2190 && !c.is_alphanumeric())) { &words[..1] } else { &words[..] };
    let letters = words.first().map(|w| first(w)).unwrap_or_default() + &words[1.min(words.len())..].last().map(|w| first(w)).unwrap_or_default();
    let h = name.bytes().fold(0x811C9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193));
    let hue = (h >> 7) % 12;
    let el = round();
    let size = el.measured();
    let letters = typed(text(letters).one_line(), move |t| Words { size: (size.get().1 * 0.38).max(1.0), weight: t.text.heading.weight, line: 1.2, tracking: 0.0 });
    el.bg(move || {
        let t = theme();
        let c = shade_of(hue, t.dark);
        if t.look == Look::Hayai { Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, c.mix(rgb(0xFFFFFF), 0.18)), (1.0, c)]) } else { c.into() }
    }).label(name).role(Role::Image).child(letters.color(move || shade_of(hue, theme().dark).ink_on()))
}
/// A picture of someone.
#[cfg(feature = "images")]
#[cfg_attr(feature = "dev", track_caller)]
pub fn avatar_picture<M>(name: &str, picture: impl Prop<ImageSource, M>) -> El {
    round().child(image(picture).fill().label(name))
}
fn round() -> El {
    row().center().shrink(0.0).size(32.0, 32.0).radius(999.0).clip()
}
fn shade_of(hue: u32, dark: bool) -> Color {
    // Evenly spread and equally strong, so no name stands out.
    const LIGHT: [u32; 12] = [0xD9534F, 0xD2691E, 0xB7791F, 0x7D8B1F, 0x3F9142, 0x1F8F75, 0x1C89A8, 0x2F74C9, 0x5561D6, 0x7C53CF, 0xA947B8, 0xC93F83];
    let c = rgb(LIGHT[hue as usize]);
    if dark { c.mix(rgb(0xFFFFFF), 0.08) } else { c }
}

/// Words that lead somewhere. `.icon(..)` puts an icon in front.
#[cfg_attr(feature = "dev", track_caller)]
pub fn link<M>(words: impl Prop<String, M>, f: impl Fn() + 'static) -> El {
    let el = row().align(Align::Center).hug().role(Role::Link).cursor(Cursor::Hand);
    let now = control(el, |t, s| t.face(Part::Link, s).ink);
    fit(el, |t| Room { gap: t.size.gap * 0.6, ..Default::default() });
    wear(el, move |t| t.face(Part::Link, now.get().state));
    let words = inked(typed(text(words), |t| Words { weight: t.text.label.weight, ..t.text.body }), move |t| t.face(Part::Link, now.get().state).ink);
    // The line appears under the pointer.
    let line = col().h(1.0).pin(Some(0.0), None, Some(0.0), Some(1.0)).bg(move || theme().face(Part::Link, now.get().state).ink.a(0.7)).spring(theme().moves.quick);
    line.opacity(move || if now.get().state.pick(false, true, true) { 1.0 } else { 0.0 });
    let f = carry(move |()| f());
    el.on_click(move || f(())).child(col().children([words, line]))
}

/// Opens an address in the browser: `link("The guide", open_url("https://.."))`.
pub fn open_url(address: impl Into<String>) -> impl Fn() + 'static {
    let a: String = address.into();
    move || request(Request::OpenUrl(a.clone()))
}

/// Keys to press, as this system writes them: `kbd("ctrl+k")`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn kbd(keys: &str) -> El {
    let shown = shown_keys(keys);
    // Written together on a Mac, with a plus elsewhere: there each key gets a box of its own.
    let parts: Vec<String> = if shown.contains('+') { shown.split('+').map(str::to_string).collect() } else { vec![shown] };
    row().gap(3.0).shrink(0.0).hug().children(parts.into_iter().map(|k| {
        let el = fit(row().center(), |t| Room { h: (t.text.note.size * 1.6).round().into(), pad: [t.text.note.size * 0.45, 0.0, t.text.note.size * 0.45, 0.0], ..Default::default() }).min_w(20.0);
        let words = typed_in(text(k).one_line(), |t| if t.font == Font::MONO { t.mono } else { t.font }, |t| Words { size: t.text.note.size - 1.0, weight: 540.0, ..t.text.note });
        wear(el, |t| t.face(Part::Key, State::default())).child(inked(words, |t| t.face(Part::Key, State::default()).ink))
    }))
}

impl El {
    /// A few words that appear when the pointer rests here, with the keys that do the same.
    pub fn tip(self, words: impl Into<String>, keys: &str) -> El {
        let (words, keys): (String, String) = (words.into(), keys.into());
        let said = signal(words.clone());
        self.ext(|e| e.tooltip = Some(said)).tooltip_with(move || {
            let el = wear(row().center().role(Role::Tooltip), |t| {
                let f = Face { radius: t.radius.control.min(9.0), far: None, ..t.face(Part::Popup, State::default()) };
                if f.shadow.is_some() { f.shadow(t.shadow, 5.0, 18.0) } else { f }
            });
            let words = inked(typed(text(words.clone()), |t| t.text.note), |t| t.ink);
            fit(el, |_| Room { pad: [10.0, 5.0, 6.0, 5.0], gap: 8.0, ..Default::default() }).children([words, kbd(&keys)])
        })
    }
}
