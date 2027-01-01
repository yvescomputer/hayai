//! Turns elements into layer content and layer numbers, in physical pixels.
//!
//! A layer is painted as a whole the first time, and when elements come or go. Every element remembers
//! where its instances went (`Spot`). When it changes later, only those are made again and sent as a
//! `Patch`, so the cost follows what changed and not how much is on the layer.

use super::{batch::{inside, join}, *};

/// Numbers in narrow cells can be a pixel or two wider than their cell. Once one is, all of them get that much room,
/// so the next one does not mean painting the whole layer. More would only get in the way of others.
const SPILL: f32 = 4.0;

impl Ui {
    /// The instances of one element, without what is in it. `at` is where its parent is in the layer.
    /// With `rest`, room is left for what the element may need later.
    fn paint_own(&mut self, id: NodeId, r: Rect, s: f32, out: &mut Content, rest: bool) {
        let n = self.nodes.at(id);
        // Edges land on whole pixels, so they stay crisp at any scale.
        let (x0, y0) = ((r.x * s).round(), (r.y * s).round());
        let (x1, y1) = (((r.x + r.w) * s).round(), ((r.y + r.h) * s).round());
        let had = out.shapes.len();
        let (ext, hovered) = (n.ext.as_deref(), n.hovered);
        // Even when the pointer is elsewhere, leave space to patch in the hover fill.
        let hover = ext.and_then(|e| e.hover_fill);
        let active = hover.filter(|_| hovered);
        let border = n.border();
        let glass = n.layer.as_ref().is_some_and(|l| l.1.material.is_some());
        let shadow = n.shadow().filter(|_| !glass);
        if let Some(e) = ext.filter(|e| !glass && e.shadows.iter().any(|h| h.0 == Falls::Out)) {
            let max = (x1 - x0).min(y1 - y0) / 2.0;
            let radii = n.radii().map(|r| (r * s).min(max));
            let smoothing = n.curve();
            for (_, h) in e.shadows.iter().filter(|h| h.0 == Falls::Out) {
                out.shape(Shape {
                    rect: [x0, y0, x1 - x0, y1 - y0], radii, smoothing, shadow_color: h.color.0,
                    shadow: [h.x * s, h.y * s, h.blur * s, h.spread * s], ..Default::default()
                });
            }
        }
        if !n.has_gradient && active.is_none() && border.is_none() && shadow.is_none() {
            if n.color.0 >> 24 != 0 {
                let max = (x1 - x0).min(y1 - y0) / 2.0;
                let radii = if !n.has_radii { [(n.radius * s).min(max); 4] } else { n.radii().map(|r| (r * s).min(max)) };
                out.shape(Shape {
                    rect: [x0, y0, x1 - x0, y1 - y0],
                    radii,
                    colors: [n.color.0; 4],
                    smoothing: n.curve(),
                    ..Default::default()
                });
            }
        } else {
            let fill = active.unwrap_or_else(|| n.fill());
            if !fill.invisible() || border.is_some() || shadow.is_some() {
                let (bw, b0, b1) = border.unwrap_or((0.0, Color::CLEAR, Color::CLEAR));
                let sh = shadow.unwrap_or(Shadow { color: Color::CLEAR, x: 0.0, y: 0.0, blur: 0.0, spread: 0.0 });
                let max = (x1 - x0).min(y1 - y0) / 2.0;
                let radii = if !n.has_radii { [(n.radius * s).min(max); 4] } else { n.radii().map(|r| (r * s).min(max)) };
                out.shape(Shape {
                    rect: [x0, y0, x1 - x0, y1 - y0],
                    radii,
                    colors: fill.colors,
                    stops: fill.stops,
                    fill_kind: fill.kind,
                    geo: fill.geo,
                    border: [b0.0, b1.0],
                    border_width: if bw > 0.0 { (bw * s).round().max(1.0) } else { 0.0 },
                    smoothing: n.curve(),
                    shadow_color: sh.color.0,
                    shadow: [sh.x * s, sh.y * s, sh.blur * s, sh.spread * s],
                });
            }
        }
        if let Some(e) = ext.filter(|e| !e.shadows.is_empty()) {
            let line = border.map_or(0.0, |b| (b.0 * s).round());
            let radii = n.radii();
            let smoothing = n.curve();
            for (falls, i) in e.shadows.iter().filter(|i| i.0 != Falls::Out) {
                let b = if *falls == Falls::In { line } else { 0.0 };
                let (w, h) = (x1 - x0 - 2.0 * b, y1 - y0 - 2.0 * b);
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                out.shape(Shape {
                    rect: [x0 + b, y0 + b, w, h], radii: radii.map(|r| (r * s - b).clamp(0.0, w.min(h) / 2.0)), smoothing,
                    fill_kind: 4, colors: [i.color.0; 4], geo: [i.x * s, i.y * s, i.blur * s, i.spread * s], ..Default::default()
                });
            }
        }
        let (st, varies, want) = (n.st, n.varies, n.want.1);
        for _ in out.shapes.len() - had..if rest { (n.want.0 as usize).max(hover.is_some() as usize) } else { 0 } {
            out.shape(nothing(x0, y0));
        }
        if let Some(t) = self.nodes.at_text(id) {
            let w = (r.w - st.pad[0] - st.pad[2]) * s;
            let p = self.text.rich_paragraph(&t.0, &t.1, &t.2, s, w).in_width(w);
            let y = ((r.y + st.pad[1]) * s).round();
            let (had, x) = (out.glyphs.len(), (r.x + st.pad[0]) * s);
            if let Some(range) = self.picked.as_ref().and_then(|p| p.ranges.get(&id)) {
                let look = self.selection_look;
                let mut rects = p.selection_in(range.clone(), look.tight);
                rects.iter_mut().for_each(|r| (r.x, r.y) = (r.x + x, r.y + y));
                for i in 0..rects.len() {
                    out.shape(picking::behind(&rects, i, look.radius.unwrap_or(0.0) * s, self.selection_color));
                }
            }
            self.text.paint(&p, t.1.color, &t.2, x, y, 0..usize::MAX, out);
            if rest && varies {
                let n = out.glyphs.len() - had;
                for _ in n..(n + 3).next_multiple_of(4).max(want as usize) {
                    out.glyph(no_glyph(x0, y0));
                }
            }
        } else if let Some(w) = self.widget(id) {
            let p = st.pad;
            let (x0, y0) = (((r.x + p[0]) * s).round(), ((r.y + p[1]) * s).round());
            let rect = Rect { x: x0, y: y0, w: ((r.x + r.w - p[2]) * s).round() - x0, h: ((r.y + r.h - p[3]) * s).round() - y0 };
            let n = self.nodes.at(id);
            let max = rect.w.min(rect.h).max(0.0) / 2.0;
            let radii = n.radii().map(|r| ((r - p[0].max(p[1]).max(p[2]).max(p[3])) * s).clamp(0.0, max));
            let border = n.border().filter(|b| b.0 > 0.0 && p == [0.0; 4]).map(|b| ((b.0 * s).round().max(1.0), b.1, b.2));
            let (smoothing, color) = (n.curve(), n.ext.as_ref().and_then(|e| e.color).unwrap_or(rgb(0xFFFFFF)));
            let focused = self.windows.iter().any(|w| w.focus == id);
            let had = out.glyphs.len();
            w.borrow_mut().paint(&mut PaintCx { text: &mut self.text, scale: s, rect, hovered, focused, radii, smoothing, border, selection: self.selection_color, selection_look: self.selection_look, color, out });
            if rest && varies && out.glyphs.len() > had + 3 && plain(&out.runs) {
                let n = out.glyphs.len() - had;
                for _ in n..(n + 3).next_multiple_of(4).max(want as usize) {
                    out.glyph(no_glyph(x0, y0));
                }
            }
            self.note_waiting(id);
        }
    }

