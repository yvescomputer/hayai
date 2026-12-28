//! `icon()`: small drawings in one colour, from SVG path data or a whole svg. Read by a small parser that
//! knows what icon sets use: shapes, groups, transforms and line styles. Colours are ignored, only whether
//! something is filled or drawn as a line counts. For real SVG pictures there is `image()`.

use super::{
    path::{Cap, Join, Mask, Path, Stroke, mask},
    res::TextureRef,
    *,
};
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::Hasher;

struct Part {
    path: Path,
    stroke: Option<Stroke>,
    strength: f32,
}

struct Icon {
    /// x, y, width, height of the drawing.
    view: [f32; 4],
    parts: Vec<Part>,
    number: u64,
}

pub(super) struct IconWidget {
    icon: Rc<Icon>,
    /// Its own texture and where that goes, if it is too large for the atlas: for this size.
    large: Option<(f32, f32, [f32; 4], TextureRef)>,
}

impl IconWidget {
    /// Everything in one mask, `w` by `h` pixels.
    fn mask(&self, w: f32, h: f32) -> Option<Mask> {
        let [vx, vy, vw, vh] = self.icon.view;
        let k = (w / vw).min(h / vh);
        let at = ((w - vw * k) / 2.0 - vx * k, (h - vh * k) / 2.0 - vy * k);
        let limit = [0, 0, w as i32, h as i32];
        let parts: Vec<_> = self.icon.parts.iter().filter_map(|p| Some((mask(&p.path, p.stroke.as_ref(), k, at, limit)?, p.strength))).collect();
        if let [(_, 1.0)] = parts[..] {
            return parts.into_iter().next().map(|p| p.0);
        }
        let (x, y) = (parts.iter().map(|p| p.0.x).min()?, parts.iter().map(|p| p.0.y).min()?);
        let (r, b) = (parts.iter().map(|p| p.0.x + p.0.w as i32).max()?, parts.iter().map(|p| p.0.y + p.0.h as i32).max()?);
        let w = (r - x) as usize;
        let mut all = Mask { x, y, w: w as u32, h: (b - y) as u32, data: vec![0; w * (b - y) as usize] };
        for (m, strength) in &parts {
            for (row, line) in m.data.chunks_exact(m.w as usize).enumerate() {
                let to = &mut all.data[((m.y - y) as usize + row) * w + (m.x - x) as usize..][..line.len()];
                for (o, v) in to.iter_mut().zip(line) {
                    let v = *v as f32 * strength;
                    *o = (v + *o as f32 * (1.0 - v / 255.0) + 0.5) as u8;
                }
            }
        }
        Some(all)
    }
}

impl Widget for IconWidget {
    fn scales(&self) -> bool {
        true
    }
    fn semantics(&mut self, s: &mut Semantics) {
        // Without a name it is decoration.
        if s.role == Role::None && s.label.is_some() {
            s.role = Role::Image;
        }
    }
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (self.icon.view[2], self.icon.view[3])
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        self.draw(cx, cx.rect, cx.color);
    }
}
impl IconWidget {
    pub(super) fn new(source: &str) -> IconWidget {
        IconWidget { icon: read(source), large: None }
    }
    pub(super) fn draw(&mut self, cx: &mut PaintCx, r: Rect, color: Color) {
        if r.w < 1.0 || r.h < 1.0 || color.0 >> 24 == 0 {
            return;
        }
        let mut h = FxHasher::default();
        h.write_u64(self.icon.number);
        h.write_u32(r.w.to_bits());
        h.write_u32(r.h.to_bits());
        let small = r.w.min(r.h) < 1000.0 && r.w.max(r.h) < 10_000.0;
        if let Some((x, y, atlas)) = small.then(|| cx.text.mask(h.finish(), 254, || self.mask(r.w, r.h))).flatten() {
            cx.out.glyph(Glyph { pos: [r.x + x as f32, r.y + y as f32], atlas, color: color.0, flags: 2 });
            return;
        }
        if self.large.as_ref().is_none_or(|l| (l.0, l.1) != (r.w, r.h) || l.3.lost()) {
            // Larger than a screen it is drawn smaller and stretched.
            let k = (4096.0 / r.w.max(r.h)).min(1.0);
            let Some(m) = self.mask(r.w * k, r.h * k) else { return };
            let t = Texture { w: m.w, h: m.h, format: PixelFormat::A8, pixels: m.data.into(), mips: false };
            self.large = Some((r.w, r.h, [m.x, m.y, m.w as i32, m.h as i32].map(|v| v as f32 / k), TextureRef::new(t)));
        }
        let (_, _, [x, y, w, h], t) = self.large.as_ref().unwrap();
        cx.out.sprite(t.id(), Sprite { rect: [r.x + x, r.y + y, *w, *h], uv: [0.0, 0.0, 1.0, 1.0], tint: color.0, flags: 1, ..Default::default() });
    }
}

