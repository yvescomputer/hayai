//! The numbers and colours of an element: reading them, changing them while the app runs, and
//! writing the change down as code.

use super::{Site, kit::*};
use crate::{base::*, reactive::{Signal, effect, signal}, scene::{Cursor, Request}, ui::*};
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Num {
    PadL, PadT, PadR, PadB, GapX, GapY, Width, Height, Grow, Radius, Smooth, Border, ShadowY, ShadowBlur,
    Size, Weight, Line, Tracking, Opacity, Scale, Rotate, GlassBlur, Refraction,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Hue {
    Fill(u8), Text, BorderTop, BorderBottom, Shadow, Tint,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum What {
    Num(Num),
    Hue(Hue),
}

thread_local! {
    /// Values before the first change, by element.
    static BEFORE: RefCell<HashMap<NodeId, (Site, Vec<(What, f32, Color)>)>> = RefCell::default();
    /// What the panel shows right now, kept up to date.
    static SHOWN: RefCell<(Vec<(Num, Signal<f32>)>, Vec<(Hue, Signal<Color>)>)> = RefCell::default();
}

impl Num {
    /// How it is called, and how much one step of dragging changes it.
    pub fn about(self) -> (&'static str, f32) {
        use Num::*;
        match self {
            PadL => ("left", 1.0), PadT => ("top", 1.0), PadR => ("right", 1.0), PadB => ("bottom", 1.0),
            GapX => ("gap x", 1.0), GapY => ("gap y", 1.0), Width => ("width", 1.0), Height => ("height", 1.0), Grow => ("grow", 0.25),
            Radius => ("radius", 1.0), Smooth => ("smooth", 0.05), Border => ("border", 0.5), ShadowY => ("shadow y", 1.0), ShadowBlur => ("blur", 1.0),
            Size => ("size", 0.5), Weight => ("weight", 10.0), Line => ("line height", 0.05), Tracking => ("tracking", 0.005),
            Opacity => ("opacity", 0.02), Scale => ("scale", 0.01), Rotate => ("rotate", 1.0), GlassBlur => ("glass blur", 1.0), Refraction => ("refraction", 1.0),
        }
    }
    fn limits(self) -> (f32, f32) {
        use Num::*;
        match self {
            Smooth | Opacity => (0.0, 1.0),
            Weight => (100.0, 900.0),
            Rotate | ShadowY | Tracking => (-1000.0, 1000.0),
            Size => (1.0, 400.0),
            _ => (0.0, 10000.0),
        }
    }
    /// None if the element has nothing of the kind.
    pub fn get(self, u: &crate::ui::Ui, id: NodeId) -> Option<f32> {
        use Num::*;
        let n = u.n(id);
        let px = |l: PLen| if let Len::Px(v) = l.get() { Some(v) } else { None };
        let text = u.nodes.text_of(n.text).map(|t| &t.1);
        let props = n.layer.as_ref().map(|l| &l.1);
        Some(match self {
            PadL => n.st.pad[0], PadT => n.st.pad[1], PadR => n.st.pad[2], PadB => n.st.pad[3],
            GapX => n.st.gap[0], GapY => n.st.gap[1],
            Width => px(n.st.w)?, Height => px(n.st.h)?, Grow => Some(n.st.grow).filter(|g| *g > 0.0)?,
            Radius => n.radius, Smooth => n.smoothing, Border => n.border()?.0, ShadowY => n.shadow()?.y, ShadowBlur => n.shadow()?.blur,
            Size => text?.size, Weight => text?.weight, Line => text?.line_height, Tracking => text?.tracking,
            Opacity => props?.opacity, Scale => props?.scale, Rotate => props?.rotate.to_degrees(),
            GlassBlur => props?.material?.blur, Refraction => props?.material?.refraction,
        })
    }
    fn put(self, id: NodeId, v: f32) {
        use Num::*;
        let el = El(id);
        let has_layer = ui(|u| u.n(id).layer.is_some());
        match self {
            PadL | PadT | PadR | PadB | GapX | GapY | Width | Height | Grow => _ = el.layout(|n| match self {
                PadL => n.st.pad[0] = v, PadT => n.st.pad[1] = v, PadR => n.st.pad[2] = v, PadB => n.st.pad[3] = v,
                GapX => n.st.gap[0] = v, GapY => n.st.gap[1] = v, Width => n.st.w = PLen::px(v), Height => n.st.h = PLen::px(v), _ => n.st.grow = v,
            }),
            Size | Weight | Line | Tracking => ui(|u| {
                if let Some(t) = u.nodes.text_mut(id) {
                    match self { Size => t.1.size = v, Weight => t.1.weight = v, Line => t.1.line_height = v, _ => t.1.tracking = v }
                    u.mark_layout(id);
                }
            }),
            Radius | Smooth | Border | ShadowY | ShadowBlur => {
                el.paint(|n| match self {
                    Radius => _ = n.set_radii([v; 4]),
                    Smooth => n.smoothing = v,
                    Border => if let Some(b) = n.extra.as_mut().and_then(|e| e.border.as_mut()) { b.0 = v },
                    ShadowY => if let Some(s) = n.extra.as_mut().and_then(|e| e.shadow.as_mut()) { s.y = v },
                    _ => if let Some(s) = n.extra.as_mut().and_then(|e| e.shadow.as_mut()) { s.blur = v },
                });
                if has_layer {
                    el.props(|_| ());
                }
            }
            Opacity | Scale | Rotate | GlassBlur | Refraction => _ = el.props(|p| match self {
                Opacity => p.opacity = v, Scale => p.scale = v, Rotate => p.rotate = v.to_radians(),
                GlassBlur => if let Some(m) = &mut p.material { m.blur = v },
                _ => if let Some(m) = &mut p.material { m.refraction = v },
            }),
        }
    }
}

impl Hue {
    pub fn about(self) -> &'static str {
        match self {
            Hue::Fill(0) => "fill", Hue::Fill(_) => "", Hue::Text => "colour", Hue::BorderTop => "border", Hue::BorderBottom => "border end",
            Hue::Shadow => "shadow", Hue::Tint => "glass tint",
        }
    }
    pub fn get(self, u: &crate::ui::Ui, id: NodeId) -> Option<Color> {
        let n = u.n(id);
        match self {
            Hue::Fill(i) => {
                let f = n.fill();
                Some(Color(f.colors[i as usize])).filter(|_| !f.invisible() && (i as usize) < stops(&f))
            }
            Hue::Text => Some(u.nodes.text_of(n.text)?.1.color),
            Hue::BorderTop => Some(n.border()?.1),
            Hue::BorderBottom => Some(n.border()?).filter(|b| b.1 != b.2).map(|b| b.2),
            Hue::Shadow => Some(n.shadow()?.color),
            Hue::Tint => Some(n.layer.as_ref()?.1.material?.tint),
        }
    }
    fn put(self, id: NodeId, c: Color) {
        let has_layer = ui(|u| u.n(id).layer.is_some());
        if self == Hue::Tint {
            El(id).props(|p| if let Some(m) = &mut p.material { m.tint = c });
            return;
        }
        if self == Hue::Text {
            ui(|u| {
                if let Some(t) = u.nodes.text_mut(id) {
                    t.1.color = c;
                    u.mark_paint(id);
                }
            });
        } else {
            El(id).paint(|n| match self {
                Hue::Fill(i) => {
                    let mut f = n.fill();
                    let count = stops(&f);
                    for k in (0..4).filter(|k| *k == i as usize || i as usize + 1 == count && *k > i as usize) {
                        f.colors[k] = c.0;
                    }
                    n.set_fill(f);
                }
                Hue::BorderTop => if let Some(b) = n.extra.as_mut().and_then(|e| e.border.as_mut()) { if b.1 == b.2 { b.2 = c } b.1 = c },
                Hue::BorderBottom => if let Some(b) = n.extra.as_mut().and_then(|e| e.border.as_mut()) { b.2 = c },
                _ => if let Some(s) = n.extra.as_mut().and_then(|e| e.shadow.as_mut()) { s.color = c },
            });
        }
        if has_layer {
            El(id).props(|_| ());
        }
    }
}

fn stops(f: &Fill) -> usize {
    if f.kind == 0 {
        return 1;
    }
    let at = |i: usize| (f.stops >> (i * 8)) & 0xFF;
    (2..4).find(|i| at(*i) == 255 && at(*i - 1) == 255).unwrap_or(4)
}

// ---- Changing ----

fn remember(id: NodeId, w: What) {
    let now = ui(|u| match w {
        What::Num(p) => p.get(u, id).map(|v| (w, v, Color::CLEAR)),
        What::Hue(p) => p.get(u, id).map(|c| (w, 0.0, c)),
    });
    BEFORE.with(|b| {
        let mut b = b.borrow_mut();
        let list = &mut b.entry(id).or_insert_with(|| (ui(|u| u.n(id).site), vec![])).1;
        if !list.iter().any(|e| e.0 == w) {
            list.extend(now);
        }
    });
}
pub fn set_num(id: NodeId, p: Num, v: f32) {
    remember(id, What::Num(p));
    let (lo, hi) = p.limits();
    p.put(id, (v * 1000.0).round().clamp(lo * 1000.0, hi * 1000.0) / 1000.0);
}
pub fn set_hue(id: NodeId, p: Hue, c: Color) {
    remember(id, What::Hue(p));
    p.put(id, c);
}
pub fn reset(id: NodeId) {
    for (w, v, c) in BEFORE.with(|b| b.borrow_mut().remove(&id)).unwrap_or_default().1 {
        match w {
            What::Num(p) => p.put(id, v),
            What::Hue(p) => p.put(id, c),
        }
    }
}
pub fn forget_all() {
    BEFORE.with(|b| b.borrow_mut().clear());
}
/// Numbers of elements are used again: what was changed must not count for the next one.
pub fn forget_gone() {
    BEFORE.with(|b| b.borrow_mut().retain(|id, (site, _)| ui(|u| u.n(*id).live && u.n(*id).site.at == site.at)));
}

fn num(v: f32) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0');
    if s.ends_with('.') { format!("{s}0") } else { s.into() }
}
fn color(c: Color) -> String {
    let [r, g, b, a] = c.0.to_le_bytes();
    let hex = format!("rgb(0x{r:02X}{g:02X}{b:02X})");
    if a == 255 { hex } else { format!("{hex}.a({})", num((a as f32 / 255.0 * 100.0).round() / 100.0)) }
}