    /// Whether nothing next to it or around it is painted after it into the same layer.
    fn ends_layer(&self, mut id: NodeId) -> bool {
        while self.nodes.at(id).layer.is_none() {
            let up = self.nodes.at(id).parent;
            if up == NONE || self.nodes.at(up).children.last() != Some(&id) {
                return false;
            }
            id = up;
        }
        true
    }

    /// Where a layer in `parent` can be.
    fn layer_place(&self, id: NodeId, parent: Rect) -> Rect {
        let n = self.nodes.at(id);
        match n.ext.as_ref().and_then(|e| e.reach) {
            Some((a, _)) => Rect { x: parent.x + a.x, y: parent.y + a.y, ..a },
            None => n.place(parent, false),
        }
    }

    /// Whether `r` meets a layer that comes before `id` in the same layer. They may have moved since that was painted.
    fn meets_layer(&self, id: NodeId, r: Rect) -> bool {
        // None: go on after this element.
        fn look(u: &Ui, at: NodeId, parent: Rect, id: NodeId, r: &Rect) -> Option<bool> {
            let n = u.nodes.at(at);
            if at == id {
                return Some(false);
            }
            if n.st.hidden {
                return None;
            }
            if n.layer.is_some() {
                return (n.st.z <= 0 && touch(&u.layer_place(at, parent), r)).then_some(true);
            }
            let place = n.place(parent, false);
            n.children.iter().find_map(|c| look(u, *c, place, id, r))
        }
        let mut root = id;
        while self.nodes.at(root).layer.is_none() {
            root = self.nodes.at(root).parent;
        }
        self.nodes.at(root).children.iter().find_map(|c| look(self, *c, Rect::default(), id, &r)).unwrap_or(true)
    }