thread_local!(static ICONS: RefCell<FxHashMap<u64, Rc<Icon>>> = RefCell::default());

/// A drawing in one colour, which `.color()` sets like that of text. `source` is a whole svg, or only path data
/// (`"M4 12h16"`), which is taken to be drawn in a 24 by 24 box. `.size()` scales it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn icon(source: &str) -> El {
    widget(IconWidget::new(source))
}
fn read(source: &str) -> Rc<Icon> {
    let number = {
        let mut h = FxHasher::default();
        h.write(source.as_bytes());
        h.write_usize(source.len());
        h.finish()
    };
    ICONS.with(|i| {
        let mut i = i.borrow_mut();
        // For programs that make up their drawings as they go.
        if i.len() > 4000 {
            i.retain(|_, i| Rc::strong_count(i) > 1);
        }
        i.entry(number).or_insert_with(|| {
            let r = if source.trim_start().starts_with('<') { parse(source) } else { Path::svg(source).map(|path| ([0.0, 0.0, 24.0, 24.0], vec![Part { path, stroke: None, strength: 1.0 }])) };
            let (view, parts) = r.unwrap_or_else(|e| {
                eprintln!("hayai: an icon cannot be read: {e}");
                ([0.0, 0.0, 24.0, 24.0], vec![])
            });
            Rc::new(Icon { view, parts, number })
        }).clone()
    })
}

// ---- Reading svg ----

/// What elements hand down to those inside them.
#[derive(Clone)]
struct Style<'a> {
    fill: bool,
    line: bool,
    even_odd: bool,
    stroke: Stroke,
    strength: f32,
    fill_strength: f32,
    line_strength: f32,
    transform: [f32; 6],
    hidden: bool,
    tag: &'a str,
}

/// The attributes of a tag, with those in `style="..."` after them, so they win.
fn attributes(mut s: &str) -> Vec<(&str, &str)> {
    let mut all = vec![];
    while let Some(eq) = s.find('=') {
        let name = s[..eq].trim().rsplit(|c: char| c.is_whitespace()).next().unwrap_or("");
        let rest = s[eq + 1..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else { break };
        let Some(end) = rest[1..].find(quote) else { break };
        all.push((name, &rest[1..1 + end]));
        s = &rest[end + 2..];
    }
    let style = all.iter().find(|a| a.0 == "style").map_or("", |a| a.1);
    all.extend(style.split(';').filter_map(|p| p.split_once(':')).map(|(k, v)| (k.trim(), v.trim())));
    all
}

fn numbers(s: &str) -> Vec<f32> {
    s.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|v| v.trim().trim_end_matches("px").parse().ok()).filter(|v: &f32| v.is_finite()).collect()
}

fn first_number(s: &str) -> Option<f32> {
    s.split(|c: char| c == ',' || c.is_whitespace()).find_map(|v| v.trim().trim_end_matches("px").parse::<f32>().ok().filter(|v| v.is_finite()))
}

