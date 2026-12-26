//! The look of Omarchy's own shell: flat areas and thin lines made of the text's colour, the terminal's font, and the
//! corners and borders Hyprland gives its windows. The numbers are the shell's own; what a theme or the user says in
//! `shell.toml` goes for them here too.

use super::*;
use crate::{system::Theme, text::Font};

/// How the shell shows a state of its controls.
#[derive(Clone, Copy)]
struct Shown {
    fill: Color,
    line: Color,
    width: f32,
}

/// What the parts are drawn with besides the tokens.
#[derive(Clone, Copy)]
struct Shell {
    normal: Shown,
    hover: Shown,
    focus: Shown,
    chosen: Shown,
    press: Color,
    /// Around lists that open, top and bottom.
    popup: (f32, Color, Color),
    corner: f32,
}

pub fn tokens(theme: Option<&Theme>, dark: bool, accent: Option<Color>, density: Density) -> Tokens {
    let get = |names: &[&str], or: u32| names.iter().find_map(|n| theme?.get(n)).unwrap_or(rgb(or));
    let paper = if dark { 0x1A1B26 } else { 0xEFF1F5 };
    let back = get(&["background"], paper);
    let ink = get(&["foreground"], if dark { 0xC0CAF5 } else { 0x4C4F69 });
    // Cards are a little closer to the text than the background is.
    let ink = ink.readable(ink.a(0.04).over(back), 7.2);
    // Themes choose these for terminals; here they are read as small text and drawn as thin lines.
    let accent_c = accent.unwrap_or(get(&["accent", "blue"], if dark { 0x7AA2F7 } else { 0x1E66F5 }));
    let tone = |c: Color| {
        let t = tone(c, back, dark);
        Tone { ink: t.ink.readable(t.soft.over(ink.a(0.04).over(back)), 4.0), ..t }
    };
    let named = |n: &str, or: u32| tone(get(&[n], or));
    let mut accent = tone(accent_c.readable(back, 3.0));
    accent.on = if back.contrast(accent.fill) >= 4.5 { back } else { accent.fill.ink_on() };
    let bad = named("red", 0xF7768E);
    let corner = crate::system::system().corners.get().unwrap_or(0.0);

    let said = |key: &str| theme.and_then(|t| t.setting(key));
    let num = |key: &str, or: f32| said(key).and_then(|v| v.split_whitespace().next()?.parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(or);
    let alpha = |key: &str, or: f32| num(key, or).min(1.0);
    let colour = |s: &str| match s {
        "foreground" | "text" => Some(ink),
        "accent" => Some(accent.fill),
        "urgent" => Some(bad.fill),
        "background" => Some(back),
        "transparent" => Some(Color::CLEAR),
        _ => written(s),
    };
    let shown = |name: &str, or: Shown| {
        let (fill, line) = (format!("controls.{name}-fill-alpha"), format!("controls.{name}-border-alpha"));
        // The theme's text colour is what this look already made readable.
        let c = |key: &str, or: Color| said(&format!("controls.{name}-{key}")).and_then(colour).filter(|c| Some(*c) != theme.and_then(|t| t.get("foreground"))).unwrap_or(or.a(1.0));
        Shown { fill: c("color", ink).a(alpha(&fill, or.fill.f()[3])), line: c("border", ink).a(alpha(&line, or.line.f()[3])), width: num(&format!("controls.{name}-border-width"), or.width).min(8.0) }
    };
    let plain = |fill: f32, line: f32, width: f32| Shown { fill: ink.a(fill), line: ink.a(line), width };
    let normal = shown("normal", plain(0.04, 0.4, 1.0));
    let hover = shown("hover-cursor", plain(0.08, 0.25, normal.width));
    let c = Shell {
        normal, hover,
        focus: shown("focus", hover),
        chosen: shown("selected", plain(0.18, 1.0, 0.0)),
        press: ink.a(alpha("controls.pressed-fill-alpha", 0.22)),
        popup: {
            let (top, bottom) = said("popups.border").and_then(|s| across(s, colour)).unwrap_or((accent.fill, accent.fill));
            let see = alpha("popups.border-alpha", 1.0);
            (num("popups.border-width", 2.0).min(8.0), top.a(top.f()[3] * see), bottom.a(bottom.f()[3] * see))
        },
        corner,
    };

    // Everything grows with the shell's text.
    let base = num("font.base-size", 12.0).clamp(6.0, 40.0);
    let k = num("spacing.scale", 1.0).clamp(0.25, 4.0) * if said("spacing.scale-with-font") == Some("false") { 1.0 } else { base / 12.0 };
    let px = |v: f32| (v * k).round().max(1.0);
    let space = |key: &str, or: f32| said(&format!("spacing.{key}")).and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.0..200.0).contains(v)).unwrap_or(px(or));
    let size = |key: &str, k: f32| num(&format!("font.{key}"), (base * k).round()).clamp(6.0, 96.0);
    let sp = density.pick(0.8, 1.0, 1.25);
    let control = space("control-height", 28.0) * density.pick(0.86, 1.0, 1.2);
    let switch = (control * 0.55).round().max(px(22.0));
    let knob = (switch * 0.72).round();
    let edge = c.popup.0 + 1.0;
    Tokens {
        look: Look::Omarchy, dark, density, rtl: false,
        back,
        surface: ink.a(0.035).over(back),
        raised: back,
        well: ink.a(0.12),
        control: c.normal.fill,
        field: c.normal.fill,
        ink,
        dim: ink.mix(back, 0.3).readable(back, 4.5),
        faint: ink.mix(back, 0.45).readable(back, 3.0),
        off: ink,
        line: ink.a(0.12),
        edge: (c.normal.line, c.normal.line),
        hover: c.hover.fill,
        press: c.press,
        selection: ink.a(alpha("controls.selection-fill-alpha", 0.35)),
        shadow: rgb(0x000000).a(if dark { 0.45 } else { 0.16 }),
        // The shell fades into the background instead of getting darker.
        shade: said("menu.scrim").and_then(colour).unwrap_or(back).a(alpha("menu.scrim-alpha", 0.5)),
        accent,
        good: named("green", 0x9ECE6A),
        caution: named("yellow", 0xE0AF68),
        bad,
        series: colours(&[accent.fill, get(&["orange", "red"], 0), get(&["cyan"], 0), get(&["yellow"], 0), get(&["magenta"], 0), get(&["green"], 0), get(&["blue"], 0), get(&["red"], 0)], back, dark),
        font: Font::MONO,
        mono: Font::MONO,
        text: Type {
            title: words(size("display", 2.0), 700.0, 1.25, 0.0), heading: words(size("title", 1.167), 700.0, 1.35, 0.0), body: words(size("body", 1.0), 400.0, 1.5, 0.0),
            control: words(size("body", 1.0), 400.0, 1.35, 0.0), label: words(size("body", 1.0), 400.0, 1.35, 0.0), note: words(size("body-small", 0.917), 400.0, 1.4, 0.0), bar: words(size("title", 1.167), 700.0, 1.35, 0.0),
        },
        // Small things take part of the corners, so a rounded desktop does not make circles of them.
        radius: Radii { small: (corner / 2.0).clamp(2.0, 6.0), control: corner.min(14.0), large: corner.min(14.0), popup: corner.min(18.0), card: corner },
        smooth: 0.0,
        disabled: 0.42,
        size: Sizes {
            control: [(control * 0.82).round(), control.round(), (control * 1.22).round()], pad: space("control-padding-x", 10.0) * sp, field_pad: space("control-padding-x", 10.0) * sp, gap: space("control-gap", 8.0),
            space: (space("panel-gap", 14.0) * sp).round(), card_pad: (space("panel-padding", 18.0) * sp).round(), icon: size("icon", 1.167),
            check: px(16.0), dot: [px(8.0), px(8.0), px(6.0)], switch: ((switch * 1.9).round(), switch), knob: [(knob, knob); 3], knob_gap: (switch - knob) / 2.0,
            groove: px(4.0), thumb: (px(14.0), px(14.0)), thumb_dot: [0.0; 3], progress: px(4.0), track: px(4.0), row: (space("popup-row-height", 28.0) * density.pick(0.86, 1.0, 1.2)).round(),
            // Rows lie right against the border, unless the corners need room.
            popup_pad: if corner > 0.0 { edge + 2.0 } else { edge }, segment_gap: 0.0, bar: px(44.0), side: px(210.0), float: 0.0,
        },
        glass: Material { tint: said("popups.background").and_then(colour).unwrap_or(back).a(alpha("popups.background-alpha", 1.0)), ..PLAIN_GLASS },
        moves: Moves { quick: Spring { response: 0.12, damping: 1.0 }, slide: Spring { response: 0.16, damping: 1.0 }, pop: Spring { response: 0.14, damping: 1.0 } },
        ring: FocusRing { color: accent.fill, width: 1.0, gap: 2.0 },
        names: Names::ENGLISH,
        ways: Ways { tick: Tick::End, wait: Wait::Comet, opens: [icons::DOWN; 2], over: false, strong: true, title_first: false },
        home: false,
        draw: Rc::new(move |t, part, s| draw(&c, t, part, s)),
    }
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(rrggbb)` or `rgba(rrggbbaa)`.
fn written(s: &str) -> Option<Color> {
    let hex = s.strip_prefix('#').or_else(|| s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?.strip_suffix(')'))?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(match hex.len() {
        3 => rgb((v >> 8 & 15) * 0x110000 | (v >> 4 & 15) * 0x1100 | (v & 15) * 0x11),
        6 => rgb(v),
        8 => rgb(v >> 8).a((v & 255) as f32 / 255.0),
        _ => return None,
    })
}

/// The colours a border has at its top and bottom. Hyprland writes them as `rgba(..) rgba(..) 45deg`.
fn across(s: &str, colour: impl Fn(&str) -> Option<Color>) -> Option<(Color, Color)> {
    let (mut found, mut angle) = (vec![], 0.0f32);
    for w in s.split_whitespace() {
        match w.strip_suffix("deg").and_then(|a| a.parse().ok()) {
            Some(a) => angle = a,
            None => found.push(colour(w)?),
        }
    }
    let (first, last) = (*found.first()?, *found.last()?);
    // From left to right both are the same; the steeper, the more they differ.
    let k = (1.0 - angle.to_radians().sin()) / 2.0;
    Some((first.mix(last, k), last.mix(first, k)))
}

/// The theme's own colours for charts, in an order in which neighbours differ. Where a theme has too few, others fill in.
fn colours(own: &[Color], back: Color, dark: bool) -> [Color; 8] {
    let mut left: Vec<Color> = own[1..].iter().filter(|c| **c != rgb(0)).map(|c| c.readable(back, 3.0)).collect();
    left.extend(series(dark));
    let mut out = [own[0]; 8];
    for i in 1..8 {
        // Far from the one before, and not the same as any other.
        let score = |c: &Color| c.apart(out[i - 1]).min(out[..i].iter().map(|o| c.apart(*o)).fold(1.0, f32::min) * 2.0);
        let good = left.iter().position(|c| score(c) > 0.1);
        let k = good.unwrap_or_else(|| (0..left.len()).max_by(|a, b| score(&left[*a]).total_cmp(&score(&left[*b]))).unwrap());
        out[i] = left.remove(k);
    }
    out
}

fn draw(c: &Shell, t: &Tokens, part: Part, s: State) -> Face {
    let f = super::draw(t, part, s);
    // People who need strong outlines get them in every state.
    let line = |of: Shown| if t.edge.0 == c.normal.line { of.line } else { t.edge.0 };
    let as_ = |of: Shown, ink: Color, radius: f32| Face { line: (of.width, line(of), line(of)), ..Face::new(of.fill, ink, radius) };
    // What lies over a fill so that it looks like the other one.
    let to = |from: Color, to: Color| to.a(((to.f()[3] - from.f()[3]) / (1.0 - from.f()[3]).max(0.01)).max(0.0));
    let round = |max: f32| if c.corner > 0.0 { max } else { 0.0 };
    let small = |f: Face| Face { scale: if s.press && !s.disabled { 0.97 } else { 1.0 }, ..f };
    let hot = (s.hover || s.open) && !s.disabled;
    let bad = t.bad.fill;
    match part {
        Part::Button(Kind::Plain) => {
            let own = as_(c.normal, t.ink, t.radius.control);
            let l = if hot { line(c.hover) } else { line(c.normal) };
            small(own.line(l).wash(s.pick(if s.open { to(c.normal.fill, c.hover.fill) } else { Color::CLEAR }, to(c.normal.fill, c.hover.fill), to(c.normal.fill, c.press))))
        }
        Part::Button(Kind::Quiet) => small(f),
        // As the shell's own questions show the answer that Enter gives, and the one that takes something away.
        Part::Button(k) => {
            let (own, ink) = if k == Kind::Danger { (bad, if hot || s.press { t.bad.ink } else { t.ink }) } else { (t.accent.fill, t.accent.ink) };
            let fill = if k == Kind::Danger { Color::CLEAR } else { own.a(0.14) };
            let edge = if k == Kind::Danger && !hot && !s.press { own.a(0.56) } else { own };
            small(Face::new(fill, ink, t.radius.control).line(edge).wash(s.pick(Color::CLEAR, own.a(0.14), own.a(0.26))))
        }
        // The shell lights up what has the keys like what the pointer is on. A window also has to say so while the pointer rests.
        Part::Field => {
            let now = if s.focus || s.open { c.focus } else if s.hover && !s.disabled { c.hover } else { c.normal };
            let f = as_(now, t.ink, t.radius.control);
            if s.bad { f.line(bad) } else if s.focus || s.open { f.line(t.accent.fill) } else { f }
        }
        Part::Check | Part::Radio => {
            let r = if part == Part::Radio { ROUND } else { t.radius.small };
            let f = as_(if s.on || s.mixed { c.chosen } else { c.normal }, t.ink, r).wash(s.pick(Color::CLEAR, c.hover.fill, c.press));
            if s.bad { f.line(bad) } else { f }
        }
        Part::Switch => as_(if s.on { c.chosen } else { c.normal }, t.ink, round(ROUND)).wash(s.pick(Color::CLEAR, to(c.normal.fill, c.hover.fill), c.hover.fill)),
        Part::Knob => Face::new(if s.on { t.ink } else { t.dim }, t.back, round(ROUND)),
        Part::Thumb => Face { line: (2.0, t.back, t.back), scale: s.pick(1.0, 1.15, 1.15), ..Face::new(t.ink, t.back, ROUND) },
        Part::Groove => Face::new(c.chosen.fill, t.ink, ROUND),
        Part::Bar => Face::new(t.ink, t.back, ROUND),
        Part::Segments => as_(c.normal, t.ink, t.radius.control),
        Part::Segment => as_(c.chosen, t.ink, t.radius.control),
        // Borders are enough to tell what is in front, so nothing throws a shadow.
        Part::Popup => Face { line: c.popup, shadow: None, ..f },
        Part::Row => Face { radius: if c.corner > 0.0 { f.radius } else { 0.0 }, ..f },
        Part::Dialog => Face { fill: t.back.into(), shadow: None, ..f }.line(t.accent.fill),
        Part::Item | Part::Nav => {
            let fill = if s.on { c.chosen.fill } else if s.press { c.press } else if s.hover { c.hover.fill } else { Color::CLEAR };
            Face::new(fill, t.ink, t.radius.control)
        }
        Part::Tab => as_(if s.on { c.chosen } else { Shown { fill: Color::CLEAR, width: 0.0, ..c.normal } }, if s.on { t.ink } else { t.dim }, t.radius.control).wash(if s.on { Color::CLEAR } else { s.pick(Color::CLEAR, c.hover.fill, c.press) }),
        Part::Side => Face::new(t.surface, t.ink, 0.0),
        Part::Badge(m) => Face { radius: round(8.0), ..Face::new(Color::CLEAR, t.mood(m).ink, 0.0) }.line(t.mood(m).ink.a(0.5)),
        Part::Key => as_(c.normal, t.dim, t.radius.small),
        _ => f,
    }
}