    /// Whether the element paints something where a layer before it is.
    fn passes_under(&self, id: NodeId, r: Rect) -> bool {
        let n = self.nodes.at(id);
        let paints = !n.fill_invisible() || n.text.is_some()
            || n.border().is_some() || n.shadow().is_some()
            || n.ext.as_ref().is_some_and(|e| e.hover_fill.is_some() || !e.shadows.is_empty() || e.widget.is_some());
        paints && self.passed.iter().any(|a| touch(a, &r))
    }
    fn paint_node(&mut self, id: NodeId, parent: Rect, out: &mut Content, layers: &mut Vec<(i16, LayerId)>, top: bool, s: f32) {
        let n = self.nodes.at(id);
        if n.st.hidden {
            return;
        }
        if !top {
            if let Some((l, _)) = &n.layer {
                layers.push((n.st.z, *l));
                if n.st.z <= 0 {
                    let r = self.layer_place(id, parent);
                    self.passed.push(r);
                }
                return;
            }
        }
        let r = n.place(parent, top);
        if !top && !self.passed.is_empty() && self.passes_under(id, r) {
            // Layers lie on top of what is painted here. What comes after one and touches it has to be one too.
            self.promote(id);
            layers.push((0, self.nodes.at(id).layer.as_ref().unwrap().0));
            self.passed.push(r);
            return;
        }
        let from = (out.shapes.len(), out.glyphs.len(), out.sprites.len() + out.quads.len());
        out.split = true;
        self.paint_own(id, r, s, out, true);
        if top {
            out.own = out.shapes.len() as u32;
        }
        let mixed = out.sprites.len() + out.quads.len() > from.2 || !plain(&out.runs);
        let (shapes, glyphs) = (&out.shapes[from.0..], &out.glyphs[from.1..]);
        let mut area = batch::area(shapes, glyphs);
        let (epoch, chunk, n) = (self.epoch, self.chunks.len() as u16, self.nodes.at(id));
        if n.varies || !shapes.is_empty() {
            area = join(area, pixels(r, s));
        }
        if n.varies && !glyphs.is_empty() && !top {
            // Text that changes also changes its width. Alone in a box, it has all of it.
            let p = pixels(parent, s);
            let p = [p[0] - self.spill, p[1], p[2] + self.spill, p[3]];
            if inside(area, p) && self.n(n.parent).children.len() == 1 {
                area = p;
            }
        }
        // Nothing comes after it that could be covered: text that is still arriving gets more lines.
        let open = n.varies && n.text.is_some() && !top && self.ends_layer(id);
        let start = (from.0 as u32, from.1 as u32);
        let end = (out.shapes.len() as u32, out.glyphs.len() as u32);
        if mixed {
            self.batcher.add_fixed(start, end, &out.runs);
        } else {
            self.batcher.add(start, end, if open { [area[0], area[1], area[2], f32::MAX] } else { area });
        }
        out.runs.clear();
        let n = self.nodes.at_mut(id);
        n.spot = Spot { epoch, chunk, shape: start.0, glyph: start.1, shapes: end.0 - start.0, glyphs: end.1 - start.1, area, mixed, open };
        n.repaint = Repaint::No;
        let mut i = 0;
        while let Some(&c) = self.nodes.at(id).children.get(i) {
            i += 1;
            self.paint_node(c, r, out, layers, false, s);
            if self.cutting && out.shapes.len() + out.glyphs.len() > CHUNK {
                self.cut(out);
            }
        }
    }

