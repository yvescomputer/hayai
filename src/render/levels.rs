//! Splits a frame around things the system draws itself (real glass, real controls), so it ends up
//! as few stacked pictures as possible: level 0, then system items, then level 1, and so on.
//!
//! Something moves to a higher level only if it covers something there. Two glass bars that do not
//! touch share one level, however far apart they are in paint order.

use super::{Draw, Frame, touch};
use std::ops::Range;

type Area = [f32; 4]; // x0 y0 x1 y1

#[derive(Default, Debug)]
pub struct Level {
    /// What to draw, in order.
    pub draws: Vec<Range<usize>>,
    /// Indices into `Frame::system`: shown right below this level's own picture.
    pub items: Vec<usize>,
    /// Around everything in `draws`. Empty (x0 > x1) if there is nothing.
    pub area: Area,
    taken: Vec<Area>,
}

const NOWHERE: Area = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

impl Level {
    fn new() -> Level {
        Level { area: NOWHERE, ..Default::default() }
    }
    fn covers(&self, b: &Area) -> bool {
        touch(&self.area, b) && self.taken.iter().any(|t| touch(t, b))
    }
    /// Every box something is drawn in.
    pub fn taken(&self) -> impl Iterator<Item = Area> + '_ {
        self.taken.iter().copied()
    }
    fn draw(&mut self, r: Range<usize>, b: Area) {
        let a = self.area;
        self.area = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        self.taken.push(b);
        match self.draws.last_mut() {
            Some(l) if l.end == r.start => l.end = r.end,
            _ => self.draws.push(r),
        }
    }
}

pub fn split(f: &Frame) -> Vec<Level> {
    let mut levels = vec![Level::new()];
    let mut items = f.system.iter().enumerate().peekable();
    let mut i = 0;
    while i <= f.draws.len() {
        let mut replaced = false;
        while let Some((n, s)) = items.next_if(|(_, s)| s.at as usize <= i) {
            // As low as possible, but above every picture it covers.
            let mut to = levels.len();
            // Controls lie above the glass of their level, so glass over a control needs the next one.
            let control = |l: &Level| s.replaces_glass() && l.items.iter().map(|i| &f.system[*i]).any(|i| !i.replaces_glass() && touch(&i.rect, &s.rect));
            while to > 1 && !levels[to - 1].covers(&s.rect) && !control(&levels[to - 1]) {
                to -= 1;
            }
            if to == levels.len() {
                levels.push(Level::new());
            }
            levels[to].items.push(n);
            if let Some(Draw::Glass { glass, .. }) = f.draws.get(i).filter(|_| s.replaces_glass()) {
                replaced = true;
                if glass.shadow_color >> 24 != 0 {
                    // The system draws the glass; its shadow is ours and falls on what is below.
                    let (r, sh) = (s.rect, glass.shadow);
                    let e = crate::scene::shadow_reach(&sh);
                    levels[to - 1].draw(i..i + 1, [r[0] + sh[0] - e, r[1] + sh[1] - e, r[2] + sh[0] + e, r[3] + sh[1] + e]);
                }
            }
        }
        if i == f.draws.len() {
            break;
        }
        let from = i;
        i += 1;
        if replaced {
            continue;
        }
        let b = match &f.draws[from] {
            Draw::BeginGroup { bounds, .. } => {
                let mut depth = 1;
                while depth > 0 && i < f.draws.len() {
                    depth += match f.draws[i] {
                        Draw::BeginGroup { .. } => 1,
                        Draw::EndGroup { .. } => -1,
                        _ => 0,
                    };
                    i += 1;
                }
                Some(bounds.map(|v| v as f32))
            }
            Draw::Glass { glass, scissor, .. } => cut(glass.covers(), *scissor),
            Draw::Runs { box_, scissor, .. } => cut(*box_, *scissor),
            Draw::EndGroup(_) => None,
        };
        let Some(b) = b else { continue };
        let mut to = levels.len() - 1;
        while to > 0 && !levels[to].covers(&b) && !levels[to].items.iter().any(|n| touch(&f.system[*n].rect, &b)) {
            to -= 1;
        }
        levels[to].draw(from..i, b);
    }
    levels
}