/// The changed values of an element, as the calls that would make them.
pub fn code(id: NodeId) -> String {
    use Num::*;
    let changed: Vec<What> = BEFORE.with(|b| b.borrow().get(&id).map(|l| l.1.iter().map(|e| e.0).collect()).unwrap_or_default());
    let has = |l: &[Num]| changed.iter().any(|w| matches!(w, What::Num(n) if l.contains(n)));
    let hue = |l: &[Hue]| changed.iter().any(|w| matches!(w, What::Hue(h) if l.contains(h)));
    ui(|u| {
        let n = u.n(id);
        let mut out: Vec<String> = vec![];
        let v = |p: Num| num(p.get(u, id).unwrap_or(0.0));
        let mut simple = |p: Num, name: &str| if has(&[p]) { out.push(format!(".{name}({})", v(p))) };
        simple(Width, "w");
        simple(Height, "h");
        simple(Grow, "grow_by");
        if has(&[PadL, PadT, PadR, PadB]) {
            let [l, t, r, b] = n.st.pad;
            out.push(if (l, t) == (r, b) { format!(".pad({}, {})", num(l), num(t)) } else { format!(".pad_each({}, {}, {}, {})", num(l), num(t), num(r), num(b)) });
        }
        if has(&[GapX, GapY]) {
            let [x, y] = n.st.gap;
            out.push(if x == y { format!(".gap({})", num(x)) } else { format!(".gap_xy({}, {})", num(x), num(y)) });
        }
        let mut simple = |p: Num, name: &str| if has(&[p]) { out.push(format!(".{name}({})", v(p))) };
        simple(Radius, "radius");
        simple(Smooth, "smooth");
        if hue(&[Hue::Fill(0), Hue::Fill(1), Hue::Fill(2), Hue::Fill(3)]) {
            let f = n.fill();
            let f = &f;
            let c = |i: usize| color(Color(f.colors[i]));
            let list: Vec<String> = (0..stops(f)).map(|i| format!("({}, {})", num((((f.stops >> (i * 8)) & 0xFF) as f32 / 255.0 * 100.0).round() / 100.0), c(i))).collect();
            let [a, b, x, y] = f.geo.map(num);
            out.push(match f.kind {
                0 => format!(".bg({})", c(0)),
                1 if f.geo == [0.0, 0.0, 0.0, 1.0] && stops(f) == 2 => format!(".bg(Fill::vertical({}, {}))", c(0), c(1)),
                1 => format!(".bg(Fill::linear(({a}, {b}), ({x}, {y}), &[{}]))", list.join(", ")),
                2 => format!(".bg(Fill::radial(({a}, {b}), ({x}, {y}), &[{}]))", list.join(", ")),
                _ => format!(".bg(Fill::conic(({a}, {b}), {x}, &[{}]))", list.join(", ")),
            });
        }
        if let Some((w, a, b)) = n.border().filter(|_| has(&[Border]) || hue(&[Hue::BorderTop, Hue::BorderBottom])) {
            out.push(if a == b { format!(".border({}, {})", num(w), color(a)) } else { format!(".border_gradient({}, {}, {})", num(w), color(a), color(b)) });
        }
        if let Some(s) = n.shadow().filter(|_| has(&[ShadowY, ShadowBlur]) || hue(&[Hue::Shadow])) {
            out.push(format!(".shadow({}, {}, {})", color(s.color), num(s.y), num(s.blur)));
        }
        if let Some(t) = u.nodes.text_of(n.text) {
            if has(&[Size, Weight]) {
                out.push(format!(".font({}, {})", num(t.1.size), num(t.1.weight)));
            }
            if has(&[Line]) {
                out.push(format!(".line_height({})", num(t.1.line_height)));
            }
            if has(&[Tracking]) {
                out.push(format!(".tracking({})", num(t.1.tracking)));
            }
            if hue(&[Hue::Text]) {
                out.push(format!(".color({})", color(t.1.color)));
            }
        }
        for (p, name) in [(Opacity, "opacity"), (Scale, "scale"), (Rotate, "rotate")] {
            if has(&[p]) {
                out.push(format!(".{name}({})", v(p)));
            }
        }
        if let Some(m) = n.layer.as_ref().and_then(|l| l.1.material).filter(|_| has(&[GlassBlur, Refraction]) || hue(&[Hue::Tint])) {
            out.push(format!(
                ".material(Material {{ blur: {}, tint: {}, saturation: {}, refraction: {}, rim: {} }})",
                num(m.blur), color(m.tint), num(m.saturation), num(m.refraction), num(m.rim)
            ));
        }
        out.join("\n")
    })
}

