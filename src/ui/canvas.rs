//! `canvas()`: free drawing with boxes, lines, paths, text and pictures, for charts and everything else
//! no element exists for.

use super::{
    path::{Path, Stroke},
    res::{Pen, Sheet},
    *,
};

/// Records what to draw. All lengths are logical pixels from the top left of the canvas.
pub struct Painter {
    w: f32,
    h: f32,
    at: (f32, f32),
    cmds: Vec<Cmd>,
}

/// How a box looks.
#[derive(Clone, Copy, Debug, Default)]
pub struct BoxLook {
    /// Inside.
    pub fill: Fill,
    /// Rounding at the top left, top right, bottom right and bottom left.
    pub radii: [f32; 4],
    /// How gradually corners begin, 0 to 1. See `El::smooth`.
    pub smooth: f32,
    /// Width and colour of a line inside the edge.
    pub border: Option<(f32, Color)>,
    /// Below it.
    pub shadow: Option<Shadow>,
}

pub(crate) enum Cmd {
    /// The flag puts its edges on whole pixels.
    Box(Rect, BoxLook, bool),
    Path(Path, Option<Stroke>, Fill),
    Text(f32, f32, (f32, f32), String, TextStyle),
    #[cfg(feature = "images")]
    Picture(Picture, Rect, BoxLook, Fit),
}

impl Painter {
    pub(crate) fn new(w: f32, h: f32) -> Painter {
        Painter { w, h, at: (0.0, 0.0), cmds: vec![] }
    }
    /// Width of the canvas.
    pub fn w(&self) -> f32 {
        self.w
    }
    /// Height of the canvas.
    pub fn h(&self) -> f32 {
        self.h
    }
    /// Draws with everything moved by `dx`, `dy`.
    pub fn at(&mut self, dx: f32, dy: f32, f: impl FnOnce(&mut Painter)) {
        let old = self.at;
        self.at = (old.0 + dx, old.1 + dy);
        f(self);
        self.at = old;
    }
    /// A box. Its edges land on whole pixels, so they are sharp.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: impl Into<Fill>) {
        self.shape(x, y, w, h, BoxLook { fill: fill.into(), radii: [radius; 4], ..Default::default() });
    }
    /// A box with everything a box can have.
    pub fn shape(&mut self, x: f32, y: f32, w: f32, h: f32, look: BoxLook) {
        self.cmds.push(Cmd::Box(self.r(x, y, w, h), look, true));
    }
    /// A filled circle around a point.
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, fill: impl Into<Fill>) {
        let look = BoxLook { fill: fill.into(), radii: [r; 4], ..Default::default() };
        self.cmds.push(Cmd::Box(self.r(cx - r, cy - r, r * 2.0, r * 2.0), look, false));
    }
    /// The outline of a circle; the line lies inside of `r`.
    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Color) {
        let look = BoxLook { radii: [r; 4], border: Some((width, color)), ..Default::default() };
        self.cmds.push(Cmd::Box(self.r(cx - r, cy - r, r * 2.0, r * 2.0), look, false));
    }
    /// A straight line. Level and upright ones are put on whole pixels.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color) {
        let (x0, y0, x1, y1) = (x0 + self.at.0, y0 + self.at.1, x1 + self.at.0, y1 + self.at.1);
        if x0 == x1 || y0 == y1 {
            let (l, t) = (x0.min(x1), y0.min(y1));
            let r = if x0 == x1 { Rect { x: l - width / 2.0, y: t, w: width, h: (y1 - y0).abs() } } else { Rect { x: l, y: t - width / 2.0, w: (x1 - x0).abs(), h: width } };
            self.cmds.push(Cmd::Box(r, BoxLook { fill: color.into(), ..Default::default() }, true));
            return;
        }
        // Lines of one kind in a row become one path: much cheaper than one each.
        if let Some(Cmd::Path(p, Some(s), f)) = self.cmds.last_mut() {
            if s.width == width && s.cap == path::Cap::Butt && s.dash.is_empty() && *f == color.into() && p.cmds.len() < 4000 {
                *p = std::mem::take(p).move_to(x0, y0).line_to(x1, y1);
                return;
            }
        }
        self.cmds.push(Cmd::Path(Path::new().move_to(x0, y0).line_to(x1, y1), Some(Stroke::new(width).cap(path::Cap::Butt)), color.into()));
    }
    /// The inside of a path. Gradients span the path.
    pub fn fill(&mut self, p: &Path, fill: impl Into<Fill>) {
        let path = if self.at == (0.0, 0.0) { p.clone() } else { p.clone().moved(self.at.0, self.at.1) };
        self.cmds.push(Cmd::Path(path, None, fill.into()));
    }
    /// A line along a path.
    pub fn stroke(&mut self, p: &Path, stroke: impl Into<Stroke>, fill: impl Into<Fill>) {
        let path = if self.at == (0.0, 0.0) { p.clone() } else { p.clone().moved(self.at.0, self.at.1) };
        self.cmds.push(Cmd::Path(path, Some(stroke.into()), fill.into()));
    }
    /// Text at a point. `anchor` says which part of the text is there: (0, 0) its top left, (0.5, 0.5) its middle,
    /// (1, 0.5) the middle of its right side.
    pub fn text(&mut self, x: f32, y: f32, anchor: (f32, f32), text: impl Into<String>, style: TextStyle) {
        self.cmds.push(Cmd::Text(x + self.at.0, y + self.at.1, anchor, text.into(), style));
    }
    /// How much room text takes on one line.
    pub fn text_size(&self, text: &str, style: &TextStyle) -> (f32, f32) {
        ui(|u| {
            let p = u.text.paragraph(text, style, 1.0, f32::INFINITY);
            (p.width, p.height)
        })
    }
    #[cfg(feature = "images")]
    /// A picture from `picture()`, filling the box. Shows up once it is loaded.
    pub fn picture(&mut self, p: &Picture, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.cmds.push(Cmd::Picture(p.clone(), self.r(x, y, w, h), BoxLook { radii: [radius; 4], ..Default::default() }, Fit::Cover));
    }
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x: x + self.at.0, y: y + self.at.1, w, h }
    }
}