    /// Paints a layer: its own content and what lies on top. What scrolls is separate from the element's
    /// own box, and in parts, so that only those in view are drawn. They come after the first content.
    fn paint_layer(&mut self, id: NodeId, s: f32) -> (Vec<Content>, Vec<(i16, LayerId)>) {
        let mut part = Content { changing: self.n(id).changing, ..Default::default() };
        let mut kids = vec![];
        self.passed.clear();
        self.batcher.begin();
        self.spill = self.n(id).spill as f32;
        if self.scrolls(id) == [false; 2] {
            self.paint_node(id, Rect::default(), &mut part, &mut kids, true, s);
            self.cut(&mut part);
            return (std::mem::take(&mut self.chunks), kids);
        }
        let children = std::mem::take(&mut self.nodes[id as usize].children);
        self.paint_node(id, Rect::default(), &mut part, &mut kids, true, s);
        self.cut(&mut part);
        self.cutting = true;
        let s = if self.zooms(id) { s * self.n(id).ext.as_ref().unwrap().density } else { s };
        for &k in &children {
            self.paint_node(k, Rect::default(), &mut part, &mut kids, false, s);
            if part.shapes.len() + part.glyphs.len() > CHUNK {
                self.cut(&mut part);
            }
        }
        self.cutting = false;
        self.nodes[id as usize].children = children;
        if !part.is_empty() {
            self.cut(&mut part);
        }
        (std::mem::take(&mut self.chunks), kids)
    }

    /// Ends a content and starts the next one.
    fn cut(&mut self, c: &mut Content) {
        c.runs.extend_from_slice(self.batcher.finish((c.shapes.len() as u32, c.glyphs.len() as u32)));
        let next = Content { changing: c.changing, ..Default::default() };
        self.chunks.push(std::mem::replace(c, next));
        self.batcher.begin();
    }

    /// Hands over what scrolls in an element. Parts that came out the same as last time stay where they are.
    fn send_chunks(&mut self, id: NodeId, window: WindowId, parts: Vec<Content>, commit: &mut Commit) -> Vec<LayerId> {
        let mut have = std::mem::take(&mut self.nodes[id as usize].ext().chunks);
        while have.len() < parts.len() {
            let l = self.new_layer();
            commit.ops.push(Op::Props(l, Box::new(Props { window, ..Default::default() })));
            have.push((l, 0));
        }
        for (l, _) in have.drain(parts.len()..) {
            commit.ops.push(Op::Remove(l));
            self.free_layers.push(l);
        }
        for (c, (l, was)) in parts.into_iter().zip(&mut have) {
            let now = fingerprint(&c);
            if std::mem::replace(was, now) != now {
                commit.ops.push(Op::Content(*l, c));
            }
        }
        let ids = have.iter().map(|h| h.0).collect();
        self.nodes[id as usize].ext().chunks = have;
        ids
    }