// ---- The panel's fields ----

/// Starts a new set of fields.
pub fn begin() {
    SHOWN.with(|s| *s.borrow_mut() = Default::default());
}
/// Shows what the values are now, whoever changed them.
pub fn follow(id: NodeId) {
    let (nums, hues) = SHOWN.with(|s| s.borrow().clone());
    for (p, s) in nums.into_iter().filter(|s| s.1.alive()) {
        if let Some(v) = ui(|u| p.get(u, id)) {
            s.set(v);
        }
    }
    for (p, s) in hues.into_iter().filter(|s| s.1.alive()) {
        if let Some(v) = ui(|u| p.get(u, id)) {
            s.set(v);
        }
    }
}

/// A number to drag sideways. None if the element does not have it.
pub fn scrub(id: NodeId, p: Num, plain: bool, changed: Signal<u32>) -> Option<El> {
    let v = signal(ui(|u| p.get(u, id))?);
    SHOWN.with(|s| s.borrow_mut().0.push((p, v)));
    let start = signal((0.0f32, 0.0f32));
    let el = row().h(24.0).min_w(if plain { 34.0 } else { 58.0 }).center().pad(7.0, 0.0).radius(7.0).smooth(0.6).cursor(Cursor::ResizeH).keep_focus()
        .hover_bg(rgb(0xFFFFFF).a(0.12)).child(
            text(move || { let s = num(v.get()); s.strip_suffix(".0").unwrap_or(&s).to_string() }).font(12.0, 540.0).color(INK).tabular().one_line(),
        );
    if !plain {
        el.bg(rgb(0xFFFFFF).a(0.06));
    }
    Some(el.on_event(move |e| match e {
        Event::Down(d) => {
            start.set((d.wx, v.peek()));
            true
        }
        Event::Move(m) if el.held() => {
            let (x, from) = start.peek();
            let steps = ((m.wx - x) / 3.0).round() * if m.mods.shift { 10.0 } else { 1.0 };
            set_num(id, p, from + steps * p.about().1);
            v.set(ui(|u| p.get(u, id)).unwrap_or(from));
            changed.update(|c| *c += 1);
            true
        }
        Event::Up(_) => true,
        _ => false,
    }))
}

