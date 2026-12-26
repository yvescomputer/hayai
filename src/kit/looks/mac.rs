//! macOS 26 and later, measured from Apple's pictures in the Human Interface Guidelines: areas without outlines, nothing
//! that happens under the pointer, darker while pressed. Small and regular controls are rounded boxes, large ones capsules.

use super::*;
use crate::text::{Font, font};

pub fn tokens(dark: bool, accent: Option<Color>, density: Density) -> Tokens {
    let (white, black) = (rgb(0xFFFFFF), rgb(0x000000));
    let pick = |light: u32, d: u32| rgb(if dark { d } else { light });
    let back = pick(0xF7F7F7, 0x1E1E1E);
    let own = accent.unwrap_or(pick(0x0088FF, 0x0091FF));
    let mut accent = tone(own, back, dark);
    // White on everything that carries it, as on a Mac.
    if white.contrast(accent.fill) >= 1.9 {
        accent.on = white;
    }
    Tokens {
        look: Look::Mac, dark, density, rtl: false,
        back,
        surface: pick(0xFFFFFF, 0x282828),
        raised: pick(0xFFFFFF, 0x303030),
        well: if dark { white.a(0.10) } else { black.a(0.065) },
        control: if dark { white.a(0.11) } else { black.a(0.065) },
        field: if dark { white.a(0.05) } else { white },
        ink: if dark { white.a(0.88).over(back) } else { black.a(0.86).over(back) },
        dim: if dark { white.a(0.58).over(back) } else { black.a(0.56).over(back) },
        faint: if dark { white.a(0.42).over(back) } else { black.a(0.42).over(back) },
        off: if dark { white.a(0.88).over(back) } else { black.a(0.86).over(back) },
        line: if dark { white.a(0.10) } else { black.a(0.08) },
        edge: if dark { (white.a(0.12), white.a(0.12)) } else { (black.a(0.10), black.a(0.10)) },
        hover: Color::CLEAR,
        press: if dark { white.a(0.10) } else { black.a(0.09) },
        selection: accent.fill.a(if dark { 0.42 } else { 0.28 }),
        shadow: black.a(if dark { 0.45 } else { 0.24 }),
        shade: black.a(if dark { 0.4 } else { 0.2 }),
        series: series(dark),
        accent,
        good: tone(pick(0x34C759, 0x30D158), back, dark),
        caution: tone(pick(0xFF8D28, 0xFF9230), back, dark),
        bad: Tone { on: white, ..tone(pick(0xFF383C, 0xFF4245), back, dark) },
        font: if cfg!(target_os = "macos") { Font::SANS } else { font("SF Pro Text, SF Pro, Inter Variable") },
        mono: Font::MONO,
        text: Type {
            title: words(22.0, 700.0, 1.25, 0.0), heading: words(13.0, 700.0, 1.3, 0.0), body: words(13.0, 400.0, 1.3, 0.0),
            control: words(13.0, 500.0, 1.25, 0.0), label: words(13.0, 400.0, 1.3, 0.0), note: words(11.0, 400.0, 1.3, 0.0), bar: words(15.0, 600.0, 1.3, 0.0),
        },
        radius: Radii { small: 5.0, control: 6.0, large: ROUND, popup: 13.0, card: 12.0 },
        smooth: 0.6,
        disabled: 0.4,
        size: Sizes {
            control: density.pick([18.0, 20.0, 24.0], [20.0, 24.0, 30.0], [24.0, 30.0, 36.0]), pad: 12.0, field_pad: 8.0, gap: 7.0, space: 14.0, card_pad: 14.0, icon: 14.0,
            check: 16.0, dot: [6.0; 3], switch: (54.0, 24.0), knob: [(32.0, 20.0), (32.0, 20.0), (34.0, 20.0)], knob_gap: 2.0,
            groove: 6.0, thumb: (23.0, 18.0), thumb_dot: [0.0; 3], progress: 6.0, track: 6.0, row: 24.0, popup_pad: 5.0, segment_gap: 0.0, bar: 52.0, side: 220.0, float: 8.0,
        },
        glass: Material { blur: 30.0, tint: pick(0xF4F4F4, 0x2A2A2A).a(0.80), saturation: 1.8, refraction: 6.0, rim: if dark { 0.18 } else { 0.35 } },
        moves: Moves { quick: Spring { response: 0.15, damping: 1.0 }, slide: Spring { response: 0.3, damping: 0.78 }, pop: Spring { response: 0.25, damping: 0.85 } },
        ring: FocusRing { color: accent.fill.a(0.5), width: 3.5, gap: 0.0 },
        names: Names::ENGLISH,
        ways: Ways { tick: Tick::Start, wait: Wait::Petals, opens: [icons::CHOOSE, icons::DOWN], over: true, strong: false, title_first: false },
        home: false,
        draw: Rc::new(draw),
    }
}

