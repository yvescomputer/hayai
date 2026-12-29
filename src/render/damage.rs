//! Which part of a picture differs from the one before. Only that is drawn again, so a blinking cursor costs a cursor
//! and not a window.

use super::{ContentId, Draw, Frame, LayerData, Scissor, empty, touch};
use crate::scene::Run;
use bytemuck::{bytes_of, cast_slice};

/// x0 y0 x1 y1.
pub type Area = [f32; 4];
pub const NOTHING: Area = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

/// Of content, whatever its size.
pub const WHOLE: Area = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];

pub fn join(a: Area, b: Area) -> Area {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}
fn inside(a: Area, s: Scissor) -> Area {
    let a = [a[0].max(s[0] as f32), a[1].max(s[1] as f32), a[2].min(s[2] as f32), a[3].min(s[3] as f32)];
    if a[0] < a[2] && a[1] < a[3] { a } else { NOTHING }
}

/// One pixel more, since edges are soft.
fn wider(b: Area) -> Area {
    [b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0]
}

/// The box around `b` of a layer's content once it is on screen.
pub fn on_screen(l: &LayerData, b: Area) -> Area {
    let at = |x: f32, y: f32| [l.m[0] * x + l.m[2] * y + l.t[0], l.m[1] * x + l.m[3] * y + l.t[1]];
    [at(b[0], b[1]), at(b[2], b[1]), at(b[0], b[3]), at(b[2], b[3])].iter().fold(NOTHING, |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// Where a draw can leave pixels.
pub fn reach(d: &Draw) -> Area {
    match d {
        Draw::Runs { box_, scissor, .. } => inside(wider(*box_), *scissor),
        Draw::Glass { glass, scissor, .. } => inside(glass.covers(), *scissor),
        Draw::BeginGroup { bounds, .. } => inside(bounds.map(|v| v as f32), *bounds),
        Draw::EndGroup(g) => inside(g.bounds.map(|v| v as f32), g.bounds),
    }
}

/// Of the frame's own shapes.
fn shapes<'a>(f: &'a Frame, r: &Run) -> &'a [u8] {
    cast_slice(&f.shapes[r.start as usize..][..r.count as usize])
}

/// Whether two draws put the same on what is below them, as long as content did not change in place.
fn same((f, a): (&Frame, &Draw), (g, b): (&Frame, &Draw)) -> bool {
    match (a, b) {
        (Draw::Runs { content, first, count, layer, scissor, box_ }, Draw::Runs { content: c, first: i, count: n, layer: l, scissor: s, box_: r }) => {
            // The box of stored content grows with what is patched into it. That is in `news`.
            if (content, count, scissor) != (c, n, s) || (c.is_none() && box_ != r) || bytes_of(&f.layers[*layer as usize]) != bytes_of(&g.layers[*l as usize]) {
                return false;
            }
            let runs = f.runs[*first as usize..][..*count as usize].iter().zip(&g.runs[*i as usize..][..*n as usize]);
            runs.into_iter().all(|(a, b)| {
                let alike = if c.is_some() { a.start == b.start } else { shapes(f, a) == shapes(g, b) };
                a.kind == b.kind && a.count == b.count && alike
            })
        }
        (Draw::Glass { glass, blur, scissor, .. }, Draw::Glass { glass: g, blur: b, scissor: s, .. }) => (blur, scissor) == (b, s) && bytes_of(glass) == bytes_of(g),
        (Draw::BeginGroup { bounds, isolated }, Draw::BeginGroup { bounds: b, isolated: i }) => (bounds, isolated) == (b, i),
        (Draw::EndGroup(a), Draw::EndGroup(b)) => a == b,
        _ => false,
    }
}

/// The box around everything that is not as it was. None: all of it. `news`: where content of the same name shows
/// something else than last time, in its own coordinates.
pub fn changed(old: &Frame, new: &Frame, news: impl Fn(Option<ContentId>, &[Run]) -> Option<Area>) -> Option<Area> {
    if old.clear != new.clear {
        return None;
    }
    let (mut a, mut b) = (&old.draws[..], &new.draws[..]);
    let same = |(x, y): &(&Draw, &Draw)| same((old, x), (new, y));
    let mut area = NOTHING;
    if a.len() == b.len() {
        for (x, y) in a.iter().zip(b).filter(|d| !same(d)) {
            area = join(area, join(reach(x), reach(y)));
        }
    } else {
        // Something came or went. What is before and after that stayed in its order.
        let start = a.iter().zip(b).take_while(same).count();
        (a, b) = (&a[start..], &b[start..]);
        let end = a.iter().rev().zip(b.iter().rev()).take_while(same).count();
        area = a[..a.len() - end].iter().chain(&b[..b.len() - end]).map(reach).fold(area, join);
    }
    for d in &new.draws {
        let Draw::Runs { content, first, count, layer, scissor, .. } = d else { continue };
        match news(*content, &new.runs[*first as usize..][..*count as usize]) {
            Some(WHOLE) => {
                // The name may have been that of another content, elsewhere.
                let before = old.draws.iter().filter(|o| matches!(o, Draw::Runs { content: c, .. } if c.is_some() && c == content));
                area = before.map(reach).fold(join(area, reach(d)), join);
            }
            Some(n) if n != NOTHING => area = join(area, inside(wider(on_screen(&new.layers[*layer as usize], n)), *scissor)),
            _ => {}
        }
    }
    Some(area)
}

