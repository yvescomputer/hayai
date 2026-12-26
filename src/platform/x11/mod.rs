//! X11, for desktops without Wayland: the loop that draws when the driver says so, and what connects it to the desktop.
//!
//! Same shape as the Wayland side: events only write into `State`, and the loop reads it afterwards. X has no pixels
//! per unit, so this module counts in pixels and divides by the scale where the driver and the app come in.

mod cursor;
mod data;
mod ime;
mod keyboard;
mod pointer;
mod screens;
mod window;

use crate::{
    app::{AppEvent, WindowKind, WindowOptions},
    driver::{Driver, renderers::StandIn},
    input::{Input, PointerButton},
    platform::{linux_data::{Payload, Want}, linux_frame::TitleBar, linux_keys::Keys, linux_loop::{WakeFd, in_order}, linux_portal, touch},
    render::{Renderer, soft::Soft, vulkan::Gpu},
    scene::{Edge, Request, WindowId},
};
use std::{
    os::fd::{AsFd, AsRawFd},
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};
use window::Win;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        Event,
        present::{self, ConnectionExt as _},
        shape::{self, ConnectionExt as _},
        sync::ConnectionExt as _,
        xfixes::{self, ConnectionExt as _},
        xinput::{self, ConnectionExt as _},
        xproto::{self, Atom, AtomEnum, ConnectionExt as _, EventMask, PropMode, Window},
    },
    wrapper::ConnectionExt as _,
    xcb_ffi::XCBConnection,
};

pub(super) type Conn = Arc<XCBConnection>;

x11rb::atom_manager! {
    pub(super) Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, WM_CHANGE_STATE, WM_CLIENT_LEADER, WM_WINDOW_ROLE, UTF8_STRING, MANAGER, COMPOUND_TEXT,
        _NET_SUPPORTED, _NET_SUPPORTING_WM_CHECK, _NET_WM_PING, _NET_WM_PID, _NET_WM_NAME, _NET_WM_ICON, _NET_WM_USER_TIME, _NET_WM_DESKTOP, _NET_ACTIVE_WINDOW,
        _NET_WM_SYNC_REQUEST, _NET_WM_SYNC_REQUEST_COUNTER, _NET_WM_MOVERESIZE, _NET_WM_OPAQUE_REGION, _NET_STARTUP_ID, _NET_STARTUP_INFO, _NET_STARTUP_INFO_BEGIN,
        _NET_WM_STATE, _NET_WM_STATE_MAXIMIZED_VERT, _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_FULLSCREEN, _NET_WM_STATE_HIDDEN, _NET_WM_STATE_ABOVE, _NET_WM_STATE_BELOW,
        _NET_WM_STATE_STICKY, _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_DOCK, _NET_WM_WINDOW_TYPE_DESKTOP, _NET_WM_WINDOW_TYPE_NOTIFICATION, _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_POPUP_MENU, _NET_WM_WINDOW_TYPE_TOOLTIP, _NET_WM_WINDOW_TYPE_DND, _NET_WM_STRUT, _NET_WM_STRUT_PARTIAL,
        _MOTIF_WM_HINTS, _GTK_FRAME_EXTENTS, _GTK_EDGE_CONSTRAINTS, _GTK_SHOW_WINDOW_MENU, _KDE_NET_WM_BLUR_BEHIND_REGION,
        _XSETTINGS_SETTINGS, _XKB_RULES_NAMES, LIBINPUT_TAPPING: b"libinput Tapping Enabled", SYNAPTICS: b"Synaptics Off",
        CLIPBOARD, CLIPBOARD_MANAGER, SAVE_TARGETS, TARGETS, TIMESTAMP, MULTIPLE, ATOM_PAIR, INCR,
        XdndAware, XdndProxy, XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished, XdndSelection, XdndTypeList, XdndActionCopy,
        XIM_SERVERS, XIM_LOCALES: b"LOCALES", XIM_TRANSPORT: b"TRANSPORT", _XIM_XCONNECT, _XIM_PROTOCOL,
    }
}

/// Which of the things that need not be there are there.
struct Has {
    present: bool,
    shape: bool,
    sync: bool,
    pinch: bool,
    /// The clear parts of windows show what is behind them.
    compositor: bool,
    /// What the window manager can do.
    wm: Vec<Atom>,
    /// It blurs what is behind windows that ask.
    blur: bool,
}

/// The two kinds of windows: like the screen, and with transparency.
struct Visuals {
    solid: (u8, u32),
    clear: Option<(u8, u32)>,
    colormap: u32,
}

