//! The looks. Each file turns a few choices into finished `Tokens`, and draws its parts.

pub(super) mod fluent;
pub(super) mod hayai;
pub(super) mod mac;
pub(super) mod omarchy;

use super::{icons, tokens::*};
use crate::base::{Color, Fill, Material, Spring};
use crate::ui::FocusRing;
use std::rc::Rc;

/// How parts are drawn from tokens alone. Looks change what they do differently.
fn draw(t: &Tokens, part: Part, s: State) -> Face {
    let r = &t.radius;
    let edge = |f: Face| Face { line: (1.0, t.edge.0, t.edge.1), ..f };
    let wash = s.pick(Color::CLEAR, t.hover, t.press);
    match part {
        Part::Button(Kind::Plain) => edge(Face::new(t.control, t.ink, r.control)).wash(if s.open { t.hover } else { wash }),
        Part::Button(Kind::Quiet) => Face::new(Color::CLEAR, t.ink, r.control).wash(if s.open { t.hover } else { wash }),
        Part::Button(k) => {
            let c = if k == Kind::Danger { t.bad } else { t.accent };
            Face::new(c.fill, c.on, r.control).wash(s.pick(Color::CLEAR, c.on.a(0.1), WHITE_OFF.a(0.14)))
        }
        Part::Field => {
            let line = if s.bad { t.bad.fill } else if s.focus || s.open { t.accent.fill } else { t.edge.1 };
            let top = if s.bad || s.focus || s.open { line } else { t.edge.0 };
            Face::new(t.field, t.ink, r.control).edge(top, line)
        }
        Part::Check | Part::Radio => {
            let r = if part == Part::Radio { ROUND } else { r.small };
            if s.on || s.mixed {
                let c = if s.bad { t.bad } else { t.accent };
                Face::new(c.fill, c.on, r).wash(s.pick(Color::CLEAR, c.on.a(0.1), WHITE_OFF.a(0.14)))
            } else {
                let f = Face::new(t.field, t.ink, r).wash(wash);
                if s.bad { f.line(t.bad.fill) } else { edge(f) }
            }
        }
        Part::Switch => {
            let f = if s.on { Face::new(t.accent.fill, t.accent.on, ROUND) } else { Face::new(t.ink.a(0.15), t.ink, ROUND) };
            f.wash(s.pick(Color::CLEAR, t.hover, t.press))
        }
        Part::Knob | Part::Thumb => Face::new(rgb(0xFFFFFF), t.accent.fill, ROUND).shadow(t.shadow.a(0.28), 1.0, 3.0),
        Part::ThumbDot => Face::new(t.accent.fill, t.accent.on, ROUND),
        Part::Groove => Face::new(t.well, t.ink, ROUND),
        Part::Bar => Face::new(t.accent.fill, t.accent.on, ROUND),
        Part::Segments => Face::new(t.well, t.dim, r.control),
        Part::Segment => Face::new(t.surface, t.ink, (r.control - t.size.segment_gap).max(0.0)),
        Part::Card => Face::new(t.surface, t.ink, r.card).line(t.line),
        Part::Popup => Face { material: Some(t.glass), ..Face::new(Color::CLEAR, t.ink, r.popup) }.shadow(t.shadow, 12.0, 36.0),
        Part::Row => Face::new(if s.focus || s.hover || s.press { t.hover } else { Color::CLEAR }, t.ink, (r.popup - t.size.popup_pad).max(0.0)),
        Part::Dialog => Face::new(t.raised, t.ink, r.popup.max(r.card)).line(t.line).shadow(t.shadow, 24.0, 80.0),
        Part::Item => {
            let fill = if s.on { if s.focus { t.accent.soft } else { t.well } } else if s.hover || s.press { t.hover } else { Color::CLEAR };
            Face::new(fill, t.ink, r.control.min(8.0))
        }
        Part::Nav => {
            let f = Face::new(if s.on { t.accent.soft } else { Color::CLEAR }, if s.on { t.accent.ink } else { t.ink }, r.control.min(8.0));
            f.wash(if s.on { Color::CLEAR } else { wash })
        }
        Part::ItemMark | Part::Foot => Face::NONE,
        Part::Tab => {
            let f = Face::new(if s.on { t.surface } else { Color::CLEAR }, if s.on { t.ink } else { t.dim }, r.control.min(9.0));
            if s.on { f.line(t.line) } else { f.wash(wash) }
        }
        Part::TabLine => Face::new(t.accent.fill, t.accent.on, ROUND),
        Part::Badge(m) => {
            let c = t.mood(m);
            Face::new(c.soft, c.ink, ROUND)
        }
        Part::Key => Face::new(t.control, t.dim, r.small).edge(t.edge.0, t.edge.1),
        Part::Link => Face::new(Color::CLEAR, t.accent.ink, r.small),
        Part::Skeleton => Face::new(t.well, t.ink, r.small),
        Part::Side | Part::Main | Part::Tools => Face::new(Color::CLEAR, t.ink, 0.0),
    }
}

use crate::base::rgb;
/// Presses darken what is coloured, in dark and in light.
const WHITE_OFF: Color = rgb(0x000000);

/// Lighter above, for things that catch some light.
fn lit(c: Color, by: f32) -> Fill {
    Fill::vertical(c.mix(rgb(0xFFFFFF), by), c)
}

/// Told apart by people who see fewer colours too, as long as the order stays.
fn series(dark: bool) -> [Color; 8] {
    if dark { [0x338CED, 0xE76624, 0x00A888, 0xD28E05, 0xE24D8B, 0x0AAC23, 0x9887EF, 0xEB6263] } else { [0x257DE0, 0xF47230, 0x00B894, 0xF2A600, 0xEE7FAC, 0x008A17, 0x6A4CE2, 0xEC4647] }.map(rgb)
}

const PLAIN_GLASS: Material = Material { blur: 28.0, tint: Color::CLEAR, saturation: 1.5, refraction: 0.0, rim: 0.0 };
