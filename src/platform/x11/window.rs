//! Windows, popups and panels: opening and closing, size and place, states, frames, icons, coming to the front.

use super::*;
use crate::{
    app::{Backdrop, Icon, Level, Panel, PanelKeys, Place, Side},
    input::{FRAME_BAR, WindowState},
    platform::linux_frame::{drags, edge},
    render::RawWindow,
    scene::{Cursor, Zone},
    ui::Align,
};
use x11rb::{properties::{WmHints, WmHintsState, WmSizeHints}, protocol::{shape::{SK, SO}, xproto::{ClipOrdering, ConfigureWindowAux, InputFocus, Rectangle}}};

pub(super) enum Role {
    Top,
    Popup { parent: WindowId, place: Place, anchor: [f32; 4], grabs: bool },
    /// And the window that had the keyboard before.
    Panel(Panel, Option<Window>),
}

pub(super) struct Win {
    pub id: WindowId,
    pub xid: Window,
    pub role: Role,
    /// Where it is on the desktop and how large, with the space for shadows. In pixels.
    pub at: (i32, i32),
    pub size: (i32, i32),
    /// Space for shadows, in units.
    margin: i32,
    /// The size without that space which it has when nobody else decides, in units.
    own_size: (i32, i32),
    pub period: Duration,
    /// The number of the refresh it waits for, and since when.
    pub serial: u32,
    pub asked: Option<Instant>,
    /// The number of the last refresh it heard of.
    pub refresh: u64,
    pub sync: Option<u32>,
    pub sync_asked: Option<(u32, i32)>,
    pub sync_now: Option<(u32, i32)>,
    mapped: bool,
    hidden: bool,
    pub ready: bool,
    pub shown: bool,
    configured: bool,
    state: WindowState,
    told: Option<WindowState>,
    wants_frame: bool,
    resizable: bool,
    min_size: Option<(u32, u32)>,
    pub confirm_close: bool,
    /// It has transparency, whether used or not.
    clear: bool,
    see_through: bool,
    frosted: bool,
    solid: bool,
    shaped: bool,
    /// Its shadow has come or gone, so its size has to change.
    refit: bool,
    pub cursor: Cursor,
    pub zones: Vec<(Zone, [f32; 4])>,
}

impl Win {
    pub fn is_top(&self) -> bool {
        matches!(self.role, Role::Top)
    }
    /// Shadows came or went.
    pub fn settle_again(&mut self) {
        (self.configured, self.refit) = (true, true);
    }
    pub fn grabs(&self) -> bool {
        matches!(self.role, Role::Popup { grabs: true, .. })
    }
    fn popup_margin(&self) -> Option<i32> {
        if let Role::Popup { place, .. } = &self.role { Some(place.margin.round() as i32) } else { None }
    }
    fn bar(&self) -> i32 {
        if self.state.needs_frame { FRAME_BAR as i32 } else { 0 }
    }
    /// The window without the space for shadows, in its own pixels.
    fn inner(&self, scale: f64) -> [i32; 4] {
        let m = px(self.margin, scale);
        [m, m, (self.size.0 - 2 * m).max(1), (self.size.1 - 2 * m).max(1)]
    }
    /// A place in units is on the window and not in its shadow.
    pub fn has(&self, (x, y): (f32, f32), scale: f64) -> bool {
        let m = self.margin as f32;
        x >= m && y >= m && (x as f64) < self.size.0 as f64 / scale - m as f64 && (y as f64) < self.size.1 as f64 / scale - m as f64
    }
    pub fn edge_at(&self, x: f32, y: f32, scale: f64) -> Option<Edge> {
        let s = &self.state;
        if !self.is_top() || !(s.needs_frame || !self.wants_frame) || !self.resizable || s.maximized || s.fullscreen {
            return None;
        }
        let (m, [_, _, w, h]) = (self.margin as f32, self.inner(scale));
        edge(x - m, y - m, (w as f64 / scale) as f32, (h as f64 / scale) as f32, if m > 0.0 { 1.0 } else { 5.0 }, if m > 0.0 { s.tiled } else { [false; 4] })
    }
    /// The picture's size in pixels, for the size it wants.
    fn wanted(&self, scale: f64) -> (i32, i32) {
        (px(self.own_size.0 + 2 * self.margin, scale).max(1), px(self.own_size.1 + self.bar() + 2 * self.margin, scale).max(1))
    }
}

fn px(units: i32, scale: f64) -> i32 {
    (units as f64 * scale).round() as i32
}

/// Desktops can be told that a window draws its own frame even if they would do it. For trying that out.
fn no_desktop_frame() -> bool {
    std::env::var("HAYAI_DECORATIONS").is_ok_and(|v| v == "client")
}

fn rect([x, y, w, h]: [i32; 4]) -> Rectangle {
    Rectangle { x: x as i16, y: y as i16, width: w.clamp(0, 0xFFFF) as u16, height: h.clamp(0, 0xFFFF) as u16 }
}

impl State {
    pub(super) fn win(&mut self, id: WindowId) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    pub(super) fn id_of(&self, w: Window) -> Option<WindowId> {
        self.windows.iter().find(|x| x.xid == w).map(|w| w.id)
    }