    /// Paints an element again into the place it already has. False if it does not fit there.
    fn patch_node(&mut self, id: NodeId, parent: Rect, top: bool, deep: bool, s: f32, epoch: u32, new: &mut Content, patches: &mut Vec<Patch>) -> bool {
        let n = self.nodes.at(id);
        if n.st.hidden || (!top && n.layer.is_some()) {
            return true;
        }
        let spot = n.spot;
        if spot.mixed || spot.epoch != epoch {
            return false;
        }
        let r = n.place(parent, top);
        new.clear();
        self.paint_own(id, r, s, new, false);
        let (shapes, glyphs) = (new.shapes.len(), new.glyphs.len());
        let area = batch::area(&new.shapes, &new.glyphs);
        let mut fits = inside(area, spot.area);
        if !fits && spot.open && inside(area, [spot.area[0], spot.area[1], spot.area[2], f32::MAX]) && !self.meets_layer(id, r) {
            (fits, self.nodes.at_mut(id).spot.area[3]) = (true, area[3]);
        }
        let n = self.nodes.at(id);
        if !fits && !top && n.varies && shapes == 0 && self.n(n.parent).children.len() == 1 {
            let p = pixels(parent, s);
            self.spill = (p[0] - area[0]).max(area[2] - p[2]).ceil();
        }
        let n = self.nodes.at_mut(id);
        if !new.sprites.is_empty() || !new.quads.is_empty() || !plain(&new.runs) || !fits {
            return false;
        }
        if shapes > spot.shapes as usize || glyphs > spot.glyphs as usize {
            // Text at the end that has become longer goes on: room for that, or all of the layer is painted with every word.
            let more = n.text.is_some() && glyphs > 16 && self.ends_layer(id);
            let (shapes, glyphs) = if more { (shapes + 4 * (shapes > 0) as usize, glyphs + (glyphs / 2).max(32)) } else { (shapes, glyphs) };
            let n = self.nodes.at_mut(id);
            n.want = (shapes.min(255) as u8, glyphs.next_multiple_of(4).min(65535) as u16);
            return false;
        }
        n.repaint = Repaint::No;
        let (x, y) = ((r.x * s).round(), (r.y * s).round());
        new.shapes.resize(spot.shapes as usize, nothing(x, y));
        new.glyphs.resize(spot.glyphs as usize, no_glyph(x, y));
        while patches.len() <= spot.chunk as usize {
            patches.push(Patch::default());
        }
        patches[spot.chunk as usize].add(spot.shape, &new.shapes, spot.glyph, &new.glyphs);
        let kids = if deep { n.children.len() } else { 0 };
        (0..kids).all(|i| {
            let c = self.nodes.at(id).children[i];
            self.patch_node(c, r, false, true, s, epoch, new, patches)
        })
    }

    /// Repaints single elements in place. Layers where that does not work end up in `dirty_content`.
    fn patch(&mut self, commit: &mut Commit) {
        let mut todo = std::mem::take(&mut self.dirty_paint);
        let mut new = std::mem::take(&mut self.scratch);
        let mut patches: FxHashMap<NodeId, Vec<Patch>> = Default::default();
        // Neighbours in the list are usually in the same layer.
        let (mut layer, mut open) = (NONE, None::<Vec<Patch>>);
        let mut path: Vec<NodeId> = vec![];
        for id in todo.drain(..) {
            let n = self.n(id);
            let (how, epoch) = (n.repaint, n.spot.epoch);
            if how == Repaint::No {
                continue;
            }
            self.nodes[id as usize].repaint = Repaint::No;
            path.clear();
            let mut root = id;
            let mut hidden = false;
            while root != NONE && self.n(root).layer.is_none() {
                path.push(root);
                hidden |= self.n(root).st.hidden;
                root = self.n(root).parent;
            }
            // Not on the picture that is there: hidden when its layer was painted.
            if root == NONE || hidden || self.n(root).spot.epoch != epoch {
                continue;
            }
            if root != layer {
                if let Some(p) = open.take() {
                    patches.insert(layer, p);
                }
                layer = root;
                open = if self.dirty_content.contains(&root) { None } else { Some(patches.remove(&root).unwrap_or_default()) };
            }
            let (Some(p), Some(s)) = (&mut open, self.scale_of(root)) else { continue };
            let s = if self.zooming > 0 { s * self.density(id) } else { s };
            // From the top down, so positions come out exactly as when painting everything.
            let at = path.iter().skip(1).rev().fold(Rect::default(), |at, p| self.n(*p).place(at, false));
            self.text.atlas.begin(self.n(root).layer.as_ref().unwrap().0, false);
            self.spill = 0.0;
            let fits = self.n(root).changing && self.patch_node(id, at, id == root, how == Repaint::Deep, s, epoch, &mut new, p);
            if fits {
                crate::dev::patched(id, root, self.n(id).site);
            }
            if !fits {
                let l = &mut self.nodes[root as usize];
                l.changing = true;
                if (0.0..=SPILL).contains(&self.spill) {
                    l.spill = l.spill.max(self.spill as u8);
                }
                self.dirty_content.insert(root);
                open = None;
            }
        }
        if let Some(p) = open {
            patches.insert(layer, p);
        }
        for (id, p) in patches {
            for (i, p) in p.into_iter().enumerate().filter(|(_, p)| !p.shapes.is_empty() || !p.glyphs.is_empty()) {
                let layer = if i == 0 {
                    self.n(id).layer.as_ref().unwrap().0
                } else {
                    let c = &mut self.nodes[id as usize].ext().chunks[i - 1];
                    c.1 = 0; // no longer what it was
                    c.0
                };
                commit.ops.push(Op::Patch(layer, Box::new(p)));
            }
        }
        (self.dirty_paint, self.scratch) = (todo, new);
    }

