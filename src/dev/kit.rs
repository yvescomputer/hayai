//! Looks and small parts the tools share.

use crate::{base::*, reactive::{Scope, scope}, scene::{Cursor, WindowId}, ui::*};

pub const INK: Color = rgb(0xF2F3F7);
pub const DIM: Color = rgb(0xA3A8B5);
pub const FAINT: Color = rgb(0x6E7482);
pub const LINE: Color = rgb(0xFFFFFF).a(0.08);
pub const HOVER: Color = rgb(0xFFFFFF).a(0.07);
pub const ACCENT: Color = rgb(0x86A5FF);
pub const RED: Color = rgb(0xFF7A85);
pub const GREEN: Color = rgb(0x5BD6A2);
pub const AMBER: Color = rgb(0xF5BE62);
pub const PINK: Color = rgb(0xF08BD0);

pub fn glass() -> Material {
    Material { blur: 28.0, tint: rgb(0x15161B).a(0.86), saturation: 1.4, refraction: 5.0, rim: 0.12 }
}

/// Dark, rounded and floating: what every tool sits in.
pub fn sheet() -> El {
    col().radius(18.0).smooth(0.6).material(glass()).shadow(rgb(0x000000).a(0.45), 14.0, 44.0)
}

/// Something the tools put above the app. Goes away with everything it owns when dropped.
pub struct Panel {
    pub el: El,
    _scope: Scope,
}
impl Drop for Panel {
    fn drop(&mut self) {
        let el = self.el.0;
        let gone = ui(|u| {
            let over = u.n(el).parent;
            if over != NONE {
                u.nodes[over as usize].children.retain(|c| *c != el);
                u.mark_inside(over);
            }
            u.remove(el)
        });
        drop(gone);
    }
}

/// Shows what `build` returns over the whole window. The pointer goes through where it is empty.
pub fn show(win: WindowId, build: impl FnOnce() -> El) -> Panel {
    super::as_tool(|| {
        let over = ui(|u| u.win(win).map(|w| w.over)).unwrap_or(NONE);
        let over = if over != NONE {
            El(over)
        } else {
            let el = col().layer();
            ui(|u| {
                if let Some(w) = u.win(win) {
                    // Tell the render thread about the roots again.
                    (w.over, w.is_new) = (el.0, true);
                }
                u.mark_layout(el.0);
            });
            el
        };
        let (el, scope) = scope(build);
        over.child(el);
        Panel { el, _scope: scope }
    })
}
/// The same, but under everything the tools show already.
pub fn show_below(win: WindowId, build: impl FnOnce() -> El) -> Panel {
    let p = show(win, build);
    ui(|u| {
        let over = u.n(p.el.0).parent;
        if over != NONE {
            u.nodes[over as usize].children.rotate_right(1);
        }
    });
    p
}
pub fn everywhere() -> El {
    col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

pub fn label(s: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    text(s.into()).font(size, weight).color(color).one_line()
}

/// A small text button.
pub fn button(s: &str, f: impl Fn() + 'static) -> El {
    row().h(26.0).center().pad(10.0, 0.0).radius(8.0).smooth(0.6).bg(rgb(0xFFFFFF).a(0.07)).hover_bg(rgb(0xFFFFFF).a(0.14))
        .cursor(Cursor::Hand).on_click(f).child(label(s, 12.0, 560.0, INK))
}

/// Stretches an element over the whole window.
pub fn fill_window(el: El) -> El {
    el.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

impl El {
    /// Gets the pointer's events until the button is released.
    pub(crate) fn held(self) -> bool {
        ui(|u| u.windows.iter().any(|w| w.input.held == Some(self.0)))
    }
}