    /// Returns false when a popup's parent is not on screen yet, so it has to wait.
    pub(super) fn open(&mut self, driver: &mut Driver, id: WindowId, o: &WindowOptions) -> bool {
        let parent = match o.kind {
            WindowKind::Popup { parent, .. } => match self.windows.iter().find(|w| w.id == parent) {
                Some(p) if !p.shown => return false,
                Some(p) => Some(p.xid),
                None => {
                    // Closed in the meantime, and then its popups are, too.
                    _ = self.app.send(AppEvent::Closed(id));
                    return true;
                }
            },
            _ => None,
        };
        if let WindowKind::Panel(Panel { screen: Some(s), .. }) = o.kind && self.screens.all.iter().all(|m| m.id != s) {
            // Its screen was unplugged in the meantime.
            _ = self.app.send(AppEvent::Closed(id));
            return true;
        }
        let Ok(xid) = self.c.generate_id() else { return true };
        let (mut own_size, mut margin) = ((o.width as i32, o.height as i32), 0);
        let framed = o.decorations && o.kind == WindowKind::Normal;
        let mut state = WindowState { needs_frame: framed && no_desktop_frame(), ..Default::default() };
        let role = match o.kind {
            WindowKind::Normal => Role::Top,
            WindowKind::Popup { parent, anchor } => {
                margin = o.place.margin.round() as i32;
                own_size = ((own_size.0 - 2 * margin).max(1), (own_size.1 - 2 * margin).max(1));
                Role::Popup { parent, place: o.place, anchor, grabs: o.place.grab && self.press_time != 0 }
            }
            WindowKind::Panel(p) => {
                state.active = true;
                Role::Panel(p, None)
            }
        };
        let frosted = self.has.blur && o.backdrop != Backdrop::None && parent.is_none();
        let see_through = (o.background.0 >> 24) != 255 || frosted || state.needs_frame;
        let kind = self.visuals.clear.filter(|_| see_through);
        let (depth, visual) = kind.unwrap_or(self.visuals.solid);
        // The window manager must leave these alone.
        let free = match &role {
            Role::Popup { .. } => true,
            Role::Panel(p, _) => p.level == Level::Overlay || p.keys == PanelKeys::Always,
            Role::Top => false,
        };
        let sync = (self.has.sync && !free).then(|| self.c.generate_id().ok()).flatten();
        let mut w = Win {
            id, xid, role, at: (0, 0), size: (1, 1), margin, own_size, period: Duration::ZERO, serial: 0, asked: None, refresh: 0, sync, sync_asked: None, sync_now: None, mapped: false, hidden: false,
            ready: false, shown: false, configured: false, state, told: None, wants_frame: framed, resizable: o.resizable, min_size: o.min_size, confirm_close: o.confirm_close, clear: kind.is_some(),
            see_through: see_through && kind.is_some(), frosted, solid: false, shaped: false, refit: false, cursor: Cursor::Arrow, zones: vec![],
        };
        self.fit_state(&mut w);
        w.margin = w.popup_margin().unwrap_or(w.state.margin() as i32);
        w.size = w.wanted(self.scale);
        if let Some(at) = self.popup_place(&w) {
            w.at = at;
        } else if let Role::Panel(p, _) = &w.role {
            let [x, y, width, height] = self.panel_place(p, w.own_size, id);
            (w.at, w.size) = ((x, y), (width, height));
        } else if self.has.wm.is_empty() {
            // Nobody else will find a place for it.
            if let Some(s) = self.screens.at((0, 0)) {
                w.at = (s.area[0] + (s.area[2] - w.size.0).max(0) / 2, s.area[1] + (s.area[3] - w.size.1).max(0) / 2);
            }
        }
        // The server fills new parts of the window with this until there is a picture of them.
        let back = if w.see_through { 0 } else { o.background.0 & 0xFF_FFFF };
        let mut aux = xproto::CreateWindowAux::new().background_pixel(back).border_pixel(0).bit_gravity(xproto::Gravity::NORTH_WEST)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE | EventMask::EXPOSURE).override_redirect(free as u32);
        if kind.is_some() {
            aux = aux.colormap(self.visuals.colormap);
        } else {
            aux = aux.colormap(self.c.setup().roots[self.screen].default_colormap);
        }
        _ = self.c.create_window(depth, xid, self.root, w.at.0 as i16, w.at.1 as i16, w.size.0 as u16, w.size.1 as u16, 0, xproto::WindowClass::INPUT_OUTPUT, visual, &aux);
        self.listen(xid);
        if self.has.present {
            if let Ok(e) = self.c.generate_id() {
                _ = self.c.present_select_input(e, xid, present::EventMask::COMPLETE_NOTIFY);
            }
        }
        self.introduce(&w, o, parent);
        driver.open(id, self.raw(&w), o.background);
        self.windows.push(w);
        if let Some(i) = &o.icon {
            self.set_icon(id, i);
        }
        if let WindowKind::Panel(p) = o.kind {
            self.panel_hints(id, &p);
        }
        self.limits(id);
        _ = self.c.map_window(xid);
        if id == WindowId(0) {
            self.started(xid);
        }
        self.regrab();
        self.refocus();
        true
    }

    fn raw(&self, w: &Win) -> RawWindow {
        // The other line may overtake this one, so the window has to be there first.
        _ = self.c.get_input_focus().map(|r| r.reply());
        RawWindow::Xcb { connection: self.gpu_line.get_raw_xcb_connection(), window: w.xid, clear: w.clear, see_through: w.see_through, frosted: w.frosted }
    }

    /// Without a compositor there is no transparency: no shadow and no round corners, then.
    fn fit_state(&self, w: &mut Win) {
        if w.state.needs_frame && !(self.has.compositor && w.clear) {
            w.state.tiled = [true; 4];
        }
    }

    /// Tells the window manager what sort of window it is.
    fn kind(&self, role: &Role) -> Atom {
        let a = &self.a;
        match role {
            Role::Top => a._NET_WM_WINDOW_TYPE_NORMAL,
            Role::Popup { grabs: true, .. } => a._NET_WM_WINDOW_TYPE_POPUP_MENU,
            Role::Popup { .. } => a._NET_WM_WINDOW_TYPE_TOOLTIP,
            Role::Panel(p, _) => match p.level {
                Level::Background => a._NET_WM_WINDOW_TYPE_DESKTOP,
                Level::Overlay => a._NET_WM_WINDOW_TYPE_NOTIFICATION,
                _ => a._NET_WM_WINDOW_TYPE_DOCK,
            },
        }
    }

    fn introduce(&self, w: &Win, o: &WindowOptions, parent: Option<Window>) {
        let (a, x) = (&self.a, w.xid);
        self.title(x, &o.title);
        let name: String = o.app_id.chars().filter(|c| *c != '\0').collect();
        self.set8(x, AtomEnum::WM_CLASS.into(), AtomEnum::STRING, format!("{name}\0{name}\0").as_bytes());
        self.set32(x, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW, a._NET_WM_PING, a._NET_WM_SYNC_REQUEST][..2 + w.sync.is_some() as usize]);
        self.set32(x, a._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()]);
        let mut host = [0u8; 256];
        if unsafe { libc::gethostname(host.as_mut_ptr().cast(), 255) } == 0 {
            let n = host.iter().position(|b| *b == 0).unwrap_or(0);
            self.set8(x, AtomEnum::WM_CLIENT_MACHINE.into(), AtomEnum::STRING, &host[..n]);
        }
        self.set32(x, a.XdndAware, AtomEnum::ATOM, &[5]);
        if let Some(c) = w.sync {
            _ = self.c.sync_create_counter(c, x11rb::protocol::sync::Int64 { hi: 0, lo: 0 });
            self.set32(x, a._NET_WM_SYNC_REQUEST_COUNTER, AtomEnum::CARDINAL, &[c]);
        }
        let keys = !matches!(&w.role, Role::Panel(p, _) if p.keys == PanelKeys::Never);
        let kind = self.kind(&w.role);
        self.set32(x, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[kind]);
        _ = WmHints { input: Some(keys), initial_state: Some(WmHintsState::Normal), ..Default::default() }.set(&*self.c, x);
        if let Some(p) = parent {
            self.set32(x, AtomEnum::WM_TRANSIENT_FOR.into(), AtomEnum::WINDOW, &[p]);
        }
        if w.is_top() && (!w.wants_frame || w.state.needs_frame) {
            // Only the second field counts: no decorations.
            self.set32(x, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0]);
        }
    }

    /// Lets whoever started the app know that it is there.
    fn started(&mut self, x: Window) {
        let Some(id) = std::env::var("DESKTOP_STARTUP_ID").ok().filter(|i| !i.is_empty()) else { return };
        self.set8(x, self.a._NET_STARTUP_ID, self.a.UTF8_STRING, id.as_bytes());
        if let Some(t) = time_in(&id) {
            self.set32(x, self.a._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[t]);
        }
        let quoted: String = id.chars().flat_map(|c| if matches!(c, '"' | '\\' | ' ') { vec!['\\', c] } else { vec![c] }).collect();
        let mut text = format!("remove: ID={quoted}").into_bytes();
        text.push(0);
        for (i, part) in text.chunks(20).enumerate() {
            let mut d = [0; 20];
            d[..part.len()].copy_from_slice(part);
            let e = xproto::ClientMessageEvent::new(8, self.hidden, if i == 0 { self.a._NET_STARTUP_INFO_BEGIN } else { self.a._NET_STARTUP_INFO }, d);
            _ = self.c.send_event(false, self.root, EventMask::PROPERTY_CHANGE, e);
        }
    }

    fn title(&self, x: Window, t: &str) {
        let t = t.replace('\0', " ");
        self.set8(x, self.a._NET_WM_NAME, self.a.UTF8_STRING, t.as_bytes());
        self.set8(x, AtomEnum::WM_NAME.into(), self.a.UTF8_STRING, t.as_bytes());
    }
    pub(super) fn set_title(&mut self, id: WindowId, t: &str) {
        if let Some(x) = self.win(id).map(|w| w.xid) {
            self.title(x, t);
        }
    }

    pub(super) fn set_icon(&mut self, id: WindowId, i: &Icon) {
        let Some(x) = self.win(id).map(|w| w.xid) else { return };
        let v: Vec<u32> = [i.size, i.size].into_iter().chain(i.rgba.as_chunks::<4>().0.iter().map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]]))).collect();
        if v.len() * 4 + 64 < self.c.maximum_request_bytes() {
            self.set32(x, self.a._NET_WM_ICON, AtomEnum::CARDINAL, &v);
        }
    }

    /// How large the user may make it.
    fn limits(&mut self, id: WindowId) {
        let scale = self.scale;
        let Some(w) = self.windows.iter().find(|w| w.id == id && !matches!(w.role, Role::Popup { .. })) else { return };
        let mut h = WmSizeHints::new();
        if let Role::Panel(..) = w.role {
            h.position = Some((x11rb::properties::WmSizeHintsSpecification::UserSpecified, w.at.0, w.at.1));
            h.size = Some((x11rb::properties::WmSizeHintsSpecification::UserSpecified, w.size.0, w.size.1));
        } else if !w.resizable {
            (h.min_size, h.max_size) = (Some(w.wanted(scale)), Some(w.wanted(scale)));
        } else if let Some((mw, mh)) = w.min_size {
            h.min_size = Some((px(mw as i32 + 2 * w.margin, scale), px(mh as i32 + w.bar() + 2 * w.margin, scale)));
        }
        _ = h.set_normal_hints(&*self.c, w.xid);
    }

    // ---- Popups ----

    /// Where a popup's window goes.
    fn popup_place(&self, w: &Win) -> Option<(i32, i32)> {
        let Role::Popup { parent, place, anchor, .. } = &w.role else { return None };
        let p = self.windows.iter().find(|w| w.id == *parent)?;
        let v = |v: f32| (v.clamp(-32_000.0, 32_000.0) as f64 * self.scale).round() as i32;
        let g = v(place.gap);
        let (gx, gy) = if matches!(place.side, Side::Below | Side::Above) { (0, g) } else { (g, 0) };
        let a = [p.at.0 + v(anchor[0]) - gx, p.at.1 + v(anchor[1]) - gy, v(anchor[2]).max(1) + 2 * gx, v(anchor[3]).max(1) + 2 * gy];
        let [m, _, width, height] = w.inner(self.scale);
        let area = self.screens.at((a[0] + a[2] / 2, a[1] + a[3] / 2)).map_or([0, 0, i16::MAX as i32, i16::MAX as i32], |s| s.area);
        let (x, y) = spot(a, (width, height), place.side, place.align, area);
        Some((x - m, y - m))
    }

    fn move_popup(&mut self, id: WindowId) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let Some(at) = self.popup_place(&self.windows[i]) else { return };
        let w = &mut self.windows[i];
        w.at = at;
        let aux = ConfigureWindowAux::new().x(at.0).y(at.1).width(w.size.0 as u32).height(w.size.1 as u32);
        _ = self.c.configure_window(w.xid, &aux);
        self.move_popups_of(id);
    }
    fn move_popups_of(&mut self, id: WindowId) {
        let of: Vec<_> = self.windows.iter().filter(|w| matches!(w.role, Role::Popup { parent, .. } if parent == id)).map(|w| w.id).collect();
        of.into_iter().for_each(|p| self.move_popup(p));
    }
    pub(super) fn move_anchor(&mut self, id: WindowId, to: [f32; 4]) {
        if let Some(Win { role: Role::Popup { anchor, .. }, .. }) = self.win(id) {
            *anchor = to;
            self.move_popup(id);
        }
    }

    /// The newest menu gets every click and key, wherever it is. X has nothing else that tells about clicks elsewhere.
    pub(super) fn regrab(&mut self) {
        let top = self.windows.iter().rev().find(|w| w.grabs()).map(|w| (w.id, w.xid));
        if top.map(|t| t.0) == self.grabbed.map(|g| g.0) {
            return;
        }
        let Some((id, xid)) = top else { return self.ungrab() };
        self.grabbed = Some((id, self.grab(xid, xinput::GrabOwner::OWNER, 0)));
    }
    pub(super) fn ungrab(&mut self) {
        self.grabbed = None;
        for d in [self.devices.pointer, self.devices.keyboard] {
            _ = self.c.xinput_xi_ungrab_device(x11rb::CURRENT_TIME, d);
        }
    }
    /// Returns whether the keyboard came along.
    pub(super) fn grab(&self, xid: Window, owner: xinput::GrabOwner, cursor: u32) -> bool {
        use xproto::{GrabMode, GrabStatus};
        let of = |device: u16, mask: u32| {
            let r = self.c.xinput_xi_grab_device(xid, x11rb::CURRENT_TIME, cursor, device, GrabMode::ASYNC, GrabMode::ASYNC, owner, &[mask]);
            r.ok().and_then(|r| r.reply().ok()).is_some_and(|r| r.status == GrabStatus::SUCCESS)
        };
        of(self.devices.pointer, pointer::POINTER) && of(self.devices.keyboard, pointer::KEYS)
    }

    /// Closes menus when something else is clicked. Returns whether there were any.
    pub(super) fn dismiss_menus(&mut self, clicked: Option<WindowId>) -> bool {
        // Menus around the clicked one stay open.
        let mut keep: Vec<WindowId> = clicked.into_iter().collect();
        while let Some(Win { role: Role::Popup { parent, .. }, .. }) = keep.last().and_then(|k| self.windows.iter().find(|w| w.id == *k)) {
            keep.push(*parent);
        }
        let gone: Vec<_> = self.windows.iter().filter(|w| w.grabs() && !keep.contains(&w.id)).map(|w| w.id).collect();
        self.closing.extend(&gone);
        !gone.is_empty()
    }

    // ---- Panels ----

    /// Where a panel goes: x, y, width and height in pixels.
    fn panel_place(&self, p: &Panel, own: (i32, i32), id: WindowId) -> [i32; 4] {
        let screen = p.screen.and_then(|s| self.screens.all.iter().find(|m| m.id == s)).or_else(|| self.screens.at((0, 0)));
        let Some(screen) = screen else { return [0, 0, 1, 1] };
        let mut area = screen.area;
        // Panels that came before and keep room for themselves come first.
        if p.reserve != crate::app::Reserve::Ignore && p.level != Level::Background {
            for w in self.windows.iter().take_while(|w| w.id != id) {
                let Role::Panel(q, _) = &w.role else { continue };
                if let Some(side) = q.edges.side().filter(|_| self.screens.at(w.at).is_some_and(|s| s.id == screen.id)) {
                    area = without(area, side, self.room(q, w));
                }
            }
        }
        panel_spot(p, own, area, self.scale)
    }
    /// How much of its side of the screen a panel keeps, in pixels.
    fn room(&self, p: &Panel, w: &Win) -> i32 {
        let size = ((w.size.0 as f64 / self.scale).round() as i32, (w.size.1 as f64 / self.scale).round() as i32);
        match (p.room(size), p.edges.side()) {
            (Some(r), Some(side)) if r > 0 => px(r + p.margin[side].round() as i32, self.scale),
            _ => 0,
        }
    }

    fn panel_hints(&mut self, id: WindowId, p: &Panel) {
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        let (a, x) = (&self.a, w.xid);
        self.set32(x, a._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[u32::MAX]);
        let level = if matches!(p.level, Level::Background | Level::Bottom) { a._NET_WM_STATE_BELOW } else { a._NET_WM_STATE_ABOVE };
        self.set32(x, a._NET_WM_STATE, AtomEnum::ATOM, &[a._NET_WM_STATE_STICKY, a._NET_WM_STATE_SKIP_TASKBAR, a._NET_WM_STATE_SKIP_PAGER, level]);
        // Left, right, top and bottom; then from where to where each of them goes.
        let mut strut = [0u32; 12];
        if let (Some(side), room @ 1..) = (p.edges.side(), self.room(p, w)) {
            let all = self.screens.all.iter().fold((0, 0), |m, s| (m.0.max(s.area[0] + s.area[2]), m.1.max(s.area[1] + s.area[3])));
            let s = self.screens.at((w.at.0 + w.size.0 / 2, w.at.1 + w.size.1 / 2)).map_or([0, 0, all.0, all.1], |s| s.area);
            let (i, deep) = match side {
                0 => (2, s[1] + room),
                1 => (1, all.0 - s[0] - s[2] + room),
                2 => (3, all.1 - s[1] - s[3] + room),
                _ => (0, s[0] + room),
            };
            strut[i] = deep as u32;
            let (from, len) = if side % 2 == 0 { (w.at.0, w.size.0) } else { (w.at.1, w.size.1) };
            (strut[4 + 2 * i], strut[5 + 2 * i]) = (from.max(0) as u32, (from + len - 1).max(0) as u32);
        }
        self.set32(x, a._NET_WM_STRUT, AtomEnum::CARDINAL, &strut[..4]);
        self.set32(x, a._NET_WM_STRUT_PARTIAL, AtomEnum::CARDINAL, &strut);
    }

    pub(super) fn change_panel(&mut self, id: WindowId, p: Panel) {
        let Some(w) = self.win(id) else { return };
        let Role::Panel(old, _) = &mut w.role else { return };
        let (was, xid) = (old.level, w.xid);
        *old = Panel { screen: old.screen, ..p };
        w.configured = true;
        if was != p.level {
            // Window managers only look at this when a window appears.
            let kind = self.kind(&Role::Panel(p, None));
            _ = self.c.unmap_window(xid);
            self.set32(xid, self.a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[kind]);
            self.panel_hints(id, &p);
            _ = self.c.map_window(xid);
        }
        self.place_panels();
    }

    /// Puts all of them where they belong, and closes those whose screen is gone.
    pub(super) fn place_panels(&mut self) {
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let Role::Panel(p, _) = &w.role else { continue };
            let (id, p) = (w.id, *p);
            if p.screen.is_some_and(|s| self.screens.all.iter().all(|m| m.id != s)) {
                self.closing.push(id);
                continue;
            }
            let [x, y, width, height] = self.panel_place(&p, w.own_size, id);
            _ = self.c.configure_window(w.xid, &ConfigureWindowAux::new().x(x).y(y).width(width as u32).height(height as u32));
            let w = &mut self.windows[i];
            if w.size != (width, height) {
                w.configured = true;
            }
            (w.at, w.size) = ((x, y), (width, height));
            self.panel_hints(id, &p);
            self.limits(id);
        }
    }

    // ---- Sizes and states ----

    pub(super) fn resize(&mut self, id: WindowId, width: u32, height: u32) {
        let scale = self.scale;
        let Some(w) = self.win(id) else { return };
        let m = w.popup_margin().unwrap_or(0);
        w.own_size = ((width as i32 - 2 * m).max(1), (height as i32 - 2 * m).max(1));
        match w.role {
            Role::Popup { .. } => {
                (w.size, w.configured) = (w.wanted(scale), true);
                self.move_popup(id);
            }
            Role::Panel(..) => self.place_panels(),
            Role::Top => {
                let ((width, height), xid, free) = (w.wanted(scale), w.xid, !w.state.maximized && !w.state.fullscreen);
                self.limits(id);
                if free {
                    _ = self.c.configure_window(xid, &ConfigureWindowAux::new().width(width as u32).height(height as u32));
                }
            }
        }
    }

    /// Things are to be larger or smaller now.
    pub(super) fn new_scale(&mut self) {
        let all: Vec<_> = self.windows.iter().map(|w| (w.id, w.own_size, w.popup_margin().unwrap_or(0))).collect();
        for (id, (w, h), m) in all {
            self.win(id).unwrap().configured = true;
            self.resize(id, (w + 2 * m) as u32, (h + 2 * m) as u32);
        }
    }

    pub(super) fn configured(&mut self, e: &xproto::ConfigureNotifyEvent) {
        let Some(i) = self.windows.iter().position(|w| w.xid == e.window) else { return };
        let scale = self.scale;
        // Only the window manager's own notes say where on the desktop it is.
        let at = if e.response_type & 0x80 != 0 || e.override_redirect { Some((e.x as i32, e.y as i32)) } else { None };
        let at = at.or_else(|| self.c.translate_coordinates(e.window, self.root, 0, 0).ok()?.reply().ok().map(|r| (r.dst_x as i32, r.dst_y as i32)));
        let w = &mut self.windows[i];
        let moved = at.is_some_and(|at| std::mem::replace(&mut w.at, at) != at);
        let size = (e.width as i32, e.height as i32);
        if !matches!(w.role, Role::Popup { .. }) && std::mem::replace(&mut w.size, size) != size {
            w.configured = true;
            if w.is_top() && !w.state.maximized && !w.state.fullscreen {
                let units = |v: i32| (v as f64 / scale).round() as i32;
                w.own_size = ((units(size.0) - 2 * w.margin).max(1), (units(size.1) - 2 * w.margin - w.bar()).max(1));
            }
        }
        if let Some(v) = w.sync_asked.take() {
            (w.sync_now, w.configured) = (Some(v), true);
        }
        let id = w.id;
        self.screens.moved();
        if moved {
            self.move_popups_of(id);
        }
    }

    pub(super) fn mapped(&mut self, window: Window, on: bool) {
        let Some(w) = self.windows.iter_mut().find(|w| w.xid == window) else { return };
        w.mapped = on;
        w.appear();
        let id = w.id;
        self.screens.moved();
        if !on {
            // Nobody closes menus of a window that is not there.
            let of: Vec<_> = self.windows.iter().filter(|w| matches!(w.role, Role::Popup { parent, .. } if parent == id)).map(|w| w.id).collect();
            self.closing.extend(of);
            return;
        }
        let before = || self.c.get_input_focus().ok()?.reply().ok().map(|r| r.focus);
        if let Role::Panel(Panel { keys: PanelKeys::Always, .. }, None) = w.role {
            let old = before();
            if let Some(Win { role: Role::Panel(_, before), .. }) = self.win(id) {
                *before = old;
            }
            _ = self.c.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
        }
    }

    pub(super) fn read_state(&mut self, id: WindowId) {
        let Some(w) = self.windows.iter().find(|w| w.id == id && w.is_top()) else { return };
        let (all, edges) = (self.get(w.xid, self.a._NET_WM_STATE).unwrap_or_default(), self.get(w.xid, self.a._GTK_EDGE_CONSTRAINTS));
        let edges = edges.and_then(|e| e.first().copied()).unwrap_or(0);
        let has = |a: Atom| all.contains(&a);
        let (max, full) = (has(self.a._NET_WM_STATE_MAXIMIZED_VERT) && has(self.a._NET_WM_STATE_MAXIMIZED_HORZ), has(self.a._NET_WM_STATE_FULLSCREEN));
        let hidden = has(self.a._NET_WM_STATE_HIDDEN);
        let w = self.win(id).unwrap();
        let old = w.state;
        (w.state.maximized, w.state.fullscreen, w.state.tiled) = (max, full, [0, 2, 4, 6].map(|b| edges >> b & 1 == 1));
        w.hidden = hidden;
        w.appear();
        w.configured |= w.state != old;
    }
    pub(super) fn set_active(&mut self, id: WindowId, on: bool) {
        if let Some(w) = self.win(id).filter(|w| w.is_top()) {
            w.configured |= std::mem::replace(&mut w.state.active, on) != on;
        }
    }

    pub(super) fn set_state(&mut self, id: WindowId, on: bool, what: [Atom; 2]) {
        if let Some(x) = self.win(id).filter(|w| w.is_top()).map(|w| w.xid) {
            self.tell_wm(x, self.a._NET_WM_STATE, [on as u32, what[0], what[1], 1, 0]);
        }
    }
    pub(super) fn toggle_maximize(&mut self, id: WindowId) {
        let on = self.win(id).is_some_and(|w| w.state.maximized);
        self.set_state(id, !on, [self.a._NET_WM_STATE_MAXIMIZED_VERT, self.a._NET_WM_STATE_MAXIMIZED_HORZ]);
    }
    pub(super) fn minimize(&mut self, id: WindowId) {
        if let Some(x) = self.win(id).filter(|w| w.is_top()).map(|w| w.xid) {
            self.tell_wm(x, self.a.WM_CHANGE_STATE, [3, 0, 0, 0, 0]);
        }
    }
    pub(super) fn activate(&mut self, id: WindowId, time: Option<u32>) {
        let ours = self.keys_in.and_then(|k| self.win(k)).map_or(0, |w| w.xid);
        if let Some(x) = self.win(id).filter(|w| w.is_top()).map(|w| w.xid) {
            // Brings it back if it was minimised.
            _ = self.c.map_window(x);
            self.tell_wm(x, self.a._NET_ACTIVE_WINDOW, [1, time.unwrap_or(self.time), ours, 0, 0]);
        }
    }

    pub(super) fn close(&mut self, driver: &mut Driver, id: WindowId) {
        while let Some(p) = self.windows.iter().rev().find(|w| matches!(w.role, Role::Popup { parent, .. } if parent == id)).map(|w| w.id) {
            self.close(driver, p);
        }
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        // The renderer lets go of the window before it disappears.
        driver.close(id);
        let w = self.windows.remove(i);
        if let Some(c) = w.sync {
            _ = self.c.sync_destroy_counter(c);
        }
        if let Role::Panel(_, Some(before)) = w.role {
            _ = self.c.set_input_focus(InputFocus::POINTER_ROOT, before, x11rb::CURRENT_TIME);
        }
        _ = self.c.destroy_window(w.xid);
        if self.pointer_in == Some(id) {
            self.pointer_lost();
        }
        self.regrab();
        self.keys_in = self.keys_in.filter(|p| *p != id);
        self.fingers.forget(id);
        self.forget_text(id);
        self.forget_drag(id);
        self.refocus();
        self.focus_told = self.focus_told.filter(|p| *p != id);
        self.events.retain(|e| e.0 != id);
        if matches!(w.role, Role::Panel(..)) {
            // The others may have more room now.
            self.place_panels();
        }
    }

    /// Tells the driver about new sizes and states. The next frame shows them.
    pub(super) fn settle(&mut self, driver: &mut Driver) -> Result<(), String> {
        for i in 0..self.windows.len() {
            let (scale, compositor) = (self.scale, self.has.compositor);
            let w = &self.windows[i];
            let solid = driver.is_solid(w.id) && !w.state.needs_frame && w.popup_margin().is_none_or(|m| m == 0);
            if !w.ready || (!w.configured && solid == w.solid) {
                continue;
            }
            let mut w = self.windows.remove(i);
            self.fit_state(&mut w);
            (w.configured, w.solid) = (false, solid);
            if w.told.is_none() {
                driver.set_raw(w.id, self.raw(&w));
            }
            if w.told != Some(w.state) {
                w.told = Some(w.state);
                driver.input(w.id, Input::State(w.state));
            }
            let now = w.popup_margin().unwrap_or(w.state.margin() as i32);
            let before = std::mem::replace(&mut w.margin, now);
            if std::mem::take(&mut w.refit) && w.is_top() && w.margin != before && !w.state.maximized && !w.state.fullscreen {
                // What is inside stays where it is, and as large.
                let d = px(w.margin, scale) - px(before, scale);
                let (x, y, width, height) = (w.at.0 - d, w.at.1 - d, w.size.0 + 2 * d, w.size.1 + 2 * d);
                _ = self.c.configure_window(w.xid, &ConfigureWindowAux::new().x(x).y(y).width(width as u32).height(height as u32));
            }
            let [m, _, width, height] = w.inner(scale);
            let through = matches!(&w.role, Role::Panel(p, _) if p.click_through);
            let shaped = m > 0 || through;
            if self.has.shape && (shaped || w.shaped) {
                w.shaped = shaped;
                // Shadows let clicks through, except close to the edge, where the window is resized.
                let reach = if m > 0 && w.popup_margin().is_none() { px(8, scale).min(m) } else { 0 };
                let all = [rect([m - reach, m - reach, width + 2 * reach, height + 2 * reach])];
                let input: &[Rectangle] = if through { &[] } else { &all };
                _ = self.c.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, w.xid, 0, 0, input);
                // Where nothing can be see-through, the shadow is cut off.
                if m > 0 && !compositor {
                    _ = self.c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, w.xid, 0, 0, &rounded([m, m, width, height], px(9, scale)));
                } else {
                    _ = self.c.shape_mask(SO::SET, SK::BOUNDING, w.xid, 0, 0, x11rb::NONE);
                }
            }
            let inner = [m, m, width, height].map(|v| v as u32);
            if w.clear {
                // The desktop does not have to draw what is behind.
                self.set32(w.xid, self.a._NET_WM_OPAQUE_REGION, AtomEnum::CARDINAL, if solid { &inner } else { &[] });
            }
            if w.frosted {
                self.set32(w.xid, self.a._KDE_NET_WM_BLUR_BEHIND_REGION, AtomEnum::CARDINAL, &inner);
            }
            if w.is_top() && w.state.needs_frame {
                self.set32(w.xid, self.a._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL, &[m as u32; 4]);
            }
            let units = |v: i32| (v as f64 / scale) as f32;
            let r = driver.set_size(w.id, units(w.size.0), units(w.size.1), scale as f32);
            self.windows.insert(i, w);
            r?;
        }
        Ok(())
    }

    // ---- What the window manager does with the pointer ----

    /// 0 to 7: the edges from the top left clockwise. 8: moves it.
    fn move_or_resize(&mut self, id: WindowId, how: u32) {
        let Some(x) = self.win(id).filter(|w| w.is_top()).map(|w| w.xid) else { return };
        if !self.has.wm.contains(&self.a._NET_WM_MOVERESIZE) {
            return;
        }
        // It cannot take the pointer as long as the press belongs to us.
        self.ungrab();
        self.tell_wm(x, self.a._NET_WM_MOVERESIZE, [self.root_at.0 as u32, self.root_at.1 as u32, how, 1, 1]);
        self.pointer_gone(id);
    }
    pub(super) fn move_window(&mut self, id: WindowId) {
        self.move_or_resize(id, 8);
    }
    pub(super) fn resize_from(&mut self, id: WindowId, e: Edge) {
        self.move_or_resize(id, match e {
            Edge::TopLeft => 0,
            Edge::Top => 1,
            Edge::TopRight => 2,
            Edge::Right => 3,
            Edge::BottomRight => 4,
            Edge::Bottom => 5,
            Edge::BottomLeft => 6,
            Edge::Left => 7,
        });
    }
    pub(super) fn window_menu(&mut self, id: WindowId, x: f32, y: f32) {
        let scale = self.scale;
        let Some((xid, at)) = self.win(id).filter(|w| w.is_top()).map(|w| (w.xid, w.at)) else { return };
        if self.has.wm.contains(&self.a._GTK_SHOW_WINDOW_MENU) {
            self.ungrab();
            let v = |at: i32, v: f32| (at + (v as f64 * scale).round() as i32) as u32;
            self.tell_wm(xid, self.a._GTK_SHOW_WINDOW_MENU, [self.devices.pointer as u32, v(at.0, x), v(at.1, y), 0, 0]);
            self.pointer_gone(id);
        }
    }

    // ---- Title bars the app draws ----

    /// Returns whether the press belongs to the title bar and not to the app.
    pub(super) fn press_title_bar(&mut self, id: WindowId, (x, y): (f32, f32), left: bool) -> bool {
        if !self.windows.iter().any(|w| w.id == id && drags(&w.zones, x, y)) {
            return false;
        }
        if !left {
            self.window_menu(id, x, y);
        } else if self.title_bar.press(id, x, y) {
            self.toggle_maximize(id);
        }
        true
    }
    pub(super) fn drag_title_bar(&mut self, x: f32, y: f32) -> bool {
        let Some(far) = self.title_bar.drag(x, y) else { return false };
        if let Some(id) = far {
            self.move_window(id);
        }
        true
    }
}