/// Recorded drawing and the texture of its larger paths, so painting again without a change costs little.
#[derive(Default)]
pub(crate) struct Drawing {
    pub cmds: Vec<Cmd>,
    /// How often it changed. What keeps changing stays out of the atlas.
    changes: u32,
    made: Option<(Rect, f32, Sheet)>,
}

impl Drawing {
    pub fn set(&mut self, cmds: Vec<Cmd>) {
        self.cmds = cmds;
        self.changes = self.changes.saturating_add(1);
        self.made = None;
    }
    /// Updates a solid-colour path fill in place without dropping its cached mask texture.
    pub fn recolor_path(&mut self, idx: usize, fill: Fill) -> bool {
        if fill.kind != 0 || fill.invisible() {
            return false;
        }
        let Some(Cmd::Path(_, _, f)) = self.cmds.get_mut(idx) else { return false };
        if f.kind != 0 || f.invisible() {
            return false;
        }
        *f = fill;
        if let Some((_, _, sheet)) = &mut self.made {
            sheet.recolor(idx, fill.colors[0]);
        }
        true
    }
    #[cfg_attr(not(feature = "images"), allow(unused_variables))]
    pub fn paint(&mut self, cx: &mut PaintCx, el: El) {
        let (r, s) = (cx.rect, cx.scale);
        let sheet = self.made.take().filter(|m| m.0 == r && m.1 == s && !m.2.lost()).map(|m| m.2).unwrap_or_default();
        // Paths may reach a little beyond the canvas, but not without end.
        let more = 200.0 * s;
        let limit = [(r.x - more) as i32, (r.y - more) as i32, (r.x + r.w + more) as i32, (r.y + r.h + more) as i32];
        let mut pen = Pen { text: cx.text, out: cx.out, sheet, scale: s, limit, settled: self.changes <= 3 };
        for (n, c) in self.cmds.iter().enumerate() {
            match c {
                Cmd::Box(b, look, snap) => {
                    let mut q = [r.x + b.x * s, r.y + b.y * s, r.x + (b.x + b.w) * s, r.y + (b.y + b.h) * s];
                    if *snap {
                        let sharp = q.map(f32::round);
                        // Never rounded away entirely.
                        q = [sharp[0], sharp[1], if b.w > 0.0 { sharp[2].max(sharp[0] + 1.0) } else { sharp[2] }, if b.h > 0.0 { sharp[3].max(sharp[1] + 1.0) } else { sharp[3] }];
                    }
                    if q[2] > q[0] && q[3] > q[1] {
                        pen.out.shape(look.shape([q[0], q[1], q[2] - q[0], q[3] - q[1]], s));
                    }
                }
                Cmd::Path(p, stroke, fill) => pen.path(n, p, stroke.as_ref(), *fill, r.x, r.y),
                Cmd::Text(x, y, anchor, t, st) => {
                    let p = pen.text.paragraph(t, st, s, f32::INFINITY);
                    let (x, y) = (r.x + x * s - p.width * anchor.0, r.y + y * s - p.height * anchor.1);
                    pen.text.paint(&p, st.color, &[], x, y.round(), 0..usize::MAX, pen.out);
                }
                #[cfg(feature = "images")]
                Cmd::Picture(p, b, look, fit) => {
                    let q = [(r.x + b.x * s).round(), (r.y + b.y * s).round(), (r.x + (b.x + b.w) * s).round(), (r.y + (b.y + b.h) * s).round()];
                    p.show(el, [q[0], q[1], q[2] - q[0], q[3] - q[1]], *fit, look.radii.map(|v| v * s), look.smooth, rgb(0xFFFFFF), pen.out);
                }
            }
        }
        self.made = Some((r, s, pen.finish()));
    }
}

