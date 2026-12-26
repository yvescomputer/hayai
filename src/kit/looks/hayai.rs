//! Hayai's own look: ink and vermilion, like a stamp on paper. Neutral areas with a trace of warmth, one strong
//! colour for what matters, edges that catch a little light, and glass only for what lies above everything else.

use super::*;
use crate::text::Font;

const SHU: Color = rgb(0xF0452A);

pub fn tokens(dark: bool, accent: Option<Color>, density: Density) -> Tokens {
    let white = rgb(0xFFFFFF);
    let black = rgb(0x000000);
    let back = if dark { rgb(0x111012) } else { rgb(0xF5F4F2) };
    let accent = accent.unwrap_or(if dark { SHU } else { rgb(0xE63A20) });
    let accent = tone(accent, back, dark);
    let c = density.pick([24.0, 28.0, 34.0], [28.0, 34.0, 42.0], [34.0, 42.0, 50.0]);
    let sp = density.pick(0.75, 1.0, 1.25);
    let text = density.pick(-0.5, 0.0, 0.5);
    Tokens {
        look: Look::Hayai, dark, density, rtl: false,
        back,
        surface: if dark { rgb(0x19181B) } else { white },
        raised: if dark { rgb(0x232226) } else { white },
        well: if dark { white.a(0.075) } else { black.a(0.06) },
        control: if dark { white.a(0.075) } else { white },
        field: if dark { black.a(0.28) } else { white },
        ink: if dark { rgb(0xF5F2EF) } else { rgb(0x1C1A19) },
        dim: if dark { rgb(0xA9A4A0) } else { rgb(0x6B6662) },
        faint: if dark { rgb(0x7D7875) } else { rgb(0x96908B) },
        off: if dark { rgb(0xF5F2EF) } else { rgb(0x1C1A19) },
        line: if dark { white.a(0.075) } else { black.a(0.08) },
        edge: if dark { (white.a(0.17), white.a(0.08)) } else { (black.a(0.09), black.a(0.17)) },
        hover: if dark { white.a(0.055) } else { black.a(0.04) },
        press: if dark { black.a(0.22) } else { black.a(0.085) },
        selection: accent.fill.a(0.28),
        shadow: if dark { black.a(0.55) } else { rgb(0x2B1D12).a(0.18) },
        shade: rgb(0x05060A).a(if dark { 0.55 } else { 0.30 }),
        accent,
        good: if dark { tone(rgb(0x4CC38A), back, dark) } else { tone(rgb(0x1E8A57), back, dark) },
        caution: if dark { tone(rgb(0xF2B24C), back, dark) } else { tone(rgb(0xB87308), back, dark) },
        // Next to vermilion, what destroys has to be another red.
        bad: if dark { tone(rgb(0xE5386D), back, dark) } else { tone(rgb(0xCE1F55), back, dark) },
        series: series(dark),
        font: Font::UI,
        mono: Font::MONO,
        text: Type {
            title: words(26.0 + text * 2.0, 680.0, 1.2, -0.02), heading: words(16.0 + text, 640.0, 1.3, -0.01), body: words(14.0 + text, 420.0, 1.5, 0.0),
            control: words(13.5 + text, 560.0, 1.3, 0.0), label: words(13.0 + text, 560.0, 1.35, 0.0), note: words(12.5 + text, 420.0, 1.4, 0.0), bar: words(14.0 + text, 640.0, 1.3, 0.0),
        },
        radius: Radii { small: 5.5, control: density.pick(8.0, 10.0, 12.0), large: density.pick(8.0, 10.0, 12.0), popup: 14.0, card: 18.0 },
        smooth: 0.6,
        disabled: 0.42,
        size: Sizes {
            control: c, pad: 14.0 * sp, field_pad: 11.0 * sp, gap: 8.0, space: (16.0 * sp).round(), card_pad: (20.0 * sp).round(), icon: 16.0,
            check: 18.0, dot: [8.0, 9.0, 6.0], switch: (40.0, 24.0), knob: [(18.0, 18.0), (19.0, 18.0), (23.0, 18.0)], knob_gap: 3.0,
            groove: 5.0, thumb: (12.0, 20.0), thumb_dot: [0.0; 3], progress: 6.0, track: 6.0, row: density.pick(28.0, 32.0, 40.0), popup_pad: 5.0, segment_gap: 3.0, bar: 52.0, side: 232.0, float: 0.0,
        },
        glass: Material { blur: 26.0, tint: if dark { rgb(0x232226).a(0.80) } else { white.a(0.82) }, saturation: 1.6, refraction: 5.0, rim: if dark { 0.16 } else { 0.3 } },
        moves: Moves { quick: Spring { response: 0.18, damping: 1.0 }, slide: Spring { response: 0.28, damping: 0.8 }, pop: Spring { response: 0.3, damping: 0.62 } },
        ring: FocusRing { color: accent.fill.a(0.9), width: 2.0, gap: 2.0 },
        names: Names::ENGLISH,
        ways: Ways { tick: Tick::End, wait: Wait::Comet, opens: [icons::CHOOSE; 2], over: false, strong: false, title_first: false },
        home: false,
        draw: Rc::new(draw),
    }
}

