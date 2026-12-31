//! Where elements are on screen and what is under a point, with scrolling, zooming, sticking, and the
//! offset, scale and rotation of layers. Uses where things are going, not where a spring has them now.

use super::*;

impl Ui {
    pub fn zooms(&self, id: NodeId) -> bool {
        self.zooming > 0 && self.n(id).layer.as_ref().is_some_and(|l| l.1.zoom.is_some())
    }
    /// How much finer than the window an element is painted, because it is zoomed.
    pub fn density(&self, id: NodeId) -> f32 {
        let (mut d, mut p) = (1.0, self.n(id).parent);
        while self.zooming > 0 && p != NONE {
            if self.zooms(p) {
                d *= self.n(p).ext.as_ref().unwrap().density;
            }
            p = self.n(p).parent;
        }
        d
    }

    /// The element's nearest scrolling ancestor.
    pub fn scroller_of(&self, id: NodeId) -> Option<NodeId> {
        let mut p = self.n(id).parent;
        while p != NONE {
            if self.scrolls(p) != [false; 2] {
                return Some(p);
            }
            p = self.n(p).parent;
        }
        None
    }

    /// How content moves inside its element: a point times the factor, plus the offset.
    pub fn content_shift(&self, id: NodeId) -> ([f32; 2], f32) {
        let n = self.n(id);
        let Some(e) = n.ext.as_ref().filter(|e| e.scrolls != [false; 2]) else { return ([0.0; 2], 1.0) };
        let zooms = self.zooms(id);
        let k = if zooms { e.zoom } else { 1.0 };
        let margin = |view: f32, size: f32| if zooms { ((view - size * k) / 2.0).max(0.0) } else { 0.0 };
        let m = [margin(n.rect.w, e.scroll_size.0), margin(n.rect.h, e.scroll_size.1)];
        ([0, 1].map(|i| m[i] - (e.exact[i] - e.origin[i]) as f32), k)
    }

    /// How far each edge (left, top, right, bottom) may push a sticky element: to the end of its parent.
    pub fn sticky_room(&self, id: NodeId) -> [f32; 4] {
        let n = self.n(id);
        if n.parent == NONE {
            return [0.0; 4];
        }
        let p = self.n(n.parent);
        let (w, h) = match &p.ext {
            Some(e) if e.scrolls != [false; 2] => {
                let size = self.scroll_size(self.n(id).parent);
                (p.rect.w.max(size.0 as f32), p.rect.h.max((size.1 - e.origin[1]) as f32))
            }
            _ => (p.rect.w, p.rect.h),
        };
        let (r, pad) = (n.rect, p.st.pad);
        let end = n.ext.as_ref().and_then(|e| e.sticky_end).unwrap_or(h - pad[3]);
        [w - pad[2] - r.x - r.w, end - r.y - r.h, r.x - pad[0], r.y - pad[1]].map(|v| v.max(0.0))
    }

    /// How far a sticky element is pushed right now.
    fn stuck(&self, id: NodeId) -> (f32, f32) {
        let Some(edge) = self.n(id).ext.as_ref().and_then(|e| e.sticky) else { return (0.0, 0.0) };
        let Some(area) = self.scroller_of(id) else { return (0.0, 0.0) };
        let r = self.n(id).rect;
        let (mut x, mut y, mut p) = (r.x, r.y, self.n(id).parent);
        while p != area {
            let (px, py) = self.spot(p);
            (x, y, p) = (x + px, y + py, self.n(p).parent);
        }
        let ([ox, oy], _) = self.content_shift(area);
        let (v, room) = (self.n(area).rect, self.sticky_room(id));
        let push = |at: f32, size: f32, view: f32, i: usize| {
            let mut d = edge[i].map_or(0.0, |e| (e - at).clamp(0.0, room[i]));
            d -= edge[i + 2].map_or(0.0, |e| (at + d + size + e - view).clamp(0.0, room[i + 2]));
            d
        };
        (push(x + ox, r.w, v.w, 0), push(y + oy, r.h, v.h, 1))
    }