fn transform(s: &str) -> [f32; 6] {
    let mut all = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for part in s.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let v = numbers(args);
        let at = |i: usize, or: f32| v.get(i).copied().unwrap_or(or);
        let one = match name.trim().trim_start_matches(',').trim() {
            "translate" => [1.0, 0.0, 0.0, 1.0, at(0, 0.0), at(1, 0.0)],
            "scale" => [at(0, 1.0), 0.0, 0.0, at(1, at(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let ((s, c), x, y) = (at(0, 0.0).to_radians().sin_cos(), at(1, 0.0), at(2, 0.0));
                [c, s, -s, c, x - c * x + s * y, y - s * x - c * y]
            }
            "matrix" if v.len() == 6 => [v[0], v[1], v[2], v[3], v[4], v[5]],
            _ => continue,
        };
        all = times(all, one);
    }
    all
}

/// First `b`, then `a`.
fn times(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// The tags of an svg: name, attributes, and whether it opens and closes something.
fn tags(s: &str) -> impl Iterator<Item = (&str, &str, bool, bool)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        loop {
            rest = &rest[rest.find('<')?..];
            if let Some(r) = rest.strip_prefix("<!--") {
                rest = &r[r.find("-->")? + 3..];
                continue;
            }
            // `>` may stand inside of quotes.
            let mut quote = None;
            let end = rest.char_indices().find(|(_, c)| {
                match quote {
                    Some(q) if q == *c => quote = None,
                    None if matches!(c, '"' | '\'') => quote = Some(*c),
                    _ => {}
                }
                *c == '>' && quote.is_none()
            })?.0;
            let t = &rest[1..end];
            rest = &rest[end + 1..];
            if t.starts_with(['?', '!']) {
                continue;
            }
            let (closing, t) = t.strip_prefix('/').map_or((false, t), |t| (true, t));
            let (empty, t) = t.strip_suffix('/').map_or((false, t), |t| (true, t));
            let (name, attrs) = t.split_once(|c: char| c.is_whitespace()).unwrap_or((t, ""));
            return Some((name, attrs, !closing, closing || empty));
        }
    })
}

fn view(attrs: &[(&str, &str)]) -> Option<[f32; 4]> {
    let get = |n: &str| attrs.iter().find(|a| a.0 == n).map(|a| a.1);
    let v = get("viewBox").map(numbers).filter(|v| v.len() == 4);
    let v = v.or_else(|| Some(vec![0.0, 0.0, first_number(get("width")?)?, first_number(get("height")?)?]))?;
    (v[2] > 0.0 && v[3] > 0.0).then(|| [v[0], v[1], v[2], v[3]])
}