impl BoxLook {
    pub(crate) fn shape(&self, rect: [f32; 4], s: f32) -> Shape {
        let max = rect[2].min(rect[3]) / 2.0;
        let (bw, b) = self.border.unwrap_or((0.0, Color::CLEAR));
        let h = self.shadow.unwrap_or(Shadow { color: Color::CLEAR, x: 0.0, y: 0.0, blur: 0.0, spread: 0.0 });
        Shape {
            rect, radii: self.radii.map(|r| (r * s).min(max)), colors: self.fill.colors, stops: self.fill.stops, fill_kind: self.fill.kind, geo: self.fill.geo,
            border: [b.0; 2], border_width: if bw > 0.0 { (bw * s).max(1.0) } else { 0.0 }, smoothing: self.smooth, shadow_color: h.color.0,
            shadow: [h.x * s, h.y * s, h.blur * s, h.spread * s],
        }
    }
}

struct Canvas {
    drawing: Drawing,
    el: El,
}

impl Widget for Canvas {
    fn scales(&self) -> bool {
        true
    }
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        self.drawing.paint(cx, self.el);
    }
}

/// A free drawing area. `draw` runs again when a signal it reads or the size of the canvas changes.
/// It has no size of its own: give it one, or let it grow.
#[cfg_attr(feature = "dev", track_caller)]
pub fn canvas(draw: impl Fn(&mut Painter) + 'static) -> El {
    let el = new_node(|_| ());
    el.ext(|e| e.widget = Some(Rc::new(RefCell::new(Canvas { drawing: Drawing::default(), el }))));
    let size = el.measured();
    effect(move || {
        let (w, h) = size.get();
        let pad = ui(|u| u.n(el.0).st.pad);
        let mut p = Painter::new((w - pad[0] - pad[2]).max(0.0), (h - pad[1] - pad[3]).max(0.0));
        if p.w > 0.0 && p.h > 0.0 {
            draw(&mut p);
        }
        // What was drawn before is dropped out here: it may hold pictures.
        let _old = el.with_widget(|c: &mut Canvas| {
            let old = std::mem::take(&mut c.drawing.cmds);
            c.drawing.set(p.cmds);
            (Redo::Paint, old)
        });
    });
    el
}

