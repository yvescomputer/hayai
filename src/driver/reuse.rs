//! What a layer and everything in it put into the last frame is taken over as it is, as long as nothing in there
//! changed and it is still in the same place. So a frame costs what moves, not what there is.
//!
//! Whoever changes a layer says so with `changed`. That marks the way up to the root: `News::Own` where a layer has to
//! be looked at again, `News::Inside` on those around it, which know which of their children it was.

use super::{Driver, Place, join};
use crate::{render::{Draw, Frame}, scene::LayerId};

pub(super) const NOBODY: LayerId = LayerId(u32::MAX);

#[derive(Clone, Copy, PartialEq, PartialOrd, Default)]
pub(super) enum News {
    #[default]
    No,
    /// Only in some of the children.
    Inside,
    Own,
}

/// Positions in a frame's lists, or how much of each: layers, runs, draws, shapes, system items.
pub(super) type Marks = [u32; 5];

fn end(f: &Frame) -> Marks {
    [f.layers.len(), f.runs.len(), f.draws.len(), f.shapes.len(), f.system.len()].map(|n| n as u32)
}
fn plus(a: Marks, b: Marks) -> Marks {
    std::array::from_fn(|i| a[i].wrapping_add(b[i]))
}
fn minus(a: Marks, b: Marks) -> Marks {
    std::array::from_fn(|i| a[i].wrapping_sub(b[i]))
}

/// A layer's part of the last frame it was in.
#[derive(Clone, Default)]
pub(super) struct Part {
    pub news: News,
    /// Known to the layer around it as one with news.
    listed: bool,
    pub parent: Option<LayerId>,
    /// Children with news.
    kids: Vec<LayerId>,
    /// The frame in which this part was last noted, and the one in which all children were visited.
    pub seen: u64,
    pub made: u64,
    /// Whose part it is in, which child of it this is, where it starts in there and how long it is.
    of: Option<LayerId>,
    nth: u32,
    from: Marks,
    len: Marks,
    touched: [f32; 4],
    live: bool,
    group: bool,
    /// Where the children were placed.
    inner: Option<Box<Place>>,
}

impl Part {
    /// What the children put into the frame was taken out again.
    pub fn forget_kids(&mut self) {
        self.made = u64::MAX;
    }
}

/// What is the same for all layers of a frame: size of the window, seconds since the start, pixels per unit.
#[derive(Clone, Copy)]
pub(super) struct View {
    pub vp: [f32; 2],
    pub time: f64,
    pub scale: f32,
}

/// What a layer needs to know about the one around it.
#[derive(Clone, Copy)]
pub(super) struct Around {
    pub id: LayerId,
    pub nth: u32,
    /// Where its part starts in the new frame.
    pub start: Marks,
    /// And in the last one, if children can be where they were in there.
    pub was: Option<Marks>,
    /// Only what was noted since then counts.
    pub since: u64,
}

impl Driver {
    /// The layer looks different from now on, or is somewhere else.
    pub(super) fn changed(&mut self, id: LayerId) {
        let Some(l) = self.layer_mut(id) else { return };
        l.part.news = News::Own;
        let mut child = id;
        while let Some(l) = self.layer_mut(child) {
            if std::mem::replace(&mut l.part.listed, true) {
                return;
            }
            let Some(p) = l.part.parent else { return };
            let Some(around) = self.layer_mut(p) else { return };
            around.part.kids.push(child);
            if around.part.news == News::No {
                around.part.news = News::Inside;
            }
            child = p;
        }
    }

    /// Everything has to be looked at again.
    pub(super) fn all_changed(&mut self) {
        self.windows.iter_mut().for_each(|w| w.known = false);
    }

    /// Whether the layer was part of the last frame of its window.
    pub(super) fn shown(&self, mut id: LayerId) -> bool {
        loop {
            let Some(l) = self.layer(id) else { return false };
            let p = l.part.parent.and_then(|p| self.layer(p));
            let Some(p) = p else { return self.windows.iter().any(|w| w.id == l.props.window && w.made == l.part.seen) };
            // In a group of which nothing was visible nobody knows.
            if p.part.made != u64::MAX && l.part.seen < p.part.made {
                return false;
            }
            id = l.part.parent.unwrap();
        }
    }

    /// The root of a window. `known`: the last frame was of this window and nothing about the window changed since.
    pub(super) fn collect_root(&mut self, id: LayerId, place: Place, f: &mut Frame, view: View, known: bool) {
        let around = Around { id: NOBODY, nth: 0, start: [0; 5], was: known.then_some([0; 5]), since: self.drawing - 1 };
        self.collect(id, around, place, f, view);
    }