/// A number with its name in front.
pub fn scrub_field(id: NodeId, p: Num, changed: Signal<u32>) -> Option<El> {
    let f = scrub(id, p, false, changed)?;
    Some(row().align(Align::Center).gap(6.0).children([label(p.about().0, 12.0, 440.0, DIM).grow(), f]))
}

/// A colour: swatch and code, with sliders underneath once it is pressed.
pub fn swatch(id: NodeId, p: Hue, changed: Signal<u32>) -> Option<El> {
    let c = signal(ui(|u| p.get(u, id))?);
    SHOWN.with(|s| s.borrow_mut().1.push((p, c)));
    let open = signal(false);
    let head = row().h(26.0).align(Align::Center).gap(8.0).radius(7.0).hover_bg(HOVER).keep_focus().on_click(move || open.update(|o| *o = !*o)).children([
        label(p.about(), 12.0, 440.0, DIM).grow(),
        text(move || color(c.get()).replace("rgb(0x", "#").replacen(')', "", 1)).font(12.0, 480.0).color(INK).tabular().one_line(),
        col().size(18.0, 18.0).radius(6.0).bg(move || c.get()).border(1.0, rgb(0xFFFFFF).a(0.22)),
    ]);
    let sliders = col().gap(8.0).dynamic(move || {
        if !open.get() {
            return vec![];
        }
        let hsva = signal(to_hsva(c.peek()));
        // Changed from outside: follow, but keep the hue of greys, which have none of their own.
        effect(move || {
            let now = c.get();
            if from_hsva(hsva.peek()) != now {
                hsva.set(to_hsva(now));
            }
        });
        let part = move |i: usize, bar: Vec<El>| {
            slider(bar, move || hsva.get()[i], move |v| {
                hsva.update(|h| h[i] = v);
                set_hue(id, p, from_hsva(hsva.peek()));
                c.set(from_hsva(hsva.peek()));
                changed.update(|c| *c += 1);
            })
        };
        let full = |h: f32| from_hsva([h, 1.0, 1.0, 1.0]);
        let across = |s: &[(f32, Color)]| Fill::linear((0.0, 0.0), (1.0, 0.0), s);
        let half = |from: f32| across(&[0.0f32, 1.0, 2.0, 3.0].map(|k| (k / 3.0, full(from + k / 6.0))));
        let with = move |f: fn([f32; 4]) -> [[f32; 4]; 2]| move || {
            let [a, b] = f(hsva.get()).map(from_hsva);
            Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, a), (1.0, b)])
        };
        vec![
            part(0, vec![col().grow().radius_each(6.0, 0.0, 0.0, 6.0).bg(half(0.0)), col().grow().radius_each(0.0, 6.0, 6.0, 0.0).bg(half(0.5))]),
            part(1, vec![col().grow().radius(6.0).bg(with(|[h, _, v, _]| [[h, 0.0, v, 1.0], [h, 1.0, v, 1.0]]))]),
            part(2, vec![col().grow().radius(6.0).bg(with(|[h, s, _, _]| [[h, s, 0.0, 1.0], [h, s, 1.0, 1.0]]))]),
            part(3, vec![col().grow().radius(6.0).bg(with(|[h, s, v, _]| [[h, s, v, 0.0], [h, s, v, 1.0]]))]),
        ]
    });
    let gap = move || if open.get() { 8.0f32 } else { 0.0 };
    Some(col().children([head, col().h(gap), sliders, col().h(gap)]))
}

