//! Panels: bars, docks, wallpapers and notices, through layer shell. Without it they are windows without a frame.

use super::{Qh, State, window::{Role, Win}, wire};
use crate::{
    app::{Level, Panel, PanelKeys, WindowOptions},
    scene::WindowId,
};
use wayland_client::{Connection, Dispatch, Proxy, delegate_noop, protocol::wl_surface::WlSurface};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self as layer, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

fn level(l: Level) -> Layer {
    match l {
        Level::Background => Layer::Background,
        Level::Bottom => Layer::Bottom,
        Level::Top => Layer::Top,
        Level::Overlay => Layer::Overlay,
    }
}

/// Tells the desktop where the panel belongs. `size` is what it wants; the desktop answers with what it gets.
fn describe(l: &ZwlrLayerSurfaceV1, p: &Panel, size: (i32, i32)) {
    let e = p.edges;
    let mut a = Anchor::empty();
    for (on, side) in [(e.top, Anchor::Top), (e.right, Anchor::Right), (e.bottom, Anchor::Bottom), (e.left, Anchor::Left)] {
        a.set(side, on);
    }
    l.set_anchor(a);
    // 0 leaves it to the desktop, which it may only be between two edges.
    let [wide, high] = e.stretch();
    let side = |stretch: bool, v: i32| if stretch { 0 } else { v.max(1) as u32 };
    l.set_size(side(wide, size.0), side(high, size.1));
    let [top, right, bottom, left] = p.margin.map(|m| m.round() as i32);
    l.set_margin(top, right, bottom, left);
    l.set_exclusive_zone(p.room(size).unwrap_or(-1));
    l.set_keyboard_interactivity(match p.keys {
        PanelKeys::Never => KeyboardInteractivity::None,
        // Before version 4 the choice is between never and always.
        PanelKeys::OnDemand if l.version() < 4 => KeyboardInteractivity::None,
        PanelKeys::OnDemand => KeyboardInteractivity::OnDemand,
        PanelKeys::Always => KeyboardInteractivity::Exclusive,
    });
}

impl State {
    /// None if the desktop has no panels, or the screen this one is for is gone.
    pub(super) fn layer(&self, surface: &WlSurface, id: WindowId, p: &Panel, o: &WindowOptions, size: (i32, i32)) -> Option<ZwlrLayerSurfaceV1> {
        let output = match p.screen {
            Some(s) => Some(&self.screens.iter().find(|x| x.name == s.0)?.output),
            None => None,
        };
        let l = self.g.layers.as_ref()?.get_layer_surface(surface, output, level(p.level), wire(&o.app_id), &self.qh, id);
        describe(&l, p, size);
        Some(l)
    }

    pub(super) fn change_panel(&mut self, id: WindowId, new: Panel) {
        let Some(w) = self.win(id) else { return };
        let Role::Layer { layer, panel, .. } = &mut w.role else { return };
        let new = Panel { screen: panel.screen, ..new };
        let old = std::mem::replace(panel, new);
        if old.level != new.level && layer.version() >= 2 {
            layer.set_layer(level(new.level));
        }
        describe(layer, &new, w.own_size);
        // A new place comes into effect with the next picture, or without one.
        w.settle_again();
        w.surface.commit();
    }

    pub(super) fn resize_panel(&mut self, id: WindowId) {
        let Some(w) = self.win(id) else { return };
        let Role::Layer { layer, panel, .. } = &w.role else { return };
        describe(layer, panel, w.own_size);
        w.surface.commit();
    }

    /// The desktop took the panel away, mostly because its screen is gone. One that is not for a certain screen
    /// comes back as soon as there is any.
    fn panel_gone(&mut self, id: WindowId) {
        let Some(w) = self.win(id) else { return };
        let Role::Layer { layer, panel, away, .. } = &mut w.role else { return };
        if panel.screen.is_some() {
            return self.closing.push(id);
        }
        layer.destroy();
        *away = true;
        w.surface.attach(None, 0, 0);
        w.surface.commit();
        w.unready();
        self.panels_back();
    }

    /// Puts panels that lost their screen onto one that is there.
    pub(super) fn panels_back(&mut self) {
        if self.screens.is_empty() {
            return;
        }
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let Role::Layer { panel, away: true, app_id, .. } = &w.role else { continue };
            let o = WindowOptions { app_id: app_id.clone(), ..Default::default() };
            let Some(new) = self.layer(&w.surface, w.id, panel, &o, w.own_size) else { continue };
            w.surface.commit();
            if let Role::Layer { layer, away, .. } = &mut self.windows[i].role {
                (*layer, *away) = (new, false);
            }
        }
    }
}

impl Win {
    pub(super) fn panel(&self) -> Option<&Panel> {
        match &self.role {
            Role::Layer { panel, .. } => Some(panel),
            _ => None,
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, WindowId> for State {
    fn event(s: &mut Self, l: &ZwlrLayerSurfaceV1, e: layer::Event, id: &WindowId, _: &Connection, _: &Qh) {
        // What was said about one that has been replaced since.
        if !s.win(*id).is_some_and(|w| matches!(&w.role, Role::Layer { layer, away: false, .. } if layer == l)) {
            return;
        }
        match e {
            layer::Event::Configure { serial, width, height } => {
                l.ack_configure(serial);
                let Some(w) = s.win(*id) else { return };
                w.configure_panel(width as i32, height as i32);
            }
            layer::Event::Closed => s.panel_gone(*id),
            _ => {}
        }
    }
}
delegate_noop!(State: ignore ZwlrLayerShellV1);
