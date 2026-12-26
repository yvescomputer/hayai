//! Windows and popups: opening and closing, size and scale, states, frames, icons, coming to the front.

use super::{Qh, State, cursor::buffer, wire};
use crate::{
    app::{AppEvent, Backdrop, Icon, Panel, Place, Side, WindowKind, WindowOptions},
    driver::Driver,
    input::{FRAME_BAR, Input, WindowState},
    platform::linux_portal,
    render::RawWindow,
    scene::{Cursor, Edge, WindowId, Zone},
    ui::Align,
};
use std::{ffi::c_void, sync::mpsc::Sender, time::Instant};
use wayland_client::{
    Connection, Dispatch, Proxy, WEnum, delegate_noop,
    protocol::{wl_output, wl_region, wl_surface},
};
use wayland_protocols::{
    ext::background_effect::v1::client::ext_background_effect_surface_v1 as effect,
    wp::{
        fractional_scale::v1::client::wp_fractional_scale_v1 as fractional,
        viewporter::client::wp_viewport,
    },
    xdg::{
        activation::v1::client::{xdg_activation_token_v1 as token, xdg_activation_v1 as activation},
        decoration::zv1::client::zxdg_toplevel_decoration_v1 as deco,
        foreign::zv2::client::{zxdg_exported_v2 as exported, zxdg_exporter_v2 as exporter},
        shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel},
        toplevel_icon::v1::client::{xdg_toplevel_icon_manager_v1 as icon_manager, xdg_toplevel_icon_v1 as toplevel_icon},
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;

pub(super) enum Role {
    Top { top: xdg_toplevel::XdgToplevel, deco: Option<deco::ZxdgToplevelDecorationV1> },
    Popup { popup: xdg_popup::XdgPopup, parent: WindowId, place: Place, anchor: [f32; 4], grabs: bool },
    /// `away`: there is no screen for it at the moment.
    Layer { layer: ZwlrLayerSurfaceV1, panel: Panel, away: bool, app_id: String },
}

pub(super) struct Win {
    pub id: WindowId,
    pub surface: wl_surface::WlSurface,
    pub viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<fractional::WpFractionalScaleV1>,
    /// Panels have none.
    xdg: Option<xdg_surface::XdgSurface>,
    pub role: Role,
    /// Without the space for shadows around it, which is `margin` wide.
    size: (i32, i32),
    margin: i32,
    /// The size the user or the desktop picks when it leaves the choice to us.
    pub own_size: (i32, i32),
    /// The most the desktop recommends. 0: no idea.
    bounds: (i32, i32),
    pub scale: f64,
    /// Otherwise it is only assumed.
    scale_known: bool,
    /// Screens it is on, for desktops that do not name a scale.
    pub screens: Vec<wl_output::WlOutput>,
    /// The screen's rate is not known, or it may be another one now.
    pub asks_refresh: bool,
    /// Something changed and the driver does not know yet.
    configured: bool,
    pub ready: bool,
    pub shown: bool,
    state: WindowState,
    told: Option<WindowState>,
    /// The app wants a title bar, whoever draws it.
    wants_frame: bool,
    resizable: bool,
    min_size: Option<(u32, u32)>,
    pub confirm_close: bool,
    see_through: bool,
    /// Blurs what is behind the window.
    effect: Option<effect::ExtBackgroundEffectSurfaceV1>,
    /// What the desktop was told: nothing shows through.
    solid: bool,
    pub cursor: Cursor,
    pub zones: Vec<(Zone, [f32; 4])>,
    exported: Option<(exported::ZxdgExportedV2, Option<String>, Vec<Sender<String>>)>,
}

impl Win {
    pub fn top(&self) -> Option<&xdg_toplevel::XdgToplevel> {
        match &self.role {
            Role::Top { top, .. } => Some(top),
            _ => None,
        }
    }
    pub fn settle_again(&mut self) {
        self.configured = true;
    }
    /// It must not show anything before the desktop has answered again.
    pub fn unready(&mut self) {
        (self.ready, self.shown, self.configured) = (false, false, false);
    }
    /// The desktop said how large the panel is. 0 leaves it to us.
    pub fn configure_panel(&mut self, width: i32, height: i32) {
        self.size = (if width > 0 { width } else { self.own_size.0 }, if height > 0 { height } else { self.own_size.1 });
        self.state.active = true;
        (self.configured, self.ready) = (true, true);
    }
    pub fn grabs(&self) -> bool {
        matches!(self.role, Role::Popup { grabs: true, .. })
    }
    pub fn maximized(&self) -> bool {
        self.state.maximized
    }
    /// The size of the picture, in logical pixels.
    pub fn picture(&self) -> (i32, i32) {
        (self.size.0 + 2 * self.margin, self.size.1 + 2 * self.margin)
    }
    /// Whether the scale has to be worked out from the screens it is on.
    pub fn follows_screens(&self) -> bool {
        self.fractional.is_none() && self.surface.version() < 6
    }
    pub fn set_scale(&mut self, s: f64) {
        if s != self.scale && s > 0.0 {
            (self.scale, self.configured) = (s, true);
        }
    }
    fn popup_margin(&self) -> Option<i32> {
        match &self.role {
            Role::Popup { place, .. } => Some(place.margin.round() as i32),
            _ => None,
        }
    }

    /// Which edge of the window a point is on, for windows without a frame by the desktop.
    pub fn edge_at(&self, x: f32, y: f32) -> Option<Edge> {
        let s = &self.state;
        let bare = matches!(self.role, Role::Top { .. }) && (s.needs_frame || !self.wants_frame);
        if !bare || !self.resizable || s.maximized || s.fullscreen {
            return None;
        }
        let (m, w, h) = (self.margin as f32, self.size.0 as f32, self.size.1 as f32);
        edge(x - m, y - m, w, h, if m > 0.0 { 1.0 } else { 5.0 }, s.tiled)
    }

    fn limits(&self) {
        let Some(top) = self.top() else { return };
        let bar = if self.state.needs_frame { FRAME_BAR as i32 } else { 0 };
        if !self.resizable {
            top.set_min_size(self.own_size.0, self.own_size.1 + bar);
            top.set_max_size(self.own_size.0, self.own_size.1 + bar);
        } else if let Some((w, h)) = self.min_size {
            top.set_min_size(w as i32, h as i32 + bar);
        }
    }
}

/// `inside`: how far the edge reaches into the window. Outside it reaches as far as the window gets input.
fn edge(x: f32, y: f32, w: f32, h: f32, inside: f32, tiled: [bool; 4]) -> Option<Edge> {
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

fn raw(conn: &Connection, s: &wl_surface::WlSurface, see_through: bool, frosted: bool, crops: bool) -> RawWindow {
    RawWindow::Wayland { display: conn.backend().display_ptr() as *mut c_void, surface: s.id().as_ptr() as *mut c_void, see_through, frosted, crops }
}

/// Desktops can be told that a window draws its own frame even if they would do it. For trying that out.
fn no_desktop_frame() -> bool {
    std::env::var("HAYAI_DECORATIONS").is_ok_and(|v| v == "client")
}

impl State {
    pub(super) fn win(&mut self, id: WindowId) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    pub(super) fn surface_window(&self, s: &wl_surface::WlSurface) -> Option<WindowId> {
        self.windows.iter().find(|w| w.surface == *s).map(|w| w.id)
    }

    /// Returns false when a popup's parent is not on screen yet, so it has to wait.
    pub(super) fn open(&mut self, driver: &mut Driver, id: WindowId, o: &WindowOptions) -> bool {
        let (g, qh) = (&self.g, &self.qh);
        let parent = match o.kind {
            WindowKind::Popup { parent, .. } => match self.windows.iter().find(|w| w.id == parent) {
                Some(p) if !p.shown => return false,
                Some(p) => Some(p),
                None => {
                    // Closed in the meantime, and then its popups are, too.
                    _ = self.app.send(AppEvent::Closed(id));
                    return true;
                }
            },
            WindowKind::Normal | WindowKind::Panel(_) => None,
        };
        let surface = g.compositor.create_surface(qh, id);
        let viewport = g.viewporter.as_ref().map(|v| v.get_viewport(&surface, qh, ()));
        let fractional = g.scales.as_ref().filter(|_| viewport.is_some()).map(|s| s.get_fractional_scale(&surface, qh, id));
        let mut size = (o.width as i32, o.height as i32);
        let mut state = WindowState::default();
        let mut margin = 0;
        let panel = if let WindowKind::Panel(p) = o.kind { Some(p) } else { None };
        let layer = panel.and_then(|p| self.layer(&surface, id, &p, o, size));
        if panel.is_some_and(|p| p.screen.is_some()) && layer.is_none() && g.layers.is_some() {
            // Its screen was unplugged in the meantime.
            fractional.inspect(|f| f.destroy());
            viewport.inspect(|v| v.destroy());
            surface.destroy();
            _ = self.app.send(AppEvent::Closed(id));
            return true;
        }
        let xdg = layer.is_none().then(|| g.wm.get_xdg_surface(&surface, qh, id));
        let framed = o.decorations && panel.is_none();
        let role = if let (Some(layer), Some(panel)) = (layer, panel) {
            Role::Layer { layer, panel, away: false, app_id: o.app_id.clone() }
        } else if let (Some(p), WindowKind::Popup { anchor, .. }) = (parent, o.kind) {
            margin = o.place.margin.round() as i32;
            size = ((size.0 - 2 * margin).max(1), (size.1 - 2 * margin).max(1));
            let at = self.position(p, &o.place, anchor, size);
            let popup = xdg.as_ref().unwrap().get_popup(p.xdg.as_ref(), &at, qh, id);
            at.destroy();
            if let Role::Layer { layer, .. } = &p.role {
                layer.get_popup(&popup);
            }
            let grabs = o.place.grab && self.press_serial != 0;
            if let (true, Some(seat)) = (grabs, &g.seat) {
                popup.grab(seat, self.press_serial);
            }
            Role::Popup { popup, parent: p.id, place: o.place, anchor, grabs }
        } else {
            let top = xdg.as_ref().unwrap().get_toplevel(qh, id);
            top.set_title(wire(&o.title));
            top.set_app_id(wire(&o.app_id));
            let deco = g.decos.as_ref().filter(|_| !no_desktop_frame()).map(|d| d.get_toplevel_decoration(&top, qh, id));
            match &deco {
                Some(d) => d.set_mode(if framed { deco::Mode::ServerSide } else { deco::Mode::ClientSide }),
                None => state.needs_frame = framed,
            }
            Role::Top { top, deco }
        };
        let effect = g.effects.as_ref().filter(|_| o.backdrop != Backdrop::None && parent.is_none()).map(|e| e.get_background_effect(&surface, qh, ()));
        driver.open(id, raw(&self.conn, &surface, false, effect.is_some(), viewport.is_some()), o.background);
        // Popups open on their parent's screen.
        let (scale, scale_known) = parent.map_or((1.0, fractional.is_none()), |p| (p.scale, true));
        let w = Win {
            id, surface, viewport, fractional, xdg, role, size, margin, own_size: size, bounds: (0, 0), scale, scale_known, screens: vec![], asks_refresh: true, configured: false,
            ready: false, shown: false, state, told: None, wants_frame: framed, resizable: o.resizable, min_size: o.min_size,
            confirm_close: o.confirm_close, see_through: o.background.0 >> 24 != 255 || effect.is_some(), effect, solid: false, cursor: Cursor::Arrow, zones: vec![], exported: None,
        };
        w.limits();
        w.surface.commit();
        self.windows.push(w);
        if let Some(i) = &o.icon {
            self.set_icon(id, i);
        }
        self.refocus();
        true
    }

    /// Where a popup of this size goes. The desktop knows the screen, so it does the arithmetic.
    fn position(&self, parent: &Win, place: &Place, anchor: [f32; 4], size: (i32, i32)) -> xdg_positioner::XdgPositioner {
        use xdg_positioner::{Anchor as A, ConstraintAdjustment as C, Gravity as G};
        let p = self.g.wm.create_positioner(&self.qh, ());
        p.set_size(size.0, size.1);
        let m = parent.margin as f32;
        let [x, y, w, h] = anchor_box([anchor[0] - m, anchor[1] - m, anchor[2], anchor[3]], place, parent.size);
        p.set_anchor_rect(x, y, w, h);
        let (a, g) = match (place.side, place.align) {
            (Side::Below, Align::Center) => (A::Bottom, G::Bottom),
            (Side::Below, Align::End) => (A::BottomRight, G::BottomLeft),
            (Side::Below, _) => (A::BottomLeft, G::BottomRight),
            (Side::Above, Align::Center) => (A::Top, G::Top),
            (Side::Above, Align::End) => (A::TopRight, G::TopLeft),
            (Side::Above, _) => (A::TopLeft, G::TopRight),
            (Side::Right, Align::Center) => (A::Right, G::Right),
            (Side::Right, Align::End) => (A::BottomRight, G::TopRight),
            (Side::Right, _) => (A::TopRight, G::BottomRight),
            (Side::Left, Align::Center) => (A::Left, G::Left),
            (Side::Left, Align::End) => (A::BottomLeft, G::TopLeft),
            (Side::Left, _) => (A::TopLeft, G::BottomLeft),
        };
        p.set_anchor(a);
        p.set_gravity(g);
        let flip = if matches!(place.side, Side::Below | Side::Above) { C::FlipY } else { C::FlipX };
        p.set_constraint_adjustment(flip | C::SlideX | C::SlideY);
        if p.version() >= 3 {
            p.set_reactive();
        }
        p
    }

    fn reposition(&mut self, id: WindowId) {
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        if let Role::Popup { popup, parent, place, anchor, .. } = &w.role {
            if let (Some(p), true) = (self.windows.iter().find(|w| w.id == *parent), popup.version() >= 3) {
                let at = self.position(p, place, *anchor, w.size);
                popup.reposition(&at, 0);
                at.destroy();
            }
        }
    }
    pub(super) fn move_anchor(&mut self, id: WindowId, to: [f32; 4]) {
        if let Some(Win { role: Role::Popup { anchor, .. }, .. }) = self.win(id) {
            *anchor = to;
            self.reposition(id);
        }
    }

    pub(super) fn resize(&mut self, id: WindowId, width: u32, height: u32) {
        let Some(w) = self.win(id) else { return };
        let m = w.popup_margin();
        let new = (width as i32 - 2 * m.unwrap_or(0), height as i32 - 2 * m.unwrap_or(0));
        w.own_size = (new.0.max(1), new.1.max(1));
        if m.is_some() {
            // The picture changes at once; the desktop moves the popup if it no longer fits.
            (w.size, w.configured) = (w.own_size, true);
            self.reposition(id);
            return;
        }
        if w.panel().is_some() {
            return self.resize_panel(id);
        }
        w.limits();
        let s = &w.state;
        if !s.maximized && !s.fullscreen && s.tiled == [false; 4] {
            w.size = w.pick_size();
            w.configured = true;
        }
    }

    pub(super) fn close(&mut self, driver: &mut Driver, id: WindowId) {
        // Popups go first, newest first: the protocol insists.
        while let Some(p) = self.windows.iter().rev().find(|w| matches!(w.role, Role::Popup { parent, .. } if parent == id)).map(|w| w.id) {
            self.close(driver, p);
        }
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        // The renderer lets go of the surface before it disappears.
        driver.close(id);
        let w = self.windows.remove(i);
        if let Some((e, ..)) = &w.exported {
            e.destroy();
        }
        if let Some(f) = &w.fractional {
            f.destroy();
        }
        if let Some(v) = &w.viewport {
            v.destroy();
        }
        if let Some(e) = &w.effect {
            e.destroy();
        }
        match &w.role {
            Role::Top { top, deco } => {
                if let Some(d) = deco {
                    d.destroy();
                }
                top.destroy();
            }
            Role::Popup { popup, .. } => popup.destroy(),
            Role::Layer { layer, away, .. } => if !away {
                layer.destroy();
            },
        }
        w.xdg.inspect(|x| x.destroy());
        w.surface.destroy();
        if self.pointer_in == Some(id) {
            self.pointer_lost();
        }
        self.keys_in = self.keys_in.filter(|p| *p != id);
        self.fingers.forget(id);
        self.forget_text(id);
        self.refocus();
        self.focus_told = self.focus_told.filter(|p| *p != id);
        self.events.retain(|e| e.0 != id);
    }

    /// Closes menus when something else is clicked. Returns whether there were any.
    pub(super) fn dismiss_menus(&mut self, clicked: WindowId) -> bool {
        // Menus around the clicked one stay open.
        let mut keep = vec![clicked];
        while let Some(Win { role: Role::Popup { parent, .. }, .. }) = self.windows.iter().find(|w| w.id == *keep.last().unwrap()) {
            keep.push(*parent);
        }
        let gone: Vec<_> = self.windows.iter().filter(|w| w.grabs() && !keep.contains(&w.id)).map(|w| w.id).collect();
        self.closing.extend(&gone);
        !gone.is_empty()
    }

    /// Tells the driver about new sizes and states. The next frame shows them.
    pub(super) fn settle(&mut self, driver: &mut Driver) -> Result<(), String> {
        for i in 0..self.windows.len() {
            let guess = self.windows[i].told.is_none().then(|| self.guessed_scale()).flatten();
            let w = &mut self.windows[i];
            let solid = driver.is_solid(w.id) && !w.state.needs_frame && w.popup_margin().is_none_or(|m| m == 0);
            if !w.ready || (!w.configured && solid == w.solid) {
                continue;
            }
            (w.configured, w.solid) = (false, solid);
            if w.told.is_none() {
                if let Some(s) = guess.filter(|_| !w.scale_known) {
                    w.scale = s;
                }
                // With a frame of our own the corners are round, whatever the app draws.
                driver.set_raw(w.id, raw(&self.conn, &w.surface, w.see_through || w.state.needs_frame, w.effect.is_some(), w.viewport.is_some()));
            }
            if w.told != Some(w.state) {
                w.told = Some(w.state);
                driver.input(w.id, Input::State(w.state));
            }
            w.margin = w.popup_margin().unwrap_or(w.state.margin() as i32);
            let ((width, height), m, full) = (w.size, w.margin, w.picture());
            if let Some(x) = &w.xdg {
                x.set_window_geometry(m, m, width, height);
            }
            // Shadows let clicks through, except close to the edge, where the window is resized.
            let region = |x: i32, y: i32, w: i32, h: i32| {
                let r = self.g.compositor.create_region(&self.qh, ());
                r.add(x, y, w, h);
                r
            };
            let reach = if m > 0 && w.popup_margin().is_none() { 8.min(m) } else { 0 };
            let through = w.panel().is_some_and(|p| p.click_through);
            let input = if through { self.g.compositor.create_region(&self.qh, ()) } else { region(m - reach, m - reach, width + 2 * reach, height + 2 * reach) };
            w.surface.set_input_region(Some(&input));
            input.destroy();
            // The desktop does not have to draw what is behind.
            let solid = solid.then(|| region(0, 0, width, height));
            w.surface.set_opaque_region(solid.as_ref());
            if let Some(s) = solid {
                s.destroy();
            }
            if let Some(e) = &w.effect {
                let all = region(m, m, width, height);
                e.set_blur_region(Some(&all));
                all.destroy();
            }
            driver.set_size(w.id, full.0 as f32, full.1 as f32, w.scale as f32)?;
        }
        Ok(())
    }

    // ---- Icon, activation, names for others ----

    pub(super) fn set_icon(&self, id: WindowId, i: &Icon) {
        let (Some(m), Some(shm)) = (&self.g.icons, &self.g.shm) else { return };
        let Some(top) = self.windows.iter().find(|w| w.id == id).and_then(|w| w.top()) else { return };
        let argb: Vec<u8> = i.rgba.chunks_exact(4).flat_map(|p| {
            let a = p[3] as u32;
            let m = |v: u8| (v as u32 * a / 255) as u8;
            [m(p[2]), m(p[1]), m(p[0]), p[3]]
        }).collect();
        let Some(b) = buffer(shm, &self.qh, i.size, i.size, &argb, false) else { return };
        let icon = m.create_icon(&self.qh, ());
        icon.add_buffer(&b, 1);
        m.set_icon(top, Some(&icon));
        icon.destroy();
        // The desktop has its own copy now.
        b.destroy();
    }

    pub(super) fn token(&self, for_: For) {
        let Some(a) = &self.g.activation else { return self.use_token(&for_, None) };
        let t = a.get_activation_token(&self.qh, for_);
        if let Some(s) = &self.g.seat {
            t.set_serial(self.press_serial, s);
        }
        if let Some(w) = self.windows.iter().find(|w| Some(w.id) == self.focus_told) {
            t.set_surface(&w.surface);
        }
        t.commit();
    }
    fn use_token(&self, for_: &For, token: Option<String>) {
        match for_ {
            For::Url(u) => linux_portal::open_url(u.clone(), token),
            For::Window(id) => self.activate(*id, token),
        }
    }
    pub(super) fn activate(&self, id: WindowId, token: Option<String>) {
        let w = self.windows.iter().find(|w| w.id == id);
        if let (Some(a), Some(w), Some(t)) = (&self.g.activation, w, token) {
            a.activate(wire(&t), &w.surface);
        }
    }

    pub(super) fn export(&mut self, id: WindowId, to: Sender<String>) {
        let (Some(e), Some(w)) = (&self.g.exporter, self.windows.iter_mut().find(|w| w.id == id)) else { return };
        if w.top().is_none() {
            return;
        }
        let x = w.exported.get_or_insert_with(|| (e.export_toplevel(&w.surface, &self.qh, id), None, vec![]));
        match &x.1 {
            Some(name) => _ = to.send(name.clone()),
            None => x.2.push(to),
        }
    }
}

/// What a token from the desktop is wanted for.
pub(super) enum For {
    Window(WindowId),
    Url(String),
}

impl Win {
    fn pick_size(&self) -> (i32, i32) {
        let bar = if self.state.needs_frame { FRAME_BAR as i32 } else { 0 };
        let most = |v: i32, max: i32| if max > 0 { v.min(max) } else { v };
        (most(self.own_size.0, self.bounds.0), most(self.own_size.1 + bar, self.bounds.1))
    }
}

/// The anchor with the gap on both sides, so it is there wherever the popup ends up. Has to stay inside the parent.
fn anchor_box([x, y, w, h]: [f32; 4], place: &Place, parent: (i32, i32)) -> [i32; 4] {
    let g = place.gap;
    let (gx, gy) = if matches!(place.side, Side::Below | Side::Above) { (0.0, g) } else { (g, 0.0) };
    let cut = |v: f32, max: i32| (v.round() as i32).clamp(0, max);
    let (x0, x1) = (cut(x - gx, parent.0 - 1), cut(x + w + gx, parent.0));
    let (y0, y1) = (cut(y - gy, parent.1 - 1), cut(y + h + gy, parent.1));
    [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)]
}

// ---- Events ----

impl Dispatch<xdg_surface::XdgSurface, WindowId> for State {
    fn event(s: &mut Self, x: &xdg_surface::XdgSurface, e: xdg_surface::Event, id: &WindowId, _: &Connection, _: &Qh) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
            if let Some(w) = s.win(*id) {
                (w.configured, w.ready) = (true, true);
            }
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, WindowId> for State {
    fn event(s: &mut Self, _: &xdg_toplevel::XdgToplevel, e: xdg_toplevel::Event, id: &WindowId, _: &Connection, _: &Qh) {
        use xdg_toplevel::State as S;
        match e {
            xdg_toplevel::Event::Configure { width, height, states } => {
                let Some(w) = s.win(*id) else { return };
                let states: Vec<u32> = states.chunks_exact(4).map(|c| u32::from_ne_bytes(c.try_into().unwrap())).collect();
                let has = |s: S| states.contains(&(s as u32));
                w.state = WindowState {
                    active: has(S::Activated),
                    maximized: has(S::Maximized),
                    fullscreen: has(S::Fullscreen),
                    tiled: [has(S::TiledTop), has(S::TiledRight), has(S::TiledBottom), has(S::TiledLeft)],
                    needs_frame: w.state.needs_frame,
                };
                let own = w.pick_size();
                w.size = (if width > 0 { width } else { own.0 }, if height > 0 { height } else { own.1 });
                if !w.state.maximized && !w.state.fullscreen && w.state.tiled == [false; 4] {
                    let bar = if w.state.needs_frame { FRAME_BAR as i32 } else { 0 };
                    w.own_size = (w.size.0, (w.size.1 - bar).max(1));
                }
            }
            xdg_toplevel::Event::ConfigureBounds { width, height } => _ = s.win(*id).map(|w| w.bounds = (width, height)),
            xdg_toplevel::Event::Close => s.push(Some(*id), Input::CloseRequest),
            _ => {}
        }
    }
}
impl Dispatch<xdg_popup::XdgPopup, WindowId> for State {
    fn event(s: &mut Self, _: &xdg_popup::XdgPopup, e: xdg_popup::Event, id: &WindowId, _: &Connection, _: &Qh) {
        match e {
            xdg_popup::Event::Configure { width, height, .. } => {
                if let Some(w) = s.win(*id).filter(|_| width > 0 && height > 0) {
                    w.size = (width, height);
                }
            }
            // Clicked elsewhere, or the desktop has other reasons.
            xdg_popup::Event::PopupDone => s.closing.push(*id),
            _ => {}
        }
    }
}
impl Dispatch<deco::ZxdgToplevelDecorationV1, WindowId> for State {
    fn event(s: &mut Self, _: &deco::ZxdgToplevelDecorationV1, e: deco::Event, id: &WindowId, _: &Connection, _: &Qh) {
        if let (deco::Event::Configure { mode: WEnum::Value(m) }, Some(w)) = (e, s.win(*id)) {
            w.state.needs_frame = w.wants_frame && m == deco::Mode::ClientSide;
            w.limits();
            w.configured = true;
        }
    }
}
impl Dispatch<fractional::WpFractionalScaleV1, WindowId> for State {
    fn event(s: &mut Self, _: &fractional::WpFractionalScaleV1, e: fractional::Event, id: &WindowId, _: &Connection, _: &Qh) {
        if let (fractional::Event::PreferredScale { scale }, Some(w)) = (e, s.win(*id)) {
            w.set_scale(scale as f64 / 120.0);
            w.scale_known = true;
        }
    }
}
impl Dispatch<wl_surface::WlSurface, WindowId> for State {
    fn event(s: &mut Self, _: &wl_surface::WlSurface, e: wl_surface::Event, id: &WindowId, _: &Connection, _: &Qh) {
        let Some(w) = s.win(*id) else { return };
        match e {
            wl_surface::Event::Enter { output } => {
                w.screens.push(output);
                w.asks_refresh = true;
            }
            wl_surface::Event::Leave { output } => w.screens.retain(|o| *o != output),
            wl_surface::Event::PreferredBufferScale { factor } if w.fractional.is_none() => return w.set_scale(factor as f64),
            _ => return,
        }
        s.rescale();
    }
}
impl Dispatch<token::XdgActivationTokenV1, For> for State {
    fn event(s: &mut Self, t: &token::XdgActivationTokenV1, e: token::Event, for_: &For, _: &Connection, _: &Qh) {
        if let token::Event::Done { token } = e {
            t.destroy();
            s.use_token(for_, Some(token));
        }
    }
}
impl Dispatch<exported::ZxdgExportedV2, WindowId> for State {
    fn event(s: &mut Self, _: &exported::ZxdgExportedV2, e: exported::Event, id: &WindowId, _: &Connection, _: &Qh) {
        if let (exported::Event::Handle { handle }, Some(x)) = (e, s.win(*id).and_then(|w| w.exported.as_mut())) {
            x.2.drain(..).for_each(|t| _ = t.send(handle.clone()));
            x.1 = Some(handle);
        }
    }
}
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore effect::ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore xdg_positioner::XdgPositioner);
delegate_noop!(State: ignore activation::XdgActivationV1);
delegate_noop!(State: ignore exporter::ZxdgExporterV2);
delegate_noop!(State: ignore icon_manager::XdgToplevelIconManagerV1);
delegate_noop!(State: ignore toplevel_icon::XdgToplevelIconV1);

/// A press in a title bar the app draws: a second one maximises, and moving the pointer moves the window.
#[derive(Default)]
pub(super) struct TitleBar {
    pressed: Option<(WindowId, f32, f32)>,
    last: Option<(WindowId, Instant)>,
}
impl TitleBar {
    /// Returns whether it had been pressed.
    pub fn release(&mut self) -> bool {
        self.pressed.take().is_some()
    }
}

impl State {
    fn in_title_bar(&self, id: WindowId, x: f32, y: f32) -> bool {
        let hit = |z: &&(Zone, [f32; 4])| x >= z.1[0] && y >= z.1[1] && x < z.1[2] && y < z.1[3];
        self.windows.iter().find(|w| w.id == id).and_then(|w| w.zones.iter().rev().find(hit)).is_some_and(|z| z.0 == Zone::Drag)
    }
    /// Returns whether the press belongs to the title bar and not to the app.
    pub(super) fn press_title_bar(&mut self, id: WindowId, (x, y): (f32, f32), left: bool) -> bool {
        if !self.in_title_bar(id, x, y) {
            return false;
        }
        if !left {
            self.window_menu(id, x, y);
            return true;
        }
        let again = self.title_bar.last.take().is_some_and(|(w, t)| w == id && t.elapsed().as_millis() < 400);
        if again {
            self.toggle_maximize(id);
        } else {
            self.title_bar = TitleBar { pressed: Some((id, x, y)), last: Some((id, Instant::now())) };
        }
        true
    }
    pub(super) fn drag_title_bar(&mut self, x: f32, y: f32) -> bool {
        let Some((id, px, py)) = self.title_bar.pressed else { return false };
        if (x - px).hypot(y - py) > 3.0 {
            self.title_bar = TitleBar::default();
            self.move_window(id);
        }
        true
    }
    pub(super) fn move_window(&mut self, id: WindowId) {
        if let (Some(t), Some(s)) = (self.windows.iter().find(|w| w.id == id).and_then(|w| w.top()), &self.g.seat) {
            t._move(s, self.press_serial);
            self.pointer_gone(id);
        }
    }
    pub(super) fn window_menu(&self, id: WindowId, x: f32, y: f32) {
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        if let (Some(t), Some(s)) = (w.top(), &self.g.seat) {
            t.show_window_menu(s, self.press_serial, x as i32 - w.margin, y as i32 - w.margin);
        }
    }
    pub(super) fn toggle_maximize(&mut self, id: WindowId) {
        let Some(w) = self.win(id) else { return };
        if let Some(t) = w.top() {
            if w.maximized() { t.unset_maximized() } else { t.set_maximized() }
        }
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
    #[test]
    fn anchors_stay_inside_the_parent() {
        let p = Place { gap: 4.0, ..Default::default() };
        assert_eq!(anchor_box([10.0, 20.0, 100.0, 30.0], &p, (400, 300)), [10, 16, 100, 38]);
        assert_eq!(anchor_box([390.0, 290.0, 100.0, 30.0], &p, (400, 300)), [390, 286, 10, 14]);
        assert_eq!(anchor_box([900.0, -50.0, 0.0, 0.0], &p, (400, 300)), [399, 0, 1, 1]);
    }

    /// Desktops end apps whose popups belong next to something outside their window.
    #[test]
    fn popups_belong_next_to_something_inside() {
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let far = |v: usize| [f32::NEG_INFINITY, -1e9, -20.0, 0.0, 0.4, 90.0, 1e9, f32::INFINITY, f32::NAN][v];
            let place = Place { side: [Side::Above, Side::Below, Side::Left, Side::Right][d(4)], gap: far(d(9)), ..Default::default() };
            let (w, h) = (1 + d(300) as i32, 1 + d(300) as i32);
            let b = anchor_box([0; 4].map(|_| far(d(9))), &place, (w, h));
            assert!(b[0] >= 0 && b[1] >= 0 && b[2] > 0 && b[3] > 0 && b[0] + b[2] <= w && b[1] + b[3] <= h, "{b:?} in {w} x {h}");
        }
    }
}