impl Win {
    /// Whether it can be seen has changed.
    fn appear(&mut self) {
        let on = self.mapped && !self.hidden;
        if std::mem::replace(&mut self.ready, on) != on {
            (self.configured, self.asked) = (on, None);
            self.shown &= on;
        }
    }
}

/// What is left of an area when something at one of its sides takes some of it.
fn without([x, y, w, h]: [i32; 4], side: usize, room: i32) -> [i32; 4] {
    match side {
        0 => [x, y + room, w, h - room],
        1 => [x, y, w - room, h],
        2 => [x, y, w, h - room],
        _ => [x + room, y, w - room, h],
    }
}

/// Where a panel is in an area, from its edges and margins. Its own size is in units.
fn panel_spot(p: &Panel, own: (i32, i32), area: [i32; 4], scale: f64) -> [i32; 4] {
    let [top, right, bottom, left] = p.margin.map(|m| (m as f64 * scale).round() as i32);
    let one = |from: i32, len: i32, size: i32, (start, end): (bool, bool), (ms, me): (i32, i32)| match (start, end) {
        (true, true) => (from + ms, (len - ms - me).max(1)),
        (true, false) => (from + ms, size),
        (false, true) => (from + len - me - size, size),
        (false, false) => (from + (len - size) / 2, size),
    };
    let (x, w) = one(area[0], area[2], px(own.0, scale).max(1), (p.edges.left, p.edges.right), (left, right));
    let (y, h) = one(area[1], area[3], px(own.1, scale).max(1), (p.edges.top, p.edges.bottom), (top, bottom));
    [x, y, w, h]
}