/// The part of `b` inside `s`, if any.
pub fn cut(b: Area, s: super::Scissor) -> Option<Area> {
    let s = s.map(|v| v as f32);
    let r = [b[0].max(s[0]), b[1].max(s[1]), b[2].min(s[2]), b[3].min(s[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::{Glass, SystemItem},
        scene::{LayerId, NativeGlass, System},
    };

    const ALL: super::super::Scissor = [0, 0, 1000, 1000];

    /// Content is told apart by its number of runs, which picks its box here.
    fn frame(parts: &[(char, Area)]) -> Frame {
        let mut f = Frame::default();
        for (kind, b) in parts {
            if *kind != 'c' {
                f.system.push(SystemItem {
                    at: f.draws.len() as u32, layer: LayerId(0), kind: if *kind == 'g' { System::Glass(NativeGlass::default()) } else { System::View(1) },
                    rect: *b, radius: 0.0, opacity: 1.0, scissor: ALL, dark: None,
                });
            }
            match kind {
                'g' => f.draws.push(Draw::Glass {
                    glass: Glass { rect: [b[0], b[1], b[2] - b[0], b[3] - b[1]], ..bytemuck::Zeroable::zeroed() }, blur: 1.0, scissor: ALL, layer: LayerId(0),
                }),
                'c' => f.draws.push(Draw::Runs { content: None, first: 0, count: 1, layer: 0, scissor: ALL, box_: *b }),
                _ => {}
            }
        }
        f
    }
    fn levels(parts: &[(char, Area)]) -> Vec<(Vec<usize>, Vec<usize>)> {
        let f = frame(parts);
        let l = split(&f);
        l.into_iter().map(|l| (l.draws.into_iter().flatten().collect(), l.items)).collect()
    }

    const PAGE: Area = [0.0, 0.0, 1000.0, 1000.0];
    const TOP: Area = [0.0, 0.0, 1000.0, 50.0];
    const END: Area = [0.0, 950.0, 1000.0, 1000.0];

    #[test]
    fn separate_glass_shares_one_level() {
        // page, bar, its text, another bar, its text
        let l = levels(&[('c', PAGE), ('g', TOP), ('c', TOP), ('g', END), ('c', END)]);
        assert_eq!(l, vec![(vec![0], vec![]), (vec![2, 4], vec![0, 1])]);
    }

    #[test]
    fn glass_over_covered_text_gets_its_own_level() {
        let l = levels(&[('c', PAGE), ('g', TOP), ('c', TOP), ('g', [0.0, 25.0, 100.0, 90.0]), ('c', [0.0, 30.0, 90.0, 80.0])]);
        assert_eq!(l, vec![(vec![0], vec![]), (vec![2], vec![0]), (vec![4], vec![1])]);
    }

    #[test]
    fn content_sinks_to_the_lowest_level_it_can() {
        let l = levels(&[('c', PAGE), ('g', TOP), ('c', END), ('v', END), ('c', TOP)]);
        assert_eq!(l, vec![(vec![0, 2], vec![]), (vec![3], vec![0, 1])]);
    }

    #[test]
    fn glass_over_a_control_lies_above_it() {
        assert_eq!(levels(&[('v', TOP), ('g', TOP)]).len(), 3);
        assert_eq!(levels(&[('g', TOP), ('v', TOP)]).len(), 2);
    }

    #[test]
    fn a_system_view_at_the_very_end_is_kept() {
        let l = levels(&[('c', PAGE), ('v', TOP)]);
        assert_eq!(l, vec![(vec![0], vec![]), (vec![], vec![0])]);
    }

    #[test]
    fn the_shadow_stays_below_the_glass() {
        let mut f = frame(&[('c', PAGE), ('g', TOP), ('c', TOP)]);
        let Draw::Glass { glass, .. } = &mut f.draws[1] else { unreachable!() };
        glass.shadow_color = 0xFF00_0000;
        let l = split(&f);
        assert_eq!((l[0].draws.clone(), l[1].draws.clone()), (vec![0..2], vec![2..3]));
    }
}