/// `value` from 0 to 1 on a bar.
fn slider(bar: Vec<El>, value: impl Fn() -> f32 + 'static, set: impl Fn(f32) + 'static) -> El {
    let el = row().h(18.0).pad(0.0, 3.0).cursor(Cursor::Hand).keep_focus();
    let size = el.measured();
    let thumb = col().pin(Some(0.0), Some(1.0), None, None).size(16.0, 16.0).radius(8.0).bg(rgb(0xFFFFFF)).border(1.0, rgb(0x000000).a(0.25))
        .shadow(rgb(0x000000).a(0.4), 1.0, 4.0).offset(move || (value() * (size.get().0 - 16.0).max(0.0), 0.0));
    el.children([row().grow().children(bar), thumb]).on_event(move |e| match e {
        Event::Down(p) => {
            set(((p.x - 8.0) / (size.peek().0 - 16.0).max(1.0)).clamp(0.0, 1.0));
            true
        }
        Event::Move(p) if el.held() => {
            set(((p.x - 8.0) / (size.peek().0 - 16.0).max(1.0)).clamp(0.0, 1.0));
            true
        }
        Event::Up(_) => true,
        _ => false,
    })
}

fn to_hsva(c: Color) -> [f32; 4] {
    let [r, g, b, a] = c.f();
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 { 0.0 } else if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    [h / 6.0, if max > 0.0 { d / max } else { 0.0 }, max, a]
}
fn from_hsva([h, s, v, a]: [f32; 4]) -> Color {
    let part = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0 + 0.5) as u32
    };
    rgb(part(5.0) << 16 | part(3.0) << 8 | part(1.0)).a(a)
}

pub fn copy(s: String) {
    crate::app::request(Request::CopyText(s));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_sliders() {
        for c in [0xFF8F6E, 0x000000, 0xFFFFFF, 0x3355EE, 0x808080, 0x12FE07] {
            assert_eq!(from_hsva(to_hsva(rgb(c).a(0.5))), rgb(c).a(0.5));
        }
    }

    #[test]
    fn changes_become_code_and_can_be_taken_back() {
        let el = row().pad(4.0, 6.0).bg(Fill::vertical(rgb(0x111111), rgb(0x222222)));
        set_num(el.0, Num::PadL, 10.0);
        set_num(el.0, Num::PadR, 10.0);
        set_num(el.0, Num::GapX, 8.0);
        set_num(el.0, Num::GapY, 8.0);
        set_hue(el.0, Hue::Fill(1), rgb(0xFF0000).a(0.5));
        assert_eq!(code(el.0), ".pad(10.0, 6.0)\n.gap(8.0)\n.bg(Fill::vertical(rgb(0x111111), rgb(0xFF0000).a(0.5)))");
        reset(el.0);
        assert_eq!((code(el.0).as_str(), ui(|u| u.n(el.0).st.pad)), ("", [4.0, 6.0, 4.0, 6.0]));
    }
}