/// What events write into; the loop reads it afterwards.
struct State {
    c: Conn,
    a: Atoms,
    has: Has,
    visuals: Visuals,
    screen: usize,
    root: Window,
    /// Whoever owns this mixes the windows into one picture.
    compositor: Atom,
    /// Vulkan drivers read what comes in on threads of their own, and would take events away from a loop that is about
    /// to fall asleep. So they get a line to the server for themselves.
    gpu_line: Conn,
    /// Never shown. Owns what is copied, and stands for the app where a window is asked for.
    hidden: Window,
    app: Sender<AppEvent>,
    windows: Vec<Win>,
    events: Vec<(WindowId, Input)>,
    closing: Vec<WindowId>,
    screens: screens::Screens,
    /// Pixels per unit, the same everywhere.
    scale: f64,

    /// Of the newest event and the newest press. The desktop wants to see them for some requests.
    time: u32,
    press_time: u32,
    devices: pointer::Devices,
    pointer_in: Option<WindowId>,
    pointer_at: (f32, f32),
    /// The same in pixels of the whole desktop.
    root_at: (i32, i32),
    held: Vec<PointerButton>,
    on_edge: Option<Edge>,
    fingers: touch::Touch,
    raw_fingers: Vec<touch::Raw>,
    pinch_scale: f64,
    title_bar: TitleBar,
    /// The popup that gets all clicks, and whether it has the keyboard, too.
    grabbed: Option<(WindowId, bool)>,
    cursors: cursor::Cursors,

    keys: Keys,
    maps: u64,
    keys_in: Option<WindowId>,
    focus_told: Option<WindowId>,
    ime: ime::Method,
    data: data::Data,
}

impl State {
    fn push(&mut self, id: Option<WindowId>, ev: Input) {
        if let Some(id) = id {
            self.events.push((id, ev));
        }
    }

    /// Hands over what happened since the last time.
    fn deliver(&mut self, driver: &mut Driver) {
        for (id, ev) in std::mem::take(&mut self.events) {
            if ev == Input::CloseRequest && self.windows.iter().any(|w| w.id == id && !w.confirm_close) {
                self.close(driver, id);
            } else {
                driver.input(id, ev);
            }
        }
        for id in std::mem::take(&mut self.closing) {
            self.close(driver, id);
        }
    }

    /// Does what the app asked for. Returns what has to wait.
    fn request(&mut self, driver: &mut Driver, r: Request) -> Option<Request> {
        match r {
            Request::Open(id, o) => {
                if !self.open(driver, id, &o) {
                    return Some(Request::Open(id, o));
                }
            }
            Request::Close(id) => self.close(driver, id),
            Request::Title(id, t) => self.set_title(id, &t),
            Request::Cursor(id, c) => {
                if let Some(w) = self.win(id) {
                    w.cursor = c;
                }
                self.show_cursor();
            }
            Request::DragWindow(id) => self.move_window(id),
            Request::ResizeWindow(id, e) => self.resize_from(id, e),
            Request::WindowMenu(id, x, y) => self.window_menu(id, x, y),
            Request::Size(id, w, h) => self.resize(id, w, h),
            Request::Anchor(id, a) => self.move_anchor(id, a),
            Request::Icon(id, i) => self.set_icon(id, &i),
            Request::Panel(id, p) => self.change_panel(id, p),
            Request::Zones(id, z) => _ = self.win(id).map(|w| w.zones = z),
            Request::Activate(id) => {
                // A note from whoever the user clicked in, such as a notification, has the time of the click in it.
                let time = linux_portal::TOKEN.lock().unwrap().take().and_then(|t| time_in(&t));
                self.activate(id, time);
            }
            Request::Minimize(id) => self.minimize(id),
            Request::ToggleMaximize(id) => self.toggle_maximize(id),
            Request::Fullscreen(id, on) => self.set_state(id, on, [self.a._NET_WM_STATE_FULLSCREEN, 0]),
            Request::OpenUrl(u) => {
                // Whoever opens it finds the time of the click in here, and may come to the front.
                let token = format!("hayai-{}_TIME{}", std::process::id(), self.time);
                linux_portal::open_url(u, Some(token).filter(|_| self.time != 0));
            }
            Request::CopyText(t) => self.copy(Payload::text(&t)),
            Request::CopyImage(i) => self.copy(Payload::image(i)),
            Request::CopySelection(t) => self.select(&t),
            Request::Paste(id) => self.paste(id, Want::Any, false),
            Request::PasteText(id) => self.paste(id, Want::Text, false),
            Request::PasteImage(id) => self.paste(id, Want::Image, false),
            Request::PasteSelection(id) => self.paste(id, Want::Text, true),
            Request::StartDrag(id, d) => self.start_drag(id, d),
            Request::AcceptDrag(_, yes) => self.accept_drag(yes),
            Request::Ime(id, at) => self.text_place(id, at),
            Request::ImeText(..) => {}
            Request::Export(id, to) => {
                if let Some(w) = self.win(id).filter(|w| w.is_top()) {
                    _ = to.send(format!("x11:{:x}", w.xid));
                }
            }
        }
        None
    }