fn draw(t: &Tokens, part: Part, s: State) -> Face {
    let f = super::draw(t, part, s);
    let (white, black) = (rgb(0xFFFFFF), rgb(0x000000));
    let flat = |f: Face| Face { line: Face::NONE.line, ..f };
    // What is grabbed turns to glass and swells a little.
    let held = |f: Face, by: f32| if s.press { Face { fill: white.a(0.55).into(), line: (1.0, white.a(0.9), white.a(0.5)), scale: by, ..f } } else { f };
    match part {
        Part::Button(Kind::Primary) if !s.disabled => Face { wash: s.pick(Color::CLEAR, Color::CLEAR, black.a(0.14)), ..f },
        // Without its colour while it cannot be pressed.
        Part::Button(Kind::Primary) => Face::new(t.control, t.ink, f.radius),
        // As grey as the others. The red words say enough.
        Part::Button(Kind::Danger) => Face::new(t.control, t.bad.fill, f.radius).wash(s.pick(Color::CLEAR, Color::CLEAR, t.press)),
        Part::Button(_) => flat(f),
        Part::Field if (s.focus || s.open) && !s.disabled => {
            let c = if s.bad { t.bad.fill } else { t.accent.fill };
            Face { shadow: Some(crate::base::Shadow { color: c.a(0.5), x: 0.0, y: 0.0, blur: 0.0, spread: 3.0 }), ..f.line(c.a(0.5)) }
        }
        Part::Check | Part::Radio if !s.on && !s.mixed && !s.bad => Face { fill: t.well.into(), ..flat(f) },
        Part::Switch if !s.on => Face::new(if t.dark { white.a(0.17) } else { black.a(0.12) }, t.ink, ROUND),
        // The chosen row carries the accent, as in every menu here.
        Part::Row if s.hover || s.focus || s.press => Face::new(t.accent.fill, t.accent.on, f.radius),
        Part::Segments => Face::new(t.well, t.ink, ROUND),
        Part::Segment => Face::new(t.accent.fill, t.accent.on, ROUND),
        Part::Popup => {
            let f = Face { native: t.home, far: Some(shade(t.shadow.a(0.10), 1.0, 3.0)), ..f }.shadow(t.shadow, 10.0, 34.0);
            if t.dark { f.edge(white.a(0.22), white.a(0.12)) } else { f.line(black.a(0.13)) }
        }
        // Glass above the content. The corners run along those of the window.
        Part::Side | Part::Tools => {
            // Wide glass over an even area: hardly anything to bend.
            let glass = Material { refraction: 0.0, rim: t.glass.rim * 0.4, ..t.glass };
            let f = Face { material: Some(glass), native: t.home, ..Face::new(Color::CLEAR, t.ink, if part == Part::Side { 18.0 } else { ROUND }) };
            let f = f.shadow(t.shadow.a(if t.dark { 0.3 } else { 0.10 }), 2.0, 12.0);
            if t.dark { f.edge(white.a(0.12), white.a(0.07)) } else { f.edge(black.a(0.05), black.a(0.09)) }
        }
        Part::Card => Face { line: (1.0, t.line.a(0.05), t.line.a(0.05)), ..f },
        Part::Thumb => held(f.shadow(black.a(if t.dark { 0.35 } else { 0.16 }), 1.0, 6.0), 1.25),
        Part::Knob => held(f.shadow(black.a(0.12), 1.0, 4.0), 1.15),
        Part::Key => flat(f),
        Part::TabLine => Face::new(t.well, t.ink, ROUND),
        Part::Dialog => Face { radius: 26.0, ..f }.line(if t.dark { white.a(0.16) } else { black.a(0.10) }),
        // The accent only where the keyboard is, grey elsewhere. Nothing happens under the pointer.
        Part::Item if s.on && s.focus => Face::new(t.accent.fill, t.accent.on, 6.0),
        Part::Item => Face::new(if s.on { t.well } else if s.press { t.press } else { Color::CLEAR }, t.ink, 6.0),
        Part::Nav => Face { fill: if s.on { t.well } else { Color::CLEAR }.into(), radius: 8.0, ..f },
        Part::Tab => Face { fill: if s.on { t.control } else { Color::CLEAR }.into(), radius: ROUND, ..flat(f) },
        _ => f,
    }
}
