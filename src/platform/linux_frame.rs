//! Windows that draw their own frame: where their edges are, and what a press in their title bar does.

use crate::scene::{Edge, WindowId, Zone};
use std::time::Instant;

/// Whether a press here moves the window. The parts painted last are on top.
pub fn drags(zones: &[(Zone, [f32; 4])], x: f32, y: f32) -> bool {
    zones.iter().rev().find(|z| x >= z.1[0] && y >= z.1[1] && x < z.1[2] && y < z.1[3]).is_some_and(|z| z.0 == Zone::Drag)
}

/// `inside`: how far the edge reaches into the window. Outside it reaches as far as the window gets input.
pub fn edge(x: f32, y: f32, w: f32, h: f32, inside: f32, tiled: [bool; 4]) -> Option<Edge> {
    const CORNER: f32 = 14.0;
    let (top, right) = (y < inside && !tiled[0], x >= w - inside && !tiled[1]);
    let (bottom, left) = (y >= h - inside && !tiled[2], x < inside && !tiled[3]);
    if !(top || right || bottom || left) {
        return None;
    }
    let (near_top, near_right) = (y < CORNER && !tiled[0], x >= w - CORNER && !tiled[1]);
    let (near_bottom, near_left) = (y >= h - CORNER && !tiled[2], x < CORNER && !tiled[3]);
    Some(match (near_top, near_right, near_bottom, near_left) {
        (true, _, _, true) => Edge::TopLeft,
        (true, true, ..) => Edge::TopRight,
        (_, _, true, true) => Edge::BottomLeft,
        (_, true, true, _) => Edge::BottomRight,
        _ if top => Edge::Top,
        _ if right => Edge::Right,
        _ if bottom => Edge::Bottom,
        _ => Edge::Left,
    })
}

/// A press in a title bar the app draws: a second one maximises, and moving the pointer moves the window.
#[derive(Default)]
pub(super) struct TitleBar {
    pressed: Option<(WindowId, f32, f32)>,
    last: Option<(WindowId, Instant)>,
}
impl TitleBar {
    /// A press at a place. Returns true if it is the second one in a short time.
    pub fn press(&mut self, id: WindowId, x: f32, y: f32) -> bool {
        let again = self.last.take().is_some_and(|(w, t)| w == id && t.elapsed().as_millis() < 400);
        if !again {
            *self = TitleBar { pressed: Some((id, x, y)), last: Some((id, Instant::now())) };
        }
        again
    }
    /// The pointer moves. None: not with the title bar in its hand. Otherwise the window that is to follow it, once it
    /// has gone far enough.
    pub fn drag(&mut self, x: f32, y: f32) -> Option<Option<WindowId>> {
        let (id, px, py) = self.pressed?;
        let far = (x - px).hypot(y - py) > 3.0;
        if far {
            *self = TitleBar::default();
        }
        Some(far.then_some(id))
    }
    /// Returns whether it had been pressed.
    pub fn release(&mut self) -> bool {
        self.pressed.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_and_corners() {
        let e = |x, y| edge(x, y, 400.0, 300.0, 5.0, [false; 4]);
        assert_eq!((e(200.0, 150.0), e(200.0, 2.0), e(2.0, 150.0)), (None, Some(Edge::Top), Some(Edge::Left)));
        assert_eq!((e(3.0, 10.0), e(390.0, 298.0), e(398.0, 2.0)), (Some(Edge::TopLeft), Some(Edge::BottomRight), Some(Edge::TopRight)));
        // Not where the window touches something.
        assert_eq!(edge(200.0, 2.0, 400.0, 300.0, 5.0, [true, false, false, false]), None);
        assert_eq!(edge(2.0, 2.0, 400.0, 300.0, 5.0, [true, false, false, false]), Some(Edge::Left));
    }
}