    /// Everything the desktop says comes through here.
    fn event(&mut self, driver: &mut Driver, e: Event) {
        if self.ime_event(&e) {
            return;
        }
        match e {
            Event::PresentCompleteNotify(e) if e.kind == present::CompleteKind::NOTIFY_MSC => {
                if let Some(w) = self.windows.iter_mut().find(|w| w.xid == e.window && w.serial == e.serial) {
                    (w.asked, w.refresh) = (None, e.msc);
                    driver.vsync(w.id, instant(e.ust));
                }
            }
            Event::XinputMotion(e) => self.motion(&e),
            Event::XinputButtonPress(e) => self.press(&e, true),
            Event::XinputButtonRelease(e) => self.press(&e, false),
            Event::XinputEnter(e) => self.crossed(&e, true),
            Event::XinputLeave(e) => self.crossed(&e, false),
            Event::XinputKeyPress(e) => self.key(&e, true),
            Event::XinputKeyRelease(e) => self.key(&e, false),
            Event::XinputFocusIn(e) => self.focus(&e, true),
            Event::XinputFocusOut(e) => self.focus(&e, false),
            Event::XinputTouchBegin(e) => self.finger(&e, pointer::Finger::Down),
            Event::XinputTouchUpdate(e) => self.finger(&e, pointer::Finger::Move),
            Event::XinputTouchEnd(e) => self.finger(&e, pointer::Finger::Up),
            Event::XinputGesturePinchBegin(_) => self.pinch_scale = 1.0,
            Event::XinputGesturePinchUpdate(e) => self.pinch(e.scale as f64 / 65536.0),
            Event::XinputHierarchy(_) | Event::XinputDeviceChanged(_) => self.devices = pointer::Devices::new(&self.c, &self.a),
            Event::XkbNewKeyboardNotify(_) | Event::XkbMapNotify(_) => self.load_keys(),
            Event::XkbStateNotify(e) => self.mods(&e),
            Event::XfixesSelectionNotify(_) => self.look_for_compositor(),
            // All there is when the user only splits a screen in two.
            Event::ConfigureNotify(e) if e.window == self.root => self.screens_changed(),
            Event::ConfigureNotify(e) => self.configured(&e),
            Event::MapNotify(e) => self.mapped(e.window, true),
            Event::UnmapNotify(e) => self.mapped(e.window, false),
            // Something covered the window, and nobody remembers what was there.
            Event::Expose(e) if e.count == 0 => if let Some(w) = self.windows.iter_mut().find(|w| w.xid == e.window) {
                crate::render::soft::ximage::lost(w.xid);
                w.settle_again();
            },
            Event::PropertyNotify(e) => {
                self.time = e.time;
                self.property(&e);
            }
            Event::ClientMessage(e) => self.message(&e),
            Event::SelectionRequest(e) => self.asked_for(&e),
            Event::SelectionNotify(e) => self.answered(&e),
            Event::SelectionClear(e) => self.no_longer_ours(&e),
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => self.screens_changed(),
            Event::DestroyNotify(e) if e.window == self.screens.settings => self.watch_settings(),
            _ => {}
        }
    }

    fn property(&mut self, e: &xproto::PropertyNotifyEvent) {
        if e.window == self.root {
            if e.atom == u32::from(AtomEnum::RESOURCE_MANAGER) {
                self.rescale();
            } else if [self.a._NET_SUPPORTED, self.a._NET_SUPPORTING_WM_CHECK, self.a._KDE_NET_WM_BLUR_BEHIND_REGION].contains(&e.atom) {
                self.meet_wm();
            }
        } else if e.window == self.screens.settings {
            self.rescale();
        } else if self.data_property(e) {
        } else if let Some(id) = self.id_of(e.window) {
            if e.atom == self.a._NET_WM_STATE || e.atom == self.a._GTK_EDGE_CONSTRAINTS {
                self.read_state(id);
            }
        }
    }