    /// Lists what to draw of a layer and everything in it, back to front.
    pub(super) fn collect(&mut self, id: LayerId, around: Around, place: Place, f: &mut Frame, view: View) {
        let start = end(f);
        let now = self.drawing;
        let Some(l) = self.layer_mut(id) else { return };
        let p = &mut l.part;
        let was = around.was.filter(|_| p.of == Some(around.id) && p.seen >= around.since).map(|w| plus(w, p.from));
        if let Some(at) = was {
            let (len, touched, live) = (p.len, p.touched, p.live);
            if p.news == News::No {
                (p.from, p.nth, p.seen) = (minus(start, around.start), around.nth, now);
                self.copy(f, at, plus(at, len));
                self.touched = join(self.touched, touched);
                self.live |= live;
                return;
            }
            if p.news == News::Inside && !p.group && !live && self.groups == 0 && self.splice(id, at, start, around, f, view) {
                return;
            }
        }
        let p = &mut self.layer_mut(id).unwrap().part;
        (p.news, p.listed, p.seen) = (News::No, false, now);
        let since = std::mem::replace(&mut p.made, now);
        if !p.kids.is_empty() {
            let mut kids = std::mem::take(&mut p.kids);
            for k in kids.drain(..) {
                if let Some(k) = self.layer_mut(k) {
                    k.part.listed = false;
                }
            }
            self.layer_mut(id).unwrap().part.kids = kids;
        }
        let outer = (std::mem::replace(&mut self.touched, super::NOTHING), std::mem::take(&mut self.live));
        let group = self.look(id, Around { id, nth: 0, start, was, since }, place, f, view);
        let (touched, live) = (self.touched, self.live);
        (self.touched, self.live) = (join(outer.0, touched), outer.1 || live);
        let len = minus(end(f), start);
        let p = &mut self.layer_mut(id).unwrap().part;
        (p.of, p.nth, p.from, p.len) = (Some(around.id), around.nth, minus(start, around.start), len);
        (p.touched, p.live, p.group) = (touched, live, group);
    }

    /// Remembers where the children of a layer go. Returns whether that is where they were.
    pub(super) fn same_inside(&mut self, id: LayerId, inner: Place) -> bool {
        let p = &mut self.layer_mut(id).unwrap().part;
        if p.inner.as_deref() == Some(&inner) {
            return true;
        }
        match &mut p.inner {
            Some(i) => **i = inner,
            None => p.inner = Some(Box::new(inner)),
        }
        false
    }

    /// Takes over a part except for the children with news. False if that is not possible; nothing happened then.
    fn splice(&mut self, id: LayerId, at: Marks, start: Marks, around: Around, f: &mut Frame, view: View) -> bool {
        let l = self.layer_mut(id).unwrap();
        let p = &mut l.part;
        if p.kids.len() * 2 > l.children.len() {
            return false; // simply going through all of them costs less
        }
        let (since, len, touched) = (p.made, p.len, p.touched);
        let Some(inner) = p.inner.as_deref().copied() else { return false };
        let mut kids = std::mem::take(&mut p.kids);
        let fine = kids.iter().all(|k| self.layer(*k).is_some_and(|l| l.part.of == Some(id) && l.part.seen >= since && !l.moves.flies()));
        if !fine {
            self.layer_mut(id).unwrap().part.kids = kids;
            return false;
        }
        kids.sort_unstable_by_key(|k| self.layer(*k).unwrap().part.nth);
        kids.dedup();
        let outer = std::mem::replace(&mut self.touched, touched);
        let mut from = at;
        // From which child on others start further along than before, and by how much.
        let mut shifts: Vec<(u32, Marks)> = vec![];
        for &k in &kids {
            let p = &mut self.layer_mut(k).unwrap().part;
            p.listed = false;
            let (nth, first, had) = (p.nth, p.from, p.len);
            self.copy(f, from, plus(at, first));
            self.collect(k, Around { id, nth, start, was: Some(at), since }, inner, f, view);
            let p = &self.layer(k).unwrap().part;
            let shift = minus(plus(p.from, p.len), plus(first, had));
            if shift != shifts.last().map_or([0; 5], |s| s.1) {
                shifts.push((nth, shift));
            }
            from = plus(at, plus(first, had));
        }
        self.copy(f, from, plus(at, len));
        if !shifts.is_empty() {
            let all = std::mem::take(&mut self.layer_mut(id).unwrap().children);
            let now = self.drawing;
            for &k in &all {
                let Some(l) = self.layer_mut(k).filter(|l| l.part.of == Some(id) && l.part.seen >= since && l.part.seen != now) else { continue };
                if let Some(s) = shifts.iter().rev().find(|s| s.0 < l.part.nth) {
                    l.part.from = plus(l.part.from, s.1);
                }
            }
            self.layer_mut(id).unwrap().children = all;
        }
        kids.clear();
        let (touched, len) = (std::mem::replace(&mut self.touched, outer), minus(end(f), start));
        self.touched = join(self.touched, touched);
        let now = self.drawing;
        let p = &mut self.layer_mut(id).unwrap().part;
        (p.kids, p.news, p.seen, p.nth) = (kids, News::No, now, around.nth);
        (p.from, p.len, p.touched) = (minus(start, around.start), len, touched);
        true
    }