    /// Where an element is in its parent's content, counted from the very start.
    pub fn shift(&self, id: NodeId) -> (f32, f32) {
        let p = self.n(id).parent;
        let origin = if p == NONE { [0.0; 2] } else { self.n(p).ext.as_ref().map_or([0.0; 2], |e| e.origin) };
        let (x, y) = self.spot(id);
        (x + origin[0] as f32, y + origin[1] as f32)
    }
    /// Top left corner in the parent's content, before scale and rotation.
    fn spot(&self, id: NodeId) -> (f32, f32) {
        let n = self.n(id);
        let (dx, dy) = n.layer.as_ref().map_or((0.0, 0.0), |l| (l.1.dx, l.1.dy));
        let (sx, sy) = if n.st.sticky { self.stuck(id) } else { (0.0, 0.0) };
        (n.rect.x + dx + sx, n.rect.y + dy + sy)
    }

    /// A point in the parent's content, seen from the element's corner.
    pub fn into(&self, id: NodeId, x: f32, y: f32) -> (f32, f32) {
        let n = self.n(id);
        let (sx, sy) = self.spot(id);
        let (x, y) = (x - sx, y - sy);
        match &n.layer {
            Some((_, p)) if p.scale != 1.0 || p.rotate != 0.0 => {
                let (cx, cy) = (n.rect.w / 2.0, n.rect.h / 2.0);
                let (s, c) = p.rotate.sin_cos();
                let (x, y) = (x - cx, y - cy);
                ((x * c + y * s) / p.scale + cx, (y * c - x * s) / p.scale + cy)
            }
            _ => (x, y),
        }
    }
    fn out_of(&self, id: NodeId, mut x: f32, mut y: f32) -> (f32, f32) {
        let n = self.n(id);
        if let Some((_, p)) = n.layer.as_ref().filter(|l| l.1.scale != 1.0 || l.1.rotate != 0.0) {
            let (cx, cy) = (n.rect.w / 2.0, n.rect.h / 2.0);
            let (s, c) = p.rotate.sin_cos();
            let (a, b) = ((x - cx) * p.scale, (y - cy) * p.scale);
            (x, y) = (a * c - b * s + cx, a * s + b * c + cy);
        }
        let (sx, sy) = self.spot(id);
        (x + sx, y + sy)
    }

    /// A point of the element in its window.
    pub fn to_window(&self, mut id: NodeId, x: f32, y: f32) -> (f32, f32) {
        let (mut x, mut y) = self.out_of(id, x, y);
        while self.n(id).parent != NONE {
            id = self.n(id).parent;
            let ([ox, oy], k) = self.content_shift(id);
            (x, y) = self.out_of(id, x * k + ox, y * k + oy);
        }
        (x, y)
    }
    /// A point in the window, seen from the element's corner.
    pub fn from_window(&self, id: NodeId, x: f32, y: f32) -> (f32, f32) {
        let p = self.n(id).parent;
        let (x, y) = if p == NONE {
            (x, y)
        } else {
            let (x, y) = self.from_window(p, x, y);
            let ([ox, oy], k) = self.content_shift(p);
            ((x - ox) / k, (y - oy) / k)
        };
        self.into(id, x, y)
    }

    /// Which of the elements whose place somebody wants to know have moved, and where to.
    pub fn moved_to(&mut self) -> Vec<(Signal<Rect>, Rect)> {
        if self.placed.is_empty() {
            return vec![];
        }
        let mut watched = std::mem::take(&mut self.placed);
        watched.retain(|w| w.1.alive());
        let moved = watched.iter_mut().filter_map(|w| {
            let now = self.bounds(w.0);
            (std::mem::replace(&mut w.2, now) != now).then_some((w.1, now))
        });
        let moved = moved.collect();
        self.placed = watched;
        moved
    }