    /// The layer of an element as the render thread wants to know it, with the place it has now.
    pub(super) fn layer_props(&self, id: NodeId, window: WindowId, s: f32) -> (LayerId, Box<Props>) {
        let s = s * self.density(id);
        let n = self.n(id);
        // Position relative to the nearest layer above.
        let (mut x, mut y, mut p) = (n.rect.x, n.rect.y, n.parent);
        while p != NONE && self.n(p).layer.is_none() {
            x += self.n(p).rect.x;
            y += self.n(p).rect.y;
            p = self.n(p).parent;
        }
        let (l, props) = n.layer.as_ref().unwrap();
        let mut q = props.clone();
        q.window = window;
        (q.x, q.y) = ((x * s).round(), (y * s).round());
        // As its content is painted, which begins at 0 and does not know where the layer is. Else the last pixel could be cut off.
        (q.w, q.h) = ((n.rect.w * s).round(), (n.rect.h * s).round());
        (q.dx, q.dy, q.blur) = (sane(q.dx * s, 1e6), sane(q.dy * s, 1e6), sane(q.blur * s, 1e4).max(0.0));
        (q.scale, q.rotate) = (sane(q.scale, 1e4), sane(q.rotate, 1e6));
        q.fade = q.fade.map(|v| sane(v * s, 1e6).max(0.0));
        q.radius = (n.radius * s).min(q.w.min(q.h) / 2.0);
        q.smoothing = n.curve();
        q.picture = n.ext.as_ref().and_then(|e| e.widget.as_ref()).is_some_and(|w| w.borrow().scales());
        if let Some(m) = &mut q.material {
            m.blur *= s;
            m.refraction *= s;
            q.shadow = n.shadow().map(|h| Shadow { x: h.x * s, y: h.y * s, blur: h.blur * s, spread: h.spread * s, ..h });
        }
        if let Some(e) = n.ext.as_ref().filter(|e| e.scrolls != [false; 2]) {
            let (w, h) = self.scroll_size(id);
            let s = s as f64;
            q.scroll = Some((if e.scrolls[0] { (w * s).round() } else { 0.0 }, if e.scrolls[1] { (h * s).round() } else { 0.0 }));
            q.origin = e.origin.map(|o| (o * s).round());
            if q.zoom.is_some() {
                q.density = e.density;
            }
        }
        if let Some(edge) = n.ext.as_ref().and_then(|e| e.sticky) {
            q.sticky = Some(Sticky { edge: edge.map(|e| e.map(|e| (e * s).round())), room: self.sticky_room(id).map(|r| (r * s).round()) });
        }
        (*l, q)
    }

    /// Notes where offsets put layers. One that goes where it has not been may come under something without a layer.
    fn follow_offsets(&mut self) {
        // Something that keeps going somewhere new does not have everything around it painted again each time.
        const OFTEN: u8 = 8;
        let mut grown = vec![];
        for &id in &self.dirty_props {
            let Some(n) = self.nodes.get(id as usize).filter(|n| n.live) else { continue };
            let Some((_, p)) = &n.layer else { continue };
            let old = n.ext.as_ref().and_then(|e| e.reach);
            if old.is_some_and(|o| o.1 == OFTEN) {
                continue;
            }
            if n.st.z > 0 || n.parent == NONE || old.is_none() && (p.dx, p.dy) == (0.0, 0.0) {
                continue;
            }
            let r = Rect { x: n.rect.x + p.dx, y: n.rect.y + p.dy, ..n.rect };
            let new = match old {
                // It glides over everything in between.
                Some((a, times)) => (both(a, r), times + 1),
                None => (both(n.rect, r), 0),
            };
            let new = if new.1 == OFTEN { (Rect { x: -1e9, y: -1e9, w: 2e9, h: 2e9 }, OFTEN) } else { new };
            if old.is_none_or(|o| o.0 != new.0) {
                grown.push((id, new));
            }
        }
        for (id, reach) in grown {
            self.nodes[id as usize].ext().reach = Some(reach);
            self.mark_structure(self.n(id).parent);
        }
    }

