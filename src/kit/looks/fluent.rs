//! Windows 11, after docs/FLUENT.md: quiet fills, depth through a stronger edge at the bottom, knobs and dots that
//! grow under the pointer. Every state has its own colours, also being disabled, so nothing fades as a whole.

use super::*;
use crate::text::{Font, font};

const WHITE: Color = rgb(0xFFFFFF);
const BLACK: Color = rgb(0x000000);
/// Black or white with this much of 255, as Microsoft writes it down.
const fn black(a: u32) -> Color {
    Color(a << 24)
}
const fn white(a: u32) -> Color {
    Color(a << 24 | 0xFFFFFF)
}

/// Windows has a scale of seven shades for each accent. These are its rules for the usual blue, for any colour.
struct Accent {
    fill: Color,
    /// For words on the window.
    ink: Color,
}
fn accent(c: Color, dark: bool) -> Accent {
    if c == rgb(0x0078D4) {
        return if dark { Accent { fill: rgb(0x4CC2FF), ink: rgb(0x99EBFF) } } else { Accent { fill: rgb(0x0067C0), ink: rgb(0x003E92) } };
    }
    let lighter = |k: f32| c.lightness(|l| l + (1.0 - l) * k);
    let darker = |k: f32| c.lightness(|l| l * k);
    if dark { Accent { fill: lighter(0.4), ink: lighter(0.66) } } else { Accent { fill: darker(0.9), ink: darker(0.69) } }
}

pub fn tokens(dark: bool, own: Option<Color>, density: Density) -> Tokens {
    let two = |light: Color, d: Color| if dark { d } else { light };
    let back = two(rgb(0xF3F3F3), rgb(0x202020));
    let own = accent(own.unwrap_or(rgb(0x0078D4)), dark);
    let surface = two(white(0xB3), white(0x0D)).over(back);
    let solid = |c: u32, soft: u32| Tone { soft: rgb(soft), ink: rgb(c).readable(rgb(soft), 4.5), ..tone(rgb(c), back, dark) };
    let raised = two(rgb(0xF9F9F9), rgb(0x2C2C2C));
    let text = |light: u32, d: u32| two(black(light), white(d)).over(back);
    Tokens {
        look: Look::Fluent, dark, density, rtl: false,
        back,
        surface,
        raised,
        well: two(black(0x0F), white(0x12)),
        control: two(white(0xB3), white(0x0F)),
        field: two(white(0xB3), white(0x0F)),
        ink: text(0xE4, 0xFF),
        dim: text(0x9E, 0xC5),
        faint: text(0x9E, 0xC5),
        off: text(0x5C, 0x5D),
        line: two(black(0x0F), white(0x15)),
        edge: two2(dark, (black(0x0F), black(0x29)), (white(0x18), white(0x12))),
        hover: two(black(0x09), white(0x0F)),
        press: two(black(0x06), white(0x0A)),
        selection: own.fill.a(0.4),
        shadow: black(two2(dark, 0x24, 0x42)),
        shade: black(0x4D),
        series: series(dark),
        accent: Tone { fill: own.fill, on: if own.fill.contrast(WHITE) >= 3.0 { WHITE } else { BLACK }, ink: own.ink.readable(surface, 4.5), soft: own.fill.a(if dark { 0.18 } else { 0.10 }) },
        good: if dark { solid(0x6CCB5F, 0x393D1B) } else { solid(0x0F7B0F, 0xDFF6DD) },
        caution: if dark { solid(0xFCE100, 0x433519) } else { solid(0x9D5D00, 0xFFF4CE) },
        bad: if dark { solid(0xFF99A4, 0x442726) } else { solid(0xC42B1C, 0xFDE7E9) },
        font: if cfg!(windows) { font("system-ui") } else { font("Segoe UI Variable, Segoe UI, Selawik, Noto Sans, Open Sans, sans-serif") },
        mono: Font::MONO,
        text: Type {
            title: words(28.0, 600.0, 36.0 / 28.0, 0.0), heading: words(20.0, 600.0, 1.4, 0.0), body: words(14.0, 400.0, 20.0 / 14.0, 0.0),
            control: words(14.0, 400.0, 20.0 / 14.0, 0.0), label: words(14.0, 400.0, 20.0 / 14.0, 0.0), note: words(12.0, 400.0, 16.0 / 12.0, 0.0), bar: words(12.0, 400.0, 16.0 / 12.0, 0.0),
        },
        radius: Radii { small: 4.0, control: 4.0, large: 4.0, popup: 8.0, card: 8.0 },
        smooth: 0.0,
        disabled: 1.0,
        size: Sizes {
            control: density.pick([22.0, 26.0, 32.0], [24.0, 32.0, 40.0], [32.0, 40.0, 48.0]), pad: 12.0, field_pad: 11.0, gap: 8.0, space: 16.0, card_pad: 16.0, icon: 16.0,
            check: 20.0, dot: [12.0, 14.0, 10.0], switch: (40.0, 20.0), knob: [(12.0, 12.0), (14.0, 14.0), (17.0, 14.0)], knob_gap: 4.0,
            groove: 4.0, thumb: (20.0, 20.0), thumb_dot: [10.3, 14.0, 8.5], progress: 3.0, track: 1.0, row: density.pick(28.0, 34.0, 40.0), popup_pad: 4.0, segment_gap: 0.0, bar: 48.0, side: 260.0, float: 0.0,
        },
        glass: Material { blur: 30.0, tint: two(rgb(0xFCFCFC), rgb(0x2C2C2C)).a(two2(dark, 0.86, 0.90)), saturation: 1.25, ..PLAIN_GLASS },
        moves: Moves { quick: Spring { response: 0.12, damping: 1.0 }, slide: Spring { response: 0.24, damping: 1.0 }, pop: Spring { response: 0.24, damping: 1.0 } },
        ring: FocusRing { color: two(black(0xE4), WHITE), width: 2.0, gap: 1.0 },
        names: Names::ENGLISH,
        ways: Ways { tick: Tick::Bar, wait: Wait::Arc, opens: [icons::DOWN; 2], over: true, strong: false, title_first: true },
        home: false,
        draw: Rc::new(draw),
    }
}
fn two2<T>(dark: bool, light: T, d: T) -> T {
    if dark { d } else { light }
}