fn draw(t: &Tokens, part: Part, s: State) -> Face {
    let f = super::draw(t, part, s);
    let white = rgb(0xFFFFFF);
    let small = |a: f32| shade(t.shadow.a(a), 1.0, 2.0);
    match part {
        // Buttons give way under the finger.
        Part::Button(k @ (Kind::Primary | Kind::Danger)) => {
            let c = if k == Kind::Danger { t.bad.fill } else { t.accent.fill };
            Face {
                fill: lit(c, 0.10), line: (1.0, white.a(0.26), white.a(0.04)), scale: s.pick(1.0, 1.0, 0.97),
                shadow: (!s.disabled).then(|| s.pick(shade(c.a(0.30), 3.0, 10.0), shade(c.a(0.42), 4.0, 16.0), shade(c.a(0.30), 1.0, 4.0))), ..f
            }
        }
        Part::Button(Kind::Plain) => Face { scale: s.pick(1.0, 1.0, 0.97), shadow: (!s.disabled && !t.dark).then(|| small(0.07)), ..f },
        Part::Button(Kind::Quiet) => Face { scale: s.pick(1.0, 1.0, 0.97), ..f },
        Part::Field if (s.focus || s.open || s.bad) && !s.disabled => {
            // A soft glow around the line.
            let c = if s.bad { t.bad.fill } else { t.accent.fill };
            Face { shadow: Some(crate::base::Shadow { color: c.a(0.22), x: 0.0, y: 0.0, blur: 0.0, spread: 3.0 }), ..f }
        }
        Part::Field => Face { inner: Some(shade(t.shadow.a(if t.dark { 0.25 } else { 0.05 }), 1.0, 2.0)), ..f },
        Part::Check | Part::Radio => {
            let f = if s.on || s.mixed { Face { fill: lit(t.accent.fill, 0.10), line: (1.0, white.a(0.22), white.a(0.04)), ..f } } else if s.bad { f } else {
                // They have nothing but their outline to be seen by.
                f.edge(t.ink.a(0.26), t.ink.a(if t.dark { 0.20 } else { 0.34 }))
            };
            Face { scale: s.pick(1.0, 1.0, 0.9), ..f }
        }
        Part::Switch if s.on => Face { fill: lit(t.accent.fill, 0.06), radius: 9.0, ..f },
        Part::Switch => Face { radius: 9.0, inner: Some(shade(t.shadow.a(if t.dark { 0.3 } else { 0.08 }), 1.0, 2.0)), ..f },
        Part::Knob | Part::Thumb => Face { radius: 6.0, fill: Fill::vertical(white, rgb(0xF1EEEB)), shadow: Some(shade(t.shadow.a(if t.dark { 0.5 } else { 0.22 }), 1.0, 3.0)), far: Some(shade(t.shadow.a(0.12), 0.0, 1.0)), scale: if part == Part::Thumb { s.pick(1.0, 1.08, 1.12) } else { 1.0 }, ..f },
        Part::Segment => Face {
            fill: if t.dark { white.a(0.13).into() } else { white.into() }, line: if t.dark { (1.0, white.a(0.14), white.a(0.04)) } else { (1.0, t.shadow.a(0.06), t.shadow.a(0.10)) },
            shadow: Some(shade(t.shadow.a(if t.dark { 0.3 } else { 0.10 }), 1.0, 3.0)), ..f
        },
        Part::Card => Face {
            line: if t.dark { (1.0, white.a(0.10), white.a(0.045)) } else { (1.0, t.shadow.a(0.05), t.shadow.a(0.10)) },
            shadow: Some(shade(t.shadow.a(if t.dark { 0.25 } else { 0.05 }), 1.0, 3.0)), far: Some(shade(t.shadow.a(if t.dark { 0.2 } else { 0.05 }), 8.0, 28.0)), ..f
        },
        Part::Dialog if t.dark => f.edge(white.a(0.16), white.a(0.06)),
        Part::Tab if s.on => Face {
            line: if t.dark { (1.0, white.a(0.14), white.a(0.05)) } else { (1.0, t.shadow.a(0.06), t.shadow.a(0.12)) }, shadow: Some(shade(t.shadow.a(if t.dark { 0.3 } else { 0.07 }), 1.0, 3.0)), ..f
        },
        Part::Side => Face::new(t.ink.a(if t.dark { 0.03 } else { 0.025 }), t.ink, 0.0),
        Part::Key => Face { shadow: Some(shade(t.shadow.a(if t.dark { 0.4 } else { 0.10 }), 1.0, 1.0)), ..f },
        _ => f,
    }
}