    /// Puts everything that changed since the last time into `commit`.
    pub fn paint(&mut self, commit: &mut Commit) {
        // Numbers of removed layers are used again, so what happened since the last time comes first, in its order.
        let offset = commit.ops.len();
        commit.relative_scroll.extend(self.prepends.drain(..).map(|i| offset + i));
        commit.ops.append(&mut self.ops);
        commit.requests.append(&mut self.requests);
        for w in self.windows.iter_mut().filter(|w| w.size.0 > 0.0) {
            if std::mem::take(&mut w.is_new) {
                commit.roots.push((w.id, self.nodes[w.root as usize].layer.as_ref().unwrap().0));
                if w.over != NONE {
                    commit.overs.push((w.id, self.nodes[w.over as usize].layer.as_ref().unwrap().0));
                }
            }
            if w.told != w.serial {
                w.told = w.serial;
                commit.sizes.push((w.id, w.serial, w.scale));
            }
        }
        self.place_ring();
        self.follow_offsets();
        // Elements that are in no window (yet) stay on the list.
        let mut elsewhere = vec![];
        self.text.atlas.start_frame();
        loop {
            self.patch(commit);
            let dirty: Vec<NodeId> = self.dirty_content.drain().collect();
            for &id in &dirty {
                let Some((window, s)) = self.window_of(id).filter(|w| w.size.0 > 0.0).map(|w| (w.id, w.scale)) else {
                    if self.n(id).live {
                        elsewhere.push(id);
                    }
                    continue;
                };
                let s = s * self.density(id);
                self.epoch = self.epoch.wrapping_add(1).max(1);
                self.text.atlas.begin(self.n(id).layer.as_ref().unwrap().0, true);
                let (mut parts, mut above) = self.paint_layer(id, s);
                let c = parts.remove(0);
                if above.iter().any(|k| k.0 != 0) {
                    above.sort_by_key(|k| k.0);
                }
                let mut kids = if self.scrolls(id) == [false; 2] { vec![] } else { self.send_chunks(id, window, parts, commit) };
                kids.extend(above.into_iter().map(|k| k.1));
                if self.ring.host == Some(id) {
                    kids.push(self.ring_layer());
                }
                let l = self.n(id).layer.as_ref().unwrap().0;
                self.nodes[id as usize].spot.epoch = self.epoch;
                crate::dev::painted(id, l, self.n(id).site, &c);
                commit.ops.push(Op::Content(l, c));
                commit.ops.push(Op::Children(l, kids));
                self.mark_props(id);
            }
            // The glyph atlas was full, and glyphs of some layers had to go.
            let robbed = std::mem::take(&mut self.text.atlas.robbed);
            if robbed.is_empty() && self.dirty_content.is_empty() {
                break;
            }
            self.dirty_content.extend(self.nodes.iter().filter(|(_, n)| n.layer.as_ref().is_some_and(|l| robbed.contains(&l.0))).map(|(i, _)| i));
        }
        self.text.end_painting();
        self.dirty_content.extend(elsewhere);
        let mut due = std::mem::take(&mut self.dirty_props);
        for id in due.drain(..) {
            self.nodes[id as usize].props_due = false;
            let Some((window, s)) = self.window_of(id).map(|w| (w.id, w.scale)) else {
                if self.n(id).live {
                    self.mark_props(id);
                }
                continue;
            };
            let (l, q) = self.layer_props(id, window, s);
            let later = self.n(id).ext.as_ref().and_then(|e| e.enter_later.as_ref()).map(|m| Box::new(Props { enter: Some(**m), ..(*q).clone() }));
            commit.ops.push(Op::Props(l, q));
            if let Some(p) = later {
                let n = &mut self.nodes[id as usize];
                n.layer.as_mut().unwrap().1.enter = p.enter;
                n.ext().enter_later = None;
                commit.ops.push(Op::Props(l, p));
            }
        }
        if self.dirty_props.is_empty() {
            self.dirty_props = due;
        }
        self.paint_ring(commit);
        commit.ops.append(&mut self.text.atlas.ops);
        commit.uploads.append(&mut self.text.atlas.uploads);
        #[cfg(feature = "images")]
        image::tidy();
        res::take(&mut commit.ops);
        self.tell_zones(commit);
        if self.zoom != 1.0 {
            commit.requests.iter_mut().for_each(|r| r.zoom(self.zoom));
        }
        for (id, to, how) in std::mem::take(&mut self.scroll_to) {
            let Some(s) = self.window_of(id).map(|w| w.scale) else { continue };
            if let Some((layer, _)) = &self.n(id).layer {
                let [x, y] = to.map(|v| v.map(|v| (v * s as f64).round()));
                if how == Some(ScrollAim::Step) {
                    commit.relative_scroll.push(commit.ops.len());
                }
                commit.ops.push(Op::ScrollTo { layer: *layer, x, y, animate: how.is_some() });
            }
        }
        for (id, a, b) in std::mem::take(&mut self.ready) {
            if let Some((l, _)) = self.nodes.get(id as usize).and_then(|n| n.layer.as_ref()) {
                commit.ready.push((*l, a, b));
            }
        }
        for i in 0..self.lists.len() {
            let Some(l) = &self.lists[i] else { continue };
            let Some(s) = self.window_of(l.node).map(|w| w.scale) else { continue };
            let ready = l.ready(self.n(l.node).st.pad[l.axis()], s);
            if ready != l.told {
                commit.ready.push((self.n(l.node).layer.as_ref().unwrap().0, ready.0, ready.1));
                self.lists[i].as_mut().unwrap().told = ready;
            }
        }
    }
}