    fn message(&mut self, e: &xproto::ClientMessageEvent) {
        let d = e.data.as_data32();
        if e.type_ == self.a.MANAGER && e.window == self.root {
            // Somebody took over settings, compositing or input methods.
            self.watch_settings();
            self.look_for_compositor();
        } else if e.type_ == self.a.WM_PROTOCOLS {
            if d[0] == self.a._NET_WM_PING {
                let back = xproto::ClientMessageEvent { window: self.root, ..*e };
                _ = self.c.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, back);
            } else if d[0] == self.a.WM_DELETE_WINDOW {
                self.push(self.id_of(e.window), Input::CloseRequest);
            } else if d[0] == self.a._NET_WM_SYNC_REQUEST {
                if let Some(w) = self.windows.iter_mut().find(|w| w.xid == e.window) {
                    w.sync_asked = Some((d[2], d[3] as i32));
                }
            }
        } else {
            self.drag_message(e.type_, e.window, d);
        }
    }

    /// What the window manager can do, which may be another one now.
    fn meet_wm(&mut self) {
        let list = |w: Window, a: Atom| self.c.get_property(false, w, a, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?.value32().map(|v| v.collect::<Vec<_>>());
        // What a window manager that is gone left behind does not count.
        let check = list(self.root, self.a._NET_SUPPORTING_WM_CHECK).and_then(|w| list(*w.first()?, self.a._NET_SUPPORTING_WM_CHECK));
        self.has.wm = check.and_then(|_| list(self.root, self.a._NET_SUPPORTED)).unwrap_or_default();
        self.has.blur = list(self.root, self.a._KDE_NET_WM_BLUR_BEHIND_REGION).is_some() || self.has.wm.contains(&self.a._KDE_NET_WM_BLUR_BEHIND_REGION);
    }

    fn look_for_compositor(&mut self) {
        let owner = || self.c.get_selection_owner(self.compositor).ok()?.reply().ok();
        let on = owner().is_some_and(|o| o.owner != 0);
        if std::mem::replace(&mut self.has.compositor, on) != on {
            for id in self.windows.iter_mut().map(|w| (w.settle_again(), w.id).1).collect::<Vec<_>>() {
                self.read_state(id);
            }
        }
    }

    /// Sends a message about a window to the window manager.
    fn tell_wm(&self, window: Window, kind: Atom, data: [u32; 5]) {
        let e = xproto::ClientMessageEvent::new(32, window, kind, data);
        _ = self.c.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, e);
    }
    fn set32(&self, w: Window, prop: Atom, kind: impl Into<Atom>, v: &[u32]) {
        _ = self.c.change_property32(PropMode::REPLACE, w, prop, kind, v);
    }
    fn set8(&self, w: Window, prop: Atom, kind: impl Into<Atom>, v: &[u8]) {
        _ = self.c.change_property8(PropMode::REPLACE, w, prop, kind, v);
    }
    fn get(&self, w: Window, prop: Atom) -> Option<Vec<u32>> {
        let r = self.c.get_property(false, w, prop, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
        Some(r.value32()?.collect())
    }

    /// When something is to happen by itself.
    fn due(&self, driver: &Driver) -> Option<Instant> {
        let each = self.windows.iter().filter(|w| w.ready).filter_map(|w| driver.due(w.id));
        let frames = self.windows.iter().filter(|w| w.ready).filter_map(|w| w.asked.map(|t| t + self.patience()));
        each.chain(frames).chain(self.keys.due()).chain(self.fingers.due()).chain(self.devices.due()).chain(self.data.due()).chain(self.ime.due()).min()
    }
    /// How long to wait to be told that the screen has a new picture. Without a clock, one refresh is a good guess.
    fn patience(&self) -> Duration {
        if self.has.present { Duration::from_secs(1) } else { self.screens.fastest() }
    }

    /// Asks to be told about the next refresh of the screen a window is on.
    fn ask_for_frame(&mut self, i: usize) {
        let w = &mut self.windows[i];
        w.serial = w.serial.wrapping_add(1);
        w.asked = Some(Instant::now());
        if self.has.present {
            // One after the last. Without a number, some servers name the current one again and again.
            _ = self.c.present_notify_msc(w.xid, w.serial, w.refresh + 1, 1, 0);
        }
    }
}