    /// The box around the element in its window.
    pub fn bounds(&self, id: NodeId) -> Rect {
        let r = self.n(id).rect;
        let (mut x, mut y, mut cur) = (0.0f32, 0.0f32, id);
        let mut transformed = false;
        loop {
            let n = self.n(cur);
            if n.layer.as_ref().is_some_and(|(_, p)| p.scale != 1.0 || p.rotate != 0.0) {
                transformed = true;
                break;
            }
            let (sx, sy) = self.spot(cur);
            x += sx;
            y += sy;
            if n.parent == NONE {
                break;
            }
            cur = n.parent;
            let ([ox, oy], k) = self.content_shift(cur);
            if k != 1.0 {
                transformed = true;
                break;
            }
            x += ox;
            y += oy;
        }
        if !transformed {
            return Rect { x: x.min(x + r.w), y: y.min(y + r.h), w: r.w.abs(), h: r.h.abs() };
        }
        let p = [(0.0, 0.0), (r.w, 0.0), (0.0, r.h), (r.w, r.h)].map(|(x, y)| self.to_window(id, x, y));
        let (x, y) = p.iter().fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
        let (x1, y1) = p.iter().fold((f32::MIN, f32::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        Rect { x, y, w: x1 - x, h: y1 - y }
    }

    /// The innermost element under a point, given from the corner of `top`, which has a layer.
    /// Goes through things in the reverse order they are painted in: layers from the front, then
    /// what is painted into `top` itself.
    pub fn hit(&self, top: NodeId, x: f32, y: f32) -> Option<NodeId> {
        let n = self.n(top);
        let inside = x >= 0.0 && y >= 0.0 && x < n.rect.w && y < n.rect.h;
        if n.st.hidden || n.st.leaving || n.st.ghost || n.ext.as_ref().is_some_and(|e| e.click_through) || (!inside && n.layer.as_ref().is_some_and(|l| l.1.clip)) {
            return None;
        }
        let mut layers: Vec<(i16, NodeId, f32, f32)> = vec![];
        let mut own = None;
        self.gather(top, x, y, &mut layers, &mut own);
        if layers.len() > 1 && layers.iter().any(|l| l.0 != 0) {
            layers.sort_by_key(|l| l.0);
        }
        layers.iter().rev().find_map(|&(_, id, x, y)| self.hit(id, x, y)).or(own)
    }

    /// Everything painted into the same layer as `id`: remembers the last solid element, and the layers above.
    fn gather(&self, id: NodeId, x: f32, y: f32, layers: &mut Vec<(i16, NodeId, f32, f32)>, own: &mut Option<NodeId>) {
        let n = self.n(id);
        let inside = x >= 0.0 && y >= 0.0 && x < n.rect.w && y < n.rect.h;
        if inside && self.solid(n) {
            *own = Some(id);
        }
        if n.children.is_empty() || !(inside || n.loose) {
            return;
        }
        let ([ox, oy], k) = self.content_shift(id);
        let (x, y) = ((x - ox) / k, (y - oy) / k);
        for &c in &n.children {
            let k = self.n(c);
            if k.st.hidden || k.st.leaving || k.st.ghost || k.ext.as_ref().is_some_and(|e| e.click_through) {
                continue;
            }
            if let Some((_, p)) = &k.layer {
                let (lx, ly) = if !k.st.sticky && p.scale == 1.0 && p.rotate == 0.0 {
                    (x - (k.rect.x + p.dx), y - (k.rect.y + p.dy))
                } else {
                    self.into(c, x, y)
                };
                let inside = lx >= 0.0 && ly >= 0.0 && lx < k.rect.w && ly < k.rect.h;
                if inside || (k.loose && !p.clip) {
                    layers.push((k.st.z, c, lx, ly));
                }
            } else {
                let (lx, ly) = if k.st.sticky { self.into(c, x, y) } else { (x - k.rect.x, y - k.rect.y) };
                if k.loose || (lx >= 0.0 && ly >= 0.0 && lx < k.rect.w && ly < k.rect.h) {
                    self.gather(c, lx, ly, layers, own);
                }
            }
        }
    }

    /// Glass, filled boxes and whatever was opened above the rest stop the pointer; bare containers let it through to what is behind.
    fn solid(&self, n: &Node) -> bool {
        !n.fill_invisible()
            || n.layer.as_ref().is_some_and(|l| l.1.material.is_some() || l.1.shield)
            || n.ext.as_ref().is_some_and(|e| {
                e.on_click.is_some() || e.gestures.is_some() || !e.on_hover.is_empty() || e.hover_fill.is_some() || e.list.is_some() || e.scrolls != [false; 2]
                    || !e.on_event.is_empty() || e.widget.is_some() || e.focusable || e.cursor.is_some()
            })
    }

    /// From the window's root to `id`.
    pub fn path_to(&self, mut id: NodeId) -> Vec<NodeId> {
        let mut path = vec![];
        while id != NONE {
            path.push(id);
            id = self.n(id).parent;
        }
        path.reverse();
        path
    }
}

impl El {
    /// Where the element is in its window, in logical pixels, as of the last layout.
    pub fn bounds(self) -> Rect {
        ui(|u| u.bounds(self.0))
    }
    /// [`El::bounds`] as a signal, kept up to date while things move and scroll. It is looked up for every change on
    /// screen, so ask for it where something follows an element, not in every row.
    pub fn placed(self) -> Signal<Rect> {
        let now = self.bounds();
        let s = signal(now);
        ui(|u| u.placed.push((self.0, s, now)));
        s
    }
    /// A point in the window, seen from the element's top left corner, whatever is scrolled, zoomed or turned.
    pub fn local(self, x: f32, y: f32) -> (f32, f32) {
        ui(|u| u.from_window(self.0, x, y))
    }
    /// The window it is in. None: it is not shown anywhere.
    pub fn window(self) -> Option<WindowId> {
        ui(|u| u.window_of(self.0).map(|w| w.id))
    }
    /// Among layers next to each other, those with a higher number are in front. The usual number is 0.
    pub fn z(self, z: i16) -> El {
        self.layer().style(|s| s.z = z)
    }
    /// The pointer goes through this element and everything in it.
    pub fn no_pointer(self) -> El {
        ui(|u| u.nodes[self.0 as usize].st.ghost = true);
        self
    }
    /// Stays in view while its parent does: scrolling stops it this far below the top of the area.
    pub fn sticky(self, top: f32) -> El {
        self.sticky_edges(None, Some(top), None, None)
    }
    /// Like `sticky`, for any of the sides.
    pub fn sticky_edges(self, left: Option<f32>, top: Option<f32>, right: Option<f32>, bottom: Option<f32>) -> El {
        ui(|u| {
            let n = &mut u.nodes[self.0 as usize];
            n.ext().sticky = Some([left, top, right, bottom]);
            n.st.sticky = true;
            n.st.z = n.st.z.max(1);
        });
        self.layer()
    }
}

impl Ui {
    /// The content of a zoomed element is painted again at its new size once the zoom has come to rest.
    pub fn sharpen_later(&mut self, id: NodeId, zoom: f32) {
        crate::task::after(std::time::Duration::from_millis(140), move || {
            ui(|u| {
                if !u.nodes.get(id as usize).is_some_and(|n| n.live) || !u.zooms(id) {
                    return;
                }
                let e = u.nodes[id as usize].ext();
                let density = zoom.clamp(0.25, 4.0);
                if e.zoom != zoom || e.density == density {
                    return;
                }
                e.density = density;
                let mut todo = vec![id];
                while let Some(i) = todo.pop() {
                    if u.n(i).layer.is_some() {
                        u.dirty_content.insert(i);
                        u.mark_props(i);
                    }
                    todo.extend(&u.nodes[i as usize].children);
                }
            })
        });
    }
}

impl El {
    /// The content can be zoomed between these factors, with a pinch or Ctrl and the wheel, and moved
    /// around. All of it runs on the render thread; text is made sharp again when the zoom rests.
    pub fn zoomable(self, min: f32, max: f32) -> El {
        let min = min.max(0.01).min(100.0);
        let max = max.max(min).min(100.0);
        self.scroll_axes(true, true).props(|p| p.zoom = Some((min, max)));
        ui(|u| {
            u.zooming += 1;
            let e = u.nodes[self.0 as usize].ext();
            (e.zoom, e.density) = (1.0, 1.0);
        });
        self
    }
    /// How far the content is zoomed.
    pub fn zoom(self) -> f32 {
        ui(|u| if u.zooms(self.0) { u.n(self.0).ext.as_ref().unwrap().zoom } else { 1.0 })
    }
    /// When scrollbars are visible.
    pub fn scrollbars(self, b: Bars) -> El {
        self.props(|p| p.bars = b)
    }
    /// Content can be pulled past its ends and springs back. The default on macOS.
    pub fn rubber(self, on: bool) -> El {
        self.props(|p| p.rubber = on)
    }
    /// Scrolling that has reached the end here never goes on to the area around.
    pub fn contain_scroll(self) -> El {
        self.props(|p| p.contain = true)
    }
}