fn draw(t: &Tokens, part: Part, s: State) -> Face {
    let two = |light: Color, d: Color| if t.dark { d } else { light };
    let f = super::draw(t, part, s);
    // Strokes: around controls, and the one check boxes, switches and grooves are drawn with.
    let line = two(black(0x0F), white(0x12));
    let strong = if s.disabled { two(black(0x37), white(0x28)) } else { two(black(0x72), white(0x8B)) };
    let gone = two(black(0x37), white(0x28));
    let gone_on = two(WHITE, white(0x87));
    let filled = |c: Tone| if s.disabled { gone } else { c.fill.a(s.pick(1.0, 0.9, 0.8)) };
    let control = if s.disabled { two(rgb(0xF9F9F9).a(0.302), white(0x0B)) } else { s.pick(t.control, two(rgb(0xF9F9F9).a(0.502), white(0x15)), two(rgb(0xF9F9F9).a(0.302), white(0x08))) };
    let hollow = if s.disabled { Color::CLEAR } else { s.pick(two(black(0x06), black(0x19)), two(black(0x0F), white(0x0B)), two(black(0x18), white(0x12))) };
    let ink = if s.disabled { t.off } else { t.ink };
    match part {
        // Fills change here instead of something being laid over them.
        Part::Button(Kind::Plain) => {
            let f = Face::new(control, if s.press && !s.disabled { t.dim } else { ink }, f.radius);
            match (s.press || s.disabled, t.dark) {
                (true, _) => f.line(line),
                (_, false) => f.line(line).foot(1.0, black(0x1C)),
                // Light falls from above in the dark.
                (_, true) => f.line(line).foot(-1.0, white(0x08)),
            }
        }
        Part::Button(Kind::Quiet) => Face { ink: if s.press && !s.disabled { t.dim } else { ink }, ..f },
        Part::Button(k) => {
            let c = if k == Kind::Danger { t.bad } else { t.accent };
            let f = Face::new(filled(c), if s.disabled { gone_on } else if s.press { c.on.a(if t.dark { 0.5 } else { 0.7 }) } else { c.on }, f.radius);
            if s.press || s.disabled { f } else { f.line(white(0x14)).foot(1.0, black(if t.dark { 0x23 } else { 0x66 })) }
        }
        Part::Field if s.disabled => Face::new(control, ink, f.radius).line(line),
        Part::Field if s.bad => Face::new(two(WHITE, rgb(0x1E1E1E).a(0.702)), ink, f.radius).line(line).foot(if s.focus { 2.0 } else { 1.0 }, t.bad.fill),
        Part::Field if s.focus || s.open => Face::new(two(WHITE, rgb(0x1E1E1E).a(0.702)), ink, f.radius).line(line).foot(2.0, t.accent.fill),
        Part::Field => Face::new(s.pick(t.field, two(rgb(0xF9F9F9).a(0.502), white(0x15)), control), ink, f.radius).line(line).foot(1.0, strong),
        Part::Check | Part::Radio if s.on || s.mixed => Face::new(filled(if s.bad { t.bad } else { t.accent }), if s.disabled { gone_on } else { t.accent.on }, f.radius),
        Part::Check | Part::Radio => Face::new(hollow, t.ink, f.radius).line(if s.bad { t.bad.fill } else if s.press { gone } else { strong }),
        Part::Switch if s.on => Face::new(filled(t.accent), t.accent.on, ROUND),
        Part::Switch => Face::new(hollow, t.ink, ROUND).line(strong),
        Part::Knob => Face::new(match (s.on, s.disabled) { (true, false) => t.accent.on, (true, true) => gone_on, (false, false) => t.dim, _ => t.off }, t.ink, ROUND),
        Part::Thumb => Face::new(two(WHITE, rgb(0x454545)), t.ink, ROUND).edge(line, two(black(0x29), white(0x18))),
        Part::ThumbDot | Part::Bar => Face::new(filled(t.accent), t.accent.on, ROUND),
        Part::Groove => Face::new(strong, t.ink, 2.0),
        // As in the Segmented control of the Windows Community Toolkit.
        Part::Segments => Face::new(two(black(0x06), black(0x19)), ink, f.radius).line(line),
        Part::Segment => {
            let f = Face::new(two(WHITE, white(0x15)), ink, f.radius);
            if t.dark { f.line(line).foot(-1.0, white(0x08)) } else { f.line(line).foot(1.0, black(0x1C)) }
        }
        // The content lies on a sheet of its own, the rest on the window.
        Part::Main => Face::new(two(white(0x80), rgb(0x3A3A3A).a(0.302)), t.ink, 8.0).line(two(black(0x0F), black(0x19))),
        Part::Card => f.line(two(black(0x0F), black(0x19))),
        Part::Popup => Face { native: t.home, ..f }.line(two(black(0x0F), black(0x33))).shadow(t.shadow, 8.0, 16.0),
        Part::Row => {
            let fill = if s.press { t.press } else if s.hover || s.focus || s.on { t.hover } else { Color::CLEAR };
            Face::new(fill, if s.press { t.dim } else { t.ink }, 4.0)
        }
        Part::Link => Face { ink: if s.disabled { t.off } else { t.accent.ink.a(if s.press { 0.7 } else { 1.0 }) }, ..f },
        Part::Key => f.line(line),
        Part::Dialog => Face { fill: two(WHITE, rgb(0x2B2B2B)).into(), ..f }.line(rgb(0x757575).a(0.4)).shadow(black(if t.dark { 0x5E } else { 0x30 }), 32.0, 64.0),
        Part::Foot => Face::new(t.back, t.ink, 0.0).line(two(black(0x0F), black(0x19))),
        // The chosen one has the bar in the accent colour at its side.
        Part::Item | Part::Nav => {
            let fill = if s.press && !s.on { t.press } else if s.on || s.hover { t.hover } else { Color::CLEAR };
            Face::new(fill, if s.press { t.dim } else { t.ink }, 4.0).wash(if s.on && s.hover { t.press } else { Color::CLEAR })
        }
        Part::ItemMark => Face::new(t.accent.fill, t.accent.on, 1.5),
        Part::Tab => {
            let f = Face::new(if s.on { t.raised } else { s.pick(Color::CLEAR, t.hover, t.press) }, if s.on { t.ink } else { t.dim }, 8.0);
            if s.on { f.line(line) } else { f }
        }
        _ => f,
    }
}