    /// Whether the frame is the same up to here. Only looks at what was not copied from the last one.
    fn same_until(&self, f: &Frame, to: Marks) -> bool {
        let Some(from) = self.same else { return false };
        fn eq<T: PartialEq>(a: &[T], b: &[T], from: u32, to: u32) -> bool {
            let r = from as usize..to as usize;
            b.get(r.clone()).is_some_and(|b| a[r] == *b)
        }
        fn bytes<T: bytemuck::Pod>(a: &[T], b: &[T], from: u32, to: u32) -> bool {
            let r = from as usize..to as usize;
            b.get(r.clone()).is_some_and(|b| bytemuck::cast_slice::<T, u8>(&a[r]) == bytemuck::cast_slice::<T, u8>(b))
        }
        let l = &self.last;
        bytes(&f.layers, &l.layers, from[0], to[0]) && eq(&f.runs, &l.runs, from[1], to[1]) && eq(&f.draws, &l.draws, from[2], to[2])
            && bytes(&f.shapes, &l.shapes, from[3], to[3])
    }

    /// Whether the finished frame would show nothing new. What the system draws is not compared, so it counts as new.
    pub(super) fn same_as_last(&self, f: &Frame) -> bool {
        end(f) == end(&self.last) && f.system.is_empty() && self.same_until(f, end(f))
    }

    /// Copies a piece of the last frame to the end of the new one.
    fn copy(&mut self, f: &mut Frame, from: Marks, to: Marks) {
        let new = end(f);
        self.same = Some(to).filter(|_| from == new && self.same_until(f, new));
        let last = &self.last;
        let r = |i: usize| from[i] as usize..to[i] as usize;
        f.layers.extend_from_slice(&last.layers[r(0)]);
        f.runs.extend_from_slice(&last.runs[r(1)]);
        f.draws.extend_from_slice(&last.draws[r(2)]);
        f.shapes.extend_from_slice(&last.shapes[r(3)]);
        f.system.extend_from_slice(&last.system[r(4)]);
        let by = minus(new, from);
        if by[2] != 0 {
            f.system[new[4] as usize..].iter_mut().for_each(|s| s.at = s.at.wrapping_add(by[2]));
        }
        if (by[0], by[1], by[3]) == (0, 0, 0) {
            return;
        }
        let Frame { draws, runs, .. } = f;
        for d in &mut draws[new[2] as usize..] {
            let Draw::Runs { content, first, count, layer, .. } = d else { continue };
            (*first, *layer) = (first.wrapping_add(by[1]), layer.wrapping_add(by[0]));
            if content.is_none() {
                runs[*first as usize..(*first + *count) as usize].iter_mut().for_each(|r| r.start = r.start.wrapping_add(by[3]));
            }
        }
    }
}

#[cfg(test)]
impl Driver {
    /// Every frame of every test: the same as if nothing had been taken over?
    pub(super) fn compare(&mut self, f: &Frame, as_last: bool, mut everything: impl FnMut(&mut Driver, &mut Frame, bool)) {
        if as_last && let Err(e) = same(f, &self.last) {
            panic!("not the same as the last frame, {e}");
        }
        let parts = |d: &Driver| d.layers.iter().map(|l| l.as_ref().map(|l| l.part.clone())).collect::<Vec<_>>();
        let (noted, live, touched, awake) = (parts(self), self.live, self.touched, self.awake.len());
        let mut fresh = Frame { clear: f.clear, time: f.time, ..Default::default() };
        everything(self, &mut fresh, false);
        if let Err(e) = same(f, &fresh) {
            panic!("a reused frame differs, {e}");
        }
        assert_eq!((live, self.awake.len()), (self.live, awake));
        for (l, p) in self.layers.iter_mut().zip(noted) {
            if let (Some(l), Some(p)) = (l, p) {
                l.part = p;
            }
        }
        self.touched = touched;
    }
}

#[cfg(test)]
fn same(a: &Frame, b: &Frame) -> Result<(), String> {
    let list = |f: &Frame| -> Vec<String> {
        f.draws.iter().flat_map(|d| match d {
            Draw::Runs { content, first, count, layer, scissor, box_ } => {
                let runs = &f.runs[*first as usize..(*first + *count) as usize];
                let own = |r: &crate::scene::Run| if content.is_none() { format!("{:?}", &f.shapes[r.start as usize..(r.start + r.count) as usize]) } else { format!("{r:?}") };
                vec![format!("{content:?} {:?} {scissor:?} {box_:?} {:?}", f.layers[*layer as usize], runs.iter().map(own).collect::<Vec<_>>())]
            }
            d => vec![format!("{d:?}")],
        }).collect()
    };
    let (a, b) = (list(a), list(b));
    match (0..a.len().max(b.len())).find(|i| a.get(*i) != b.get(*i)) {
        Some(i) => Err(format!("draw {i} of {} and {}:\n  {:?}\n  {:?}", a.len(), b.len(), a.get(i), b.get(i))),
        None => Ok(()),
    }
}