/// X counts microseconds of the same clock.
fn instant(us: u64) -> Instant {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    let (now, at) = (Instant::now(), t.tv_sec as i64 * 1_000_000 + t.tv_nsec as i64 / 1000);
    // Some servers have clocks of their own.
    match at - us as i64 {
        ago @ 0..=100_000 => now - Duration::from_micros(ago as u64),
        _ => now,
    }
}

/// The time of the click that a startup note stands for.
fn time_in(token: &str) -> Option<u32> {
    token.rsplit_once("_TIME")?.1.parse().ok()
}

pub(super) fn run(mut driver: Driver, opts: WindowOptions, wake: WakeFd) -> Result<(), String> {
    x11rb::xcb_ffi::load_libxcb().map_err(|e| format!("libxcb is missing: {e}"))?;
    let (c, screen) = XCBConnection::connect(None).map_err(|e| format!("no X display: {e}"))?;
    let c: Conn = Arc::new(c);
    driver.step("connected");
    let failed = |e: &dyn std::fmt::Display| format!("the X server does not answer: {e}");
    for e in [xfixes::X11_EXTENSION_NAME, present::X11_EXTENSION_NAME, shape::X11_EXTENSION_NAME, xinput::X11_EXTENSION_NAME, "RANDR", "XKEYBOARD", "SYNC", "RENDER", "MIT-SHM"] {
        c.prefetch_extension_information(e).map_err(|e| failed(&e))?;
    }
    let a = Atoms::new(&*c).map_err(|e| failed(&e))?.reply().map_err(|e| failed(&e))?;
    let there = |n: &'static str| matches!(c.extension_information(n), Ok(Some(_)));
    if !there(xinput::X11_EXTENSION_NAME) {
        return Err("the X server lacks something Hayai needs: XInput 2".into());
    }
    let xi = c.xinput_xi_query_version(2, 4).map_err(|e| failed(&e))?.reply().map_err(|e| failed(&e))?;
    let present = there(present::X11_EXTENSION_NAME) && c.present_query_version(1, 2).is_ok_and(|r| r.reply().is_ok());
    let has = Has {
        present, shape: there(shape::X11_EXTENSION_NAME), pinch: (xi.major_version, xi.minor_version) >= (2, 4), compositor: false, wm: vec![], blur: false,
        sync: there("SYNC") && c.sync_initialize(3, 1).is_ok_and(|r| r.reply().is_ok()),
    };
    let s = &c.setup().roots[screen];
    let root = s.root;
    let kind = |depth: u8| s.allowed_depths.iter().filter(|d| d.depth == depth).flat_map(|d| &d.visuals)
        .find(|v| v.class == xproto::VisualClass::TRUE_COLOR && (v.red_mask, v.green_mask, v.blue_mask) == (0xFF_0000, 0xFF00, 0xFF)).map(|v| (depth, v.visual_id));
    let solid = kind(24).ok_or("the X server lacks something Hayai needs: 24 bit colours")?;
    let id = || c.generate_id().map_err(|e| failed(&e));
    let visuals = Visuals { solid, clear: kind(32), colormap: id()? };
    if let Some((_, v)) = visuals.clear {
        _ = c.create_colormap(xproto::ColormapAlloc::NONE, visuals.colormap, root, v);
    }
    let hidden = id()?;
    let aux = xproto::CreateWindowAux::new().override_redirect(1).event_mask(EventMask::PROPERTY_CHANGE);
    _ = c.create_window(0, hidden, root, -10, -10, 1, 1, 0, xproto::WindowClass::INPUT_ONLY, 0, &aux);
    // New screens, settings and window managers show up here. Another app may listen for more, so nothing is taken away.
    _ = c.change_window_attributes(root, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY));
    let changes = xinput::EventMask { deviceid: 0, mask: vec![xinput::XIEventMask::HIERARCHY] };
    _ = c.xinput_xi_select_events(root, &[changes]);

    let (gpu_line, _) = XCBConnection::connect(None).map_err(|e| failed(&e))?;
    let compositor = c.intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes()).map_err(|e| failed(&e))?.reply().map_err(|e| failed(&e))?.atom;
    if there(xfixes::X11_EXTENSION_NAME) && c.xfixes_query_version(5, 0).is_ok_and(|r| r.reply().is_ok()) {
        use xfixes::SelectionEventMask as On;
        _ = c.xfixes_select_selection_input(hidden, compositor, On::SET_SELECTION_OWNER | On::SELECTION_WINDOW_DESTROY | On::SELECTION_CLIENT_CLOSE);
    }
    let mut st = State {
        devices: pointer::Devices::new(&c, &a), data: data::Data::new(&c), a, has, visuals, screen, root, compositor, gpu_line: Arc::new(gpu_line), hidden, app: driver.app(), windows: vec![], events: vec![], closing: vec![],
        screens: Default::default(), scale: 1.0, time: 0, press_time: 0, pointer_in: None, pointer_at: (0.0, 0.0), root_at: (0, 0), held: vec![], on_edge: None,
        fingers: Default::default(), raw_fingers: vec![], pinch_scale: 1.0, title_bar: Default::default(), grabbed: None, cursors: Default::default(),
        keys: Keys::new(wake.handle()), maps: 0, keys_in: None, focus_told: None, ime: ime::Method::default(), c: c.clone(),
    };
    st.start_keyboard();
    st.meet_wm();
    st.look_for_compositor();
    st.watch_settings();
    st.screens_changed();
    driver.step("desktop known");
    let soft = {
        let conn = c.clone();
        Box::new(move || Box::new(Soft::on_x11(conn.clone())) as Box<dyn Renderer>) as StandIn
    };
    driver.start(Some(soft), || Ok(Box::new(Gpu::for_x11()?)), wake.handle())?;
    st.open(&mut driver, WindowId(0), &opts);
    let mut later: Vec<Request> = vec![];

    loop {
        // ---- Wait until there is something to do. Idle means asleep, not polling. ----
        let next = st.due(&driver);
        c.flush().map_err(lost)?;
        // The graphics driver talks over the same line, so something may have come in already.
        let mut e = c.poll_for_event().map_err(lost)?;
        if e.is_none() {
            let mut fds = [libc::pollfd { fd: c.as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: wake.0, events: libc::POLLIN, revents: 0 }];
            let ts = next.map(|t| t.saturating_duration_since(Instant::now())).map(|t| libc::timespec { tv_sec: t.as_secs() as _, tv_nsec: t.subsec_nanos() as _ });
            unsafe { libc::ppoll(fds.as_mut_ptr(), 2, ts.as_ref().map_or(std::ptr::null(), |t| t), std::ptr::null()) };
            if fds[1].revents != 0 {
                wake.clear();
            }
            e = c.poll_for_event().map_err(lost)?;
        }
        while let Some(ev) = e {
            st.event(&mut driver, ev);
            e = c.poll_for_event().map_err(lost)?;
        }

        // ---- What happened ----
        driver.check_gpu()?;
        driver.screen = st.screens.largest();
        for i in 0..st.windows.len() {
            if st.windows[i].asked.is_some_and(|t| t.elapsed() >= st.patience()) {
                st.windows[i].asked = None;
                driver.vsync(st.windows[i].id, Instant::now());
            }
        }
        st.follow_screens(&mut driver);
        st.type_keys();
        st.ime_tick();
        st.data_tick();
        st.run_touch(&driver);
        st.deliver(&mut driver);
        st.settle(&mut driver)?;
        for r in std::mem::take(&mut later).into_iter().chain(driver.pump()?) {
            if let Some(r) = in_order(r, &mut later, &st.app) {
                later.extend(st.request(&mut driver, r));
            }
        }
        // Some of it is done at once, such as pasting what the app copied itself.
        st.deliver(&mut driver);
        // The app may have changed sizes or the background.
        st.settle(&mut driver)?;
        if st.windows.is_empty() {
            driver.finish();
            st.leave_clipboard();
            return Ok(());
        }

        // ---- Draw ----
        for i in 0..st.windows.len() {
            let w = &st.windows[i];
            if !w.ready || w.asked.is_some() || !driver.draw(w.id, &mut || ())? {
                continue;
            }
            st.ask_for_frame(i);
            let w = &mut st.windows[i];
            // The window manager waits for this before it shows the new size.
            if let (Some(counter), Some((lo, hi))) = (w.sync, w.sync_now.take()) {
                _ = c.sync_set_counter(counter, x11rb::protocol::sync::Int64 { hi, lo });
            }
            if !std::mem::replace(&mut w.shown, true) {
                // Popups may be waiting for this.
                wake.handle().wake();
            }
        }
    }
}

fn lost(e: impl std::fmt::Display) -> String {
    format!("lost the connection to the desktop: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times_in_startup_notes() {
        assert_eq!(time_in("host-1234-app_TIME98765"), Some(98765));
        assert_eq!((time_in("nothing"), time_in("x_TIMEy")), (None, None));
    }
}