/// `area` in whole pixels, and with all that anything in it depends on: glass and blurs look at what is around them, and
/// have to find it as it was below them.
pub fn grown(mut area: Area, f: &Frame, window: Scissor) -> Scissor {
    area = inside(area, window);
    if area == NOTHING {
        // Even the one pixel needed to present may be behind glass.
        area = [window[0], window[1], window[0] + 1, window[1] + 1].map(|v| v as f32);
    }
    loop {
        let before = area;
        for d in &f.draws {
            let needs = match d {
                Draw::Glass { glass, blur, scissor, .. } if glass.is_seen(*scissor) => glass.behind(*blur, window),
                Draw::EndGroup(g) if g.blur > 0.0 && !empty(g.bounds) => inside(g.bounds.map(|v| v as f32), window),
                _ => continue,
            };
            if touch(&needs, &area) {
                area = join(area, needs);
            }
        }
        if area == before {
            break;
        }
    }
    [area[0].floor() as i32, area[1].floor() as i32, area[2].ceil() as i32, area[3].ceil() as i32]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::*, scene::*};
    use bytemuck::Zeroable;

    const ALL: Scissor = [0, 0, 1000, 1000];
    /// A box of 10 pixels at each of these places.
    fn boxes(at: &[f32]) -> Frame {
        let mut f = Frame::default();
        for (i, &x) in at.iter().enumerate() {
            f.shapes.push(Shape { rect: [x, x, 10.0, 10.0], ..Default::default() });
            f.runs.push(Run { kind: RunKind::Shapes, start: i as u32, count: 1 });
            f.layers.push(LayerData { m: [1.0, 0.0, 0.0, 1.0], t: [0.0; 2], opacity: 1.0, lcd: 0.0, clip: Clip::NONE });
            f.draws.push(Draw::Runs { content: None, first: i as u32, count: 1, layer: i as u32, scissor: ALL, box_: [x, x, x + 10.0, x + 10.0] });
        }
        f
    }
    fn glass(x: f32) -> Draw {
        Draw::Glass { glass: Glass { rect: [x, x, 50.0, 50.0], opacity: 1.0, ..Zeroable::zeroed() }, blur: 10.0, scissor: ALL, layer: LayerId(0) }
    }
    fn between(a: &Frame, b: &Frame) -> Option<Area> {
        changed(a, b, |_, _| None)
    }

    #[test]
    fn only_what_differs_is_drawn_again() {
        let f = boxes(&[100.0, 300.0, 500.0]);
        assert_eq!(between(&f, &f), Some(NOTHING));
        assert_eq!(between(&f, &boxes(&[100.0, 320.0, 500.0])), Some([299.0, 299.0, 331.0, 331.0]));
        // Gone, and back again: the others have new numbers but look the same.
        assert_eq!(between(&f, &boxes(&[100.0, 500.0])), Some([299.0, 299.0, 311.0, 311.0]));
        assert_eq!(between(&boxes(&[100.0, 500.0]), &f), Some([299.0, 299.0, 311.0, 311.0]));
        assert_eq!(between(&f, &Frame { clear: [1.0; 4], ..f.clone() }), None);
        assert_eq!(changed(&f, &f, |_, r| (r[0].start == 2).then_some(WHOLE)), Some([499.0, 499.0, 511.0, 511.0]));
        assert_eq!(changed(&f, &f, |_, r| (r[0].start == 2).then_some([502.0, 503.0, 504.0, 505.0])), Some([501.0, 502.0, 505.0, 506.0]));
    }

    #[test]
    fn what_glass_shows_is_drawn_with_it() {
        let mut f = boxes(&[100.0]);
        f.draws.extend([glass(300.0), glass(400.0)]);
        // Far away from both.
        assert_eq!(grown([100.0, 100.0, 110.0, 110.0], &f, ALL), [100, 100, 110, 110]);
        // Behind the first, which is behind the second.
        assert_eq!(grown([290.0, 290.0, 295.0, 295.0], &f, ALL), [270, 270, 480, 480]);
        assert_eq!(grown(NOTHING, &f, ALL), [0, 0, 1, 1]);
        f.draws.push(glass(0.0));
        assert_eq!(grown(NOTHING, &f, ALL), [0, 0, 80, 80]);
        assert_eq!(grown([-50.0, 990.0, 20.0, 1200.0], &f, ALL), [0, 990, 20, 1000]);
    }
}