/// How many shapes and glyphs of a scrolling area go into one layer.
const CHUNK: usize = 400;

fn fingerprint(c: &Content) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytemuck::cast_slice(&c.shapes));
    h.write(bytemuck::cast_slice(&c.glyphs));
    h.write(bytemuck::cast_slice(&c.sprites));
    h.write(bytemuck::cast_slice(&c.quads));
    for r in &c.runs {
        let (kind, id) = match r.kind {
            RunKind::Shapes => (0, 0),
            RunKind::Glyphs => (1, 0),
            RunKind::Sprites(t) => (2, t.0),
            RunKind::Shader(s) => (3, s.0),
        };
        [kind, id, r.start, r.count].into_iter().for_each(|v| h.write_u32(v));
    }
    h.write_u8(c.changing as u8);
    h.finish() | 1
}

impl Node {
    /// Where it is in its layer. A layer starts at its own corner.
    fn place(&self, parent: Rect, top: bool) -> Rect {
        let r = self.rect;
        if top { Rect { x: 0.0, y: 0.0, ..r } } else { Rect { x: parent.x + r.x, y: parent.y + r.y, ..r } }
    }
}

/// The smallest one with both in it.
fn both(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

fn touch(a: &Rect, b: &Rect) -> bool {
    a.x + a.w > b.x + 0.5 && b.x + b.w > a.x + 0.5 && a.y + a.h > b.y + 0.5 && b.y + b.h > a.y + 0.5
}
fn pixels(r: Rect, s: f32) -> batch::Area {
    [(r.x * s).round(), (r.y * s).round(), ((r.x + r.w) * s).round(), ((r.y + r.h) * s).round()]
}

/// Shapes, then glyphs, and nothing else: new values can then never need other runs.
fn plain(runs: &[Run]) -> bool {
    matches!(runs, [] | [_]) || matches!(runs, [a, b] if a.kind == RunKind::Shapes && b.kind == RunKind::Glyphs)
}

/// Room for a shape that is not visible now.
fn nothing(x: f32, y: f32) -> Shape {
    Shape { rect: [x, y, 0.0, 0.0], ..Default::default() }
}
fn no_glyph(x: f32, y: f32) -> Glyph {
    Glyph { pos: [x, y], atlas: [0, 0], color: 0, flags: 0 }
}