/// Where a popup of this size goes next to `a` (x, y, width, height): on its side if there is room, otherwise on the
/// other one, and always on the screen.
fn spot(a: [i32; 4], (w, h): (i32, i32), side: Side, align: Align, area: [i32; 4]) -> (i32, i32) {
    let along = |from: i32, len: i32, size: i32| match align {
        Align::Center => from + (len - size) / 2,
        Align::End => from + len - size,
        _ => from,
    };
    let across = |from: i32, len: i32, size: i32, after: bool, start: i32, room: i32| {
        let (one, other) = if after { (from + len, from - size) } else { (from - size, from + len) };
        let fits = |v: i32| v >= start && v + size <= start + room;
        if fits(one) || !fits(other) { one } else { other }
    };
    let (x, y) = match side {
        Side::Below | Side::Above => (along(a[0], a[2], w), across(a[1], a[3], h, side == Side::Below, area[1], area[3])),
        Side::Right | Side::Left => (across(a[0], a[2], w, side == Side::Right, area[0], area[2]), along(a[1], a[3], h)),
    };
    let slide = |v: i32, size: i32, start: i32, room: i32| v.min(start + room - size).max(start);
    (slide(x, w, area[0], area[2]), slide(y, h, area[1], area[3]))
}

/// An area with its corners cut off, row by row.
fn rounded([x, y, w, h]: [i32; 4], radius: i32) -> Vec<Rectangle> {
    let n = radius.min(w / 2).min(h / 2);
    let inset = |row: i32| {
        let up = n as f64 - row as f64 - 0.5;
        (n as f64 - ((n * n) as f64 - up * up).max(0.0).sqrt()).round() as i32
    };
    let row = |i: i32, y: i32| rect([x + inset(i), y, w - 2 * inset(i), 1]);
    (0..n).map(|i| row(i, y + i)).chain([rect([x, y + n, w, h - 2 * n])]).chain((0..n).rev().map(|i| row(i, y + h - 1 - i))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Edges;

    const SCREEN: [i32; 4] = [100, 0, 1000, 800];

    #[test]
    fn popups_go_where_there_is_room() {
        let s = |a, side, align| spot(a, (200, 100), side, align, SCREEN);
        assert_eq!(s([300, 300, 80, 20], Side::Below, Align::Start), (300, 320));
        assert_eq!(s([300, 300, 80, 20], Side::Below, Align::End), (180, 320));
        assert_eq!(s([300, 300, 80, 20], Side::Above, Align::Center), (240, 200));
        assert_eq!(s([300, 300, 80, 20], Side::Right, Align::Start), (380, 300));
        // To the other side, and along the edge.
        assert_eq!(s([300, 750, 80, 20], Side::Below, Align::Start), (300, 650));
        assert_eq!(s([1050, 300, 40, 20], Side::Right, Align::Start), (850, 300));
        assert_eq!(s([1050, 300, 40, 20], Side::Below, Align::Start), (900, 320));
        assert_eq!(s([90, 300, 40, 20], Side::Below, Align::End), (100, 320));
        // Larger than the screen: its beginning is what counts.
        assert_eq!(spot([300, 300, 1, 1], (2000, 900), Side::Below, Align::Center, SCREEN), (100, 0));
    }

    #[test]
    fn panels_belong_to_edges() {
        let p = |edges, margin| Panel { edges, margin, ..Default::default() };
        let at = |p: &Panel, scale| panel_spot(p, (300, 40), SCREEN, scale);
        assert_eq!(at(&p(Edges::TOP_BAR, [0.0; 4]), 1.0), [100, 0, 1000, 40]);
        assert_eq!(at(&p(Edges::BOTTOM_BAR, [0.0, 10.0, 5.0, 10.0]), 2.0), [120, 710, 960, 80]);
        assert_eq!(at(&p(Edges::default(), [0.0; 4]), 1.0), [450, 380, 300, 40]);
        assert_eq!(at(&p(Edges { bottom: true, right: true, ..Default::default() }, [0.0, 7.0, 3.0, 0.0]), 1.0), [793, 757, 300, 40]);
        assert_eq!(without(without(SCREEN, 0, 40), 3, 10), [110, 40, 990, 760]);
    }

    #[test]
    fn shadows_do_not_count() {
        assert_eq!((px(28, 1.5), px(-3, 1.5), px(1, 1.25)), (42, -5, 1));
    }
}