// ---- One path as an element ----

struct Line {
    el: El,
    path: Path,
    fill: Option<Fill>,
    stroke: Option<(Stroke, Fill)>,
    drawing: Drawing,
    /// What is used without a fill or stroke.
    color: Color,
}

impl Line {
    fn record(&mut self) {
        let fill = self.fill.or(self.stroke.is_none().then_some(self.color.into()));
        let inside = fill.map(|f| Cmd::Path(self.path.clone(), None, f));
        let line = self.stroke.clone().map(|(s, f)| Cmd::Path(self.path.clone(), Some(s), f));
        self.drawing.set(inside.into_iter().chain(line).collect());
    }
}

impl Widget for Line {
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        let (b, e) = (self.path.bounds(), self.stroke.as_ref().map_or(0.0, |s| s.0.width / 2.0));
        ((b.x + b.w + e).max(0.0), (b.y + b.h + e).max(0.0))
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        if self.fill.is_none() && self.stroke.is_none() && self.color != cx.color {
            self.color = cx.color;
            if !self.drawing.recolor_path(0, cx.color.into()) {
                self.record();
            }
        }
        self.drawing.paint(cx, self.el);
    }
}

/// A path as an element, filled with its `.color()` unless `filled` or `stroked` says otherwise. It is as large as the path reaches from (0, 0).
#[cfg_attr(feature = "dev", track_caller)]
pub fn path<M>(p: impl Prop<Path, M>) -> El {
    let el = new_node(|_| ());
    let l = Line { el, path: Path::new(), fill: None, stroke: None, drawing: Drawing::default(), color: rgb(0xFFFFFF) };
    el.ext(|e| e.widget = Some(Rc::new(RefCell::new(l))));
    p.bind(move |p| line(el, Redo::Layout, |l| l.path = p));
    el
}

fn line(el: El, redo: Redo, f: impl FnOnce(&mut Line)) {
    el.with_widget(|l: &mut Line| {
        f(l);
        l.record();
        (redo, ())
    }).expect("only paths have a fill and a stroke");
}

impl El {
    /// What the inside of a `path()` is filled with.
    pub fn filled<M>(self, f: impl Prop<Fill, M>) -> El {
        f.bind(move |f| {
            self.with_widget(|l: &mut Line| {
                let had_fill = l.fill.is_some() || l.stroke.is_none();
                l.fill = Some(f);
                if !(had_fill && l.drawing.recolor_path(0, f)) {
                    l.record();
                }
                (Redo::Paint, ())
            }).expect("only paths have a fill and a stroke");
        });
        self
    }
    /// Draws a line along a `path()`.
    pub fn stroked<M>(self, s: impl Into<Stroke>, f: impl Prop<Fill, M>) -> El {
        let s = s.into();
        f.bind(move |f| line(self, Redo::Layout, |l| l.stroke = Some((s.clone(), f))));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{commit, show};

    #[test]
    fn recoloring_a_large_path_keeps_its_texture() {
        let c = signal(rgb(0xFF0000));
        let e = path(Path::new().circle(150.0, 150.0, 140.0)).color(move || c.get());
        let first = show(col().child(e), 400.0, 400.0);
        assert_eq!(first.ops.iter().filter(|o| matches!(o, Op::Texture(..))).count(), 1);
        c.set(rgb(0x00FF00));
        crate::reactive::flush();
        let next = commit();
        assert!(!next.ops.iter().any(|o| matches!(o, Op::Texture(..) | Op::DropTexture(..))), "recolor should reuse the texture");
        let tint = next.ops.iter().find_map(|o| match o { Op::Content(_, c) => c.sprites.first().map(|s| s.tint), _ => None });
        assert_eq!(tint, Some(rgb(0x00FF00).0));
    }
}
