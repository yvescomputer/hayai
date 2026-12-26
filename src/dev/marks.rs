//! Coloured boxes over the app: what is selected, where layers are, what was painted again.

use super::kit::*;
use crate::{base::*, scene::Shape, ui::*};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    /// In the window, in logical pixels.
    pub at: Rect,
    pub fill: Color,
    pub line: Color,
    pub radius: f32,
}

/// Draws its boxes and nothing else. The pointer does not notice it.
#[derive(Default)]
pub struct Marks(Vec<Mark>);

impl Widget for Marks {
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        let s = cx.scale;
        for m in &self.0 {
            let (x0, y0) = ((m.at.x * s).round(), (m.at.y * s).round());
            let (x1, y1) = (((m.at.x + m.at.w) * s).round(), ((m.at.y + m.at.h) * s).round());
            cx.out.shape(Shape {
                rect: [x0, y0, x1 - x0, y1 - y0], radii: [m.radius * s; 4], colors: [m.fill.0; 4], border: [m.line.0; 2],
                border_width: if m.line == Color::CLEAR { 0.0 } else { (1.5 * s).round().max(1.0) }, ..Default::default()
            });
        }
    }
}

pub fn marks() -> El {
    fill_window(widget(Marks::default())).layer().click_through()
}
pub fn set(el: El, new: Vec<Mark>) {
    el.with_widget(|m: &mut Marks| {
        let same = m.0 == new;
        m.0 = new;
        (if same { Redo::Nothing } else { Redo::Paint }, ())
    });
}

/// The parts of an element: its padding, the gaps between its children, and what is left.
pub fn parts_of(id: NodeId) -> Vec<Mark> {
    ui(|u| {
        let (r, n) = (u.bounds(id), u.n(id));
        let part = |x: f32, y: f32, w: f32, h: f32, c: Color| Mark { at: Rect { x: r.x + x, y: r.y + y, w, h }, fill: c, line: Color::CLEAR, radius: 0.0 };
        let [l, t, rr, b] = n.st.pad;
        let (iw, ih) = ((r.w - l - rr).max(0.0), (r.h - t - b).max(0.0));
        let green = GREEN.a(0.30);
        let mut v = vec![
            part(l, t, iw, ih, ACCENT.a(0.24)),
            part(0.0, 0.0, r.w, t, green), part(0.0, r.h - b, r.w, b, green), part(0.0, t, l, ih, green), part(r.w - rr, t, rr, ih, green),
        ];
        if !n.children.is_empty() && n.st.gap != [0.0; 2] {
            let flow: Vec<Rect> = n.children.iter().map(|c| u.n(*c)).filter(|c| c.st.abs.is_none() && !c.st.hidden).map(|c| c.rect).collect();
            let at = n.ext.as_ref().map_or([0.0; 2], |e| e.scroll_at);
            for p in flow.windows(2) {
                let (a, b) = (p[0], p[1]);
                let gap = if n.st.row { [a.x + a.w, t, b.x - a.x - a.w, ih] } else { [l, a.y + a.h, iw, b.y - a.y - a.h] };
                if gap[2] > 0.0 && gap[3] > 0.0 {
                    v.push(part(gap[0] - at[0], gap[1] - at[1], gap[2], gap[3], PINK.a(0.35)));
                }
            }
        }
        v.retain(|m| m.at.w > 0.0 && m.at.h > 0.0);
        v.push(Mark { at: r, fill: Color::CLEAR, line: ACCENT, radius: 0.0 });
        v
    })
}

/// One frame around every layer in sight.
pub fn layers_of(root: NodeId, size: (f32, f32)) -> Vec<Mark> {
    ui(|u| {
        let (mut out, mut todo) = (vec![], vec![root]);
        while let Some(i) = todo.pop() {
            let n = u.n(i);
            if n.st.hidden {
                continue;
            }
            todo.extend(&n.children);
            let Some((_, p)) = &n.layer else { continue };
            let r = u.bounds(i);
            if r.x < size.0 && r.y < size.1 && r.x + r.w > 0.0 && r.y + r.h > 0.0 {
                let c = if p.material.is_some() { PINK } else if n.ext.as_ref().is_some_and(|e| e.scrolls != [false; 2]) { AMBER } else { GREEN };
                out.push(Mark { at: r, fill: c.a(0.02), line: c.a(0.8), radius: n.radii[0].min(r.w.min(r.h) / 2.0) });
            }
        }
        out
    })
}