/// The size an svg says it has.
#[cfg(any(feature = "images", test))]
pub(crate) fn svg_size(s: &str) -> Option<(u32, u32)> {
    let (_, a, ..) = tags(s).find(|t| t.0 == "svg")?;
    let a = attributes(a);
    let own = |n: &str| a.iter().find(|a| a.0 == n).filter(|a| !a.1.ends_with(|c: char| c == '%' || c == 'm' || c == 't')).and_then(|a| first_number(a.1));
    let v = view(&a)?;
    let (w, h) = match (own("width"), own("height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * v[3] / v[2]),
        (None, Some(h)) => (h * v[2] / v[3], h),
        _ => (v[2], v[3]),
    };
    (w >= 0.5 && h >= 0.5).then(|| (w.round() as u32, h.round() as u32))
}

fn parse(s: &str) -> Result<([f32; 4], Vec<Part>), String> {
    let base = Style {
        fill: true, line: false, even_odd: false, stroke: Stroke { join: Join::Miter, cap: Cap::Butt, ..Stroke::new(1.0) }, strength: 1.0,
        fill_strength: 1.0, line_strength: 1.0, transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], hidden: false, tag: "",
    };
    let (mut open, mut size, mut parts) = (vec![base], None, vec![]);
    for (name, attrs, opens, closes) in tags(s) {
        if !opens {
            if open.len() > 1 && open.last().unwrap().tag == name {
                open.pop();
            }
            continue;
        }
        let a = attributes(attrs);
        let mut st = open.last().unwrap().clone();
        st.tag = name;
        if name == "svg" && size.is_none() {
            size = view(&a);
        }
        for &(k, v) in &a {
            match k {
                "fill" => st.fill = v != "none" && v != "transparent",
                "stroke" => st.line = v != "none" && v != "transparent",
                "fill-rule" => st.even_odd = v == "evenodd",
                "stroke-width" => st.stroke.width = first_number(v).unwrap_or(1.0),
                "stroke-miterlimit" => st.stroke.miter_limit = first_number(v).unwrap_or(4.0),
                "stroke-dasharray" => st.stroke.dash = numbers(v),
                "stroke-linecap" => st.stroke.cap = match v { "round" => Cap::Round, "square" => Cap::Square, _ => Cap::Butt },
                "stroke-linejoin" => st.stroke.join = match v { "round" => Join::Round, "bevel" => Join::Bevel, _ => Join::Miter },
                "opacity" => st.strength *= first_number(v).unwrap_or(1.0),
                "fill-opacity" => st.fill_strength = first_number(v).unwrap_or(1.0),
                "stroke-opacity" => st.line_strength = first_number(v).unwrap_or(1.0),
                "transform" => st.transform = times(st.transform, transform(v)),
                "display" if v == "none" => st.hidden = true,
                _ => {}
            }
        }
        st.hidden |= matches!(name, "defs" | "clipPath" | "mask" | "symbol" | "pattern" | "title" | "style" | "metadata");
        let get = |n: &str| a.iter().find(|a| a.0 == n).map(|a| a.1);
        let num = |n: &str| get(n).and_then(first_number).unwrap_or(0.0);
        let points = |close: bool| {
            let v = numbers(get("points").unwrap_or(""));
            let p = Path::lines(&v.chunks_exact(2).map(|p| (p[0], p[1])).collect::<Vec<_>>());
            if close { p.close() } else { p }
        };
        let path = match name {
            "path" => Some(Path::svg(get("d").unwrap_or(""))?),
            "circle" => Some(Path::new().circle(num("cx"), num("cy"), num("r"))),
            "ellipse" => {
                let (rx, ry) = (num("rx"), num("ry"));
                Some(Path::new().circle(0.0, 0.0, 1.0).transformed([rx, 0.0, 0.0, ry, num("cx"), num("cy")]))
            }
            "rect" => {
                let (w, h) = (num("width"), num("height"));
                Some(Path::new().round_rect(num("x"), num("y"), w, h, num("rx").max(num("ry"))))
            }
            "line" => Some(Path::new().move_to(num("x1"), num("y1")).line_to(num("x2"), num("y2"))),
            "polyline" => Some(points(false)),
            "polygon" => Some(points(true)),
            _ => None,
        };
        if let Some(p) = path.filter(|p| !st.hidden && !p.cmds.is_empty()) {
            let mut p = p.transformed(st.transform);
            p.even_odd = st.even_odd;
            let t = st.transform;
            let k = (t[0] * t[3] - t[1] * t[2]).abs().sqrt();
            if st.fill && name != "line" {
                parts.push(Part { path: p.clone(), stroke: None, strength: (st.strength * st.fill_strength).clamp(0.0, 1.0) });
            }
            if st.line && st.stroke.width > 0.0 {
                let mut s = st.stroke.clone();
                s.width *= k;
                s.dash.iter_mut().for_each(|d| *d *= k);
                parts.push(Part { path: p, stroke: Some(s), strength: (st.strength * st.line_strength).clamp(0.0, 1.0) });
            }
        }
        if !closes {
            open.push(st);
        }
    }
    Ok((size.ok_or("it is not an svg with a size")?, parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_icon_sets_use() {
        let s = r#"<?xml version="1.0"?><!-- a > b --><svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
            <defs><path d="M0 0h9"/></defs><g transform="translate(2 3) scale(2)" style="stroke-width: 1px"><circle cx="1" cy="1" r="1"/></g>
            <path d="M5 12h14" /><rect x='1' y='1' width='4' height='4' fill="currentColor" stroke="none" opacity=".5"/></svg>"#;
        let (view, parts) = parse(s).unwrap();
        assert_eq!((view, parts.len(), svg_size(s)), ([0.0, 0.0, 24.0, 24.0], 3, Some((48, 48))));
        let b = parts[0].path.bounds();
        assert!((b.x - 2.0).abs() < 0.01 && (b.w - 4.0).abs() < 0.01, "{b:?}");
        assert_eq!(parts[0].stroke.as_ref().unwrap().width, 2.0);
        assert_eq!(parts[1].stroke.as_ref().unwrap().cap, Cap::Round);
        assert!(parts[2].stroke.is_none() && parts[2].strength == 0.5);
    }

    #[test]
    fn broken_svg_does_not_panic() {
        for s in ["<", "<svg", "<svg>", "<svg viewBox='0 0 a b'>", "<svg viewBox=\"0 0 24 24\"><path d=\"M\"/></svg>", "</g></svg>", "<svg a='", "<svg viewBox='0 0 9 9'><circle/><polygon points='1'/></svg>"] {
            _ = parse(s);
            _ = svg_size(s);
        }
    }
}
