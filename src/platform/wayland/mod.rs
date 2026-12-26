//! Wayland: the loop that draws when the driver says so, and what connects it to the desktop.
//!
//! The desktop's events only write into `State`. The loop reads it afterwards, in one place, so everything that
//! happens to a window has a clear order: input, then sizes, then what the app asked for, then the next frame.

mod cursor;
mod data;
mod ime;
mod keyboard;
mod panel;
mod pointer;
mod screens;
mod window;

use crate::{
    app::{AppEvent, Wake, WindowKind, WindowOptions},
    driver::{Driver, renderers::StandIn},
    input::{Input, PointerButton},
    platform::linux_portal,
    render::{Renderer, soft::Soft, vulkan::Gpu},
    scene::{Request, WindowId},
};
use data::{Data, Payload, Want};
use screens::Screen;
use std::{
    ffi::c_void,
    os::fd::{AsFd, AsRawFd},
    sync::mpsc::{Sender, SyncSender},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_callback, wl_compositor, wl_data_device_manager, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm, wl_touch},
};
use wayland_protocols::{
    ext::background_effect::v1::client::ext_background_effect_manager_v1 as effects,
    wp::{
        cursor_shape::v1::client::{wp_cursor_shape_device_v1 as shape_device, wp_cursor_shape_manager_v1 as shape_manager},
        fractional_scale::v1::client::wp_fractional_scale_manager_v1 as scale_manager,
        pointer_gestures::zv1::client::{zwp_pointer_gesture_pinch_v1 as pinch, zwp_pointer_gestures_v1 as gestures},
        presentation_time::client::{wp_presentation, wp_presentation_feedback},
        primary_selection::zv1::client::zwp_primary_selection_device_manager_v1 as primary,
        text_input::zv3::client::zwp_text_input_manager_v3 as text_input,
        viewporter::client::wp_viewporter,
    },
    xdg::{
        activation::v1::client::xdg_activation_v1 as activation,
        decoration::zv1::client::zxdg_decoration_manager_v1 as deco_manager,
        foreign::zv2::client::zxdg_exporter_v2 as exporter,
        shell::client::xdg_wm_base,
        toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1 as icon_manager,
        xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;
use window::{For, TitleBar, Win};

type Qh = QueueHandle<State>;

/// What the desktop offers. Everything but the first two may be missing.
struct Globals {
    compositor: wl_compositor::WlCompositor,
    wm: xdg_wm_base::XdgWmBase,
    seat: Option<wl_seat::WlSeat>,
    shm: Option<wl_shm::WlShm>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    scales: Option<scale_manager::WpFractionalScaleManagerV1>,
    decos: Option<deco_manager::ZxdgDecorationManagerV1>,
    presentation: Option<wp_presentation::WpPresentation>,
    shapes: Option<shape_manager::WpCursorShapeManagerV1>,
    gestures: Option<gestures::ZwpPointerGesturesV1>,
    data: Option<wl_data_device_manager::WlDataDeviceManager>,
    primary: Option<primary::ZwpPrimarySelectionDeviceManagerV1>,
    activation: Option<activation::XdgActivationV1>,
    exporter: Option<exporter::ZxdgExporterV2>,
    effects: Option<effects::ExtBackgroundEffectManagerV1>,
    icons: Option<icon_manager::XdgToplevelIconManagerV1>,
    screens: Option<ZxdgOutputManagerV1>,
    layers: Option<ZwlrLayerShellV1>,
}

/// What events write into; the loop reads it afterwards.
struct State {
    conn: Connection,
    qh: Qh,
    g: Globals,
    app: Sender<AppEvent>,
    windows: Vec<Win>,
    events: Vec<(WindowId, Input)>,
    frames: Vec<(WindowId, Instant)>,
    refresh: Vec<(WindowId, Duration)>,
    screens: Vec<Screen>,
    screens_changed: bool,
    /// Popups the user or the desktop closed.
    closing: Vec<WindowId>,

    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    touch: Option<wl_touch::WlTouch>,
    shape: Option<shape_device::WpCursorShapeDeviceV1>,
    pinch: Option<pinch::ZwpPointerGesturePinchV1>,
    pinch_scale: f64,
    /// Windows the pointer and the keyboard are in.
    pointer_in: Option<WindowId>,
    keys_in: Option<WindowId>,
    /// The window that was told it has the keyboard: a menu, or the same as above.
    focus_told: Option<WindowId>,
    pointer_serial: u32,
    /// Numbers of the newest press and of the newest event, which the desktop wants to see for some requests.
    press_serial: u32,
    serial: u32,
    pointer_at: (f32, f32),
    /// Buttons the app was told are down.
    held: Vec<PointerButton>,
    on_edge: Option<crate::scene::Edge>,
    axis: pointer::Axis,
    fingers: super::touch::Touch,
    /// What came in since the loop last looked.
    raw_fingers: Vec<super::touch::Raw>,
    title_bar: TitleBar,
    cursors: cursor::Cursors,
    keys: keyboard::Keys,
    ime: ime::Method,
    data: Data,
}

/// Wakes the loop from another thread.
struct WakeFd(i32);
impl WakeFd {
    fn new() -> Self {
        WakeFd(unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) })
    }
    fn handle(&self) -> Wake {
        let fd = self.0;
        Wake::new(move || {
            let one = 1u64;
            unsafe { libc::write(fd, &one as *const u64 as *const c_void, 8) };
        })
    }
    fn clear(&self) {
        let mut n = 0u64;
        unsafe { libc::read(self.0, &mut n as *mut u64 as *mut c_void, 8) };
    }
}

impl State {
    fn push(&mut self, id: Option<WindowId>, ev: Input) {
        if let Some(id) = id {
            self.events.push((id, ev));
        }
    }

    /// Does what the app asked for, or puts it off: a popup waits until its parent is on screen, and everything
    /// that is asked of the popup waits with it.
    fn order(&mut self, driver: &mut Driver, r: Request, later: &mut Vec<Request>) {
        let waits = |id: WindowId| later.iter().any(|l| matches!(l, Request::Open(w, _) if *w == id));
        match &r {
            Request::Close(id) => {
                // The windows that go with it, or go without ever having been there.
                let mut gone = vec![*id];
                while let Some(i) = later.iter().position(|l| matches!(l, Request::Open(w, o) if gone.contains(w) || matches!(o.kind, WindowKind::Popup { parent, .. } if gone.contains(&parent)))) {
                    let Request::Open(w, _) = later.remove(i) else { unreachable!() };
                    later.retain(|l| l.window() != Some(w));
                    gone.push(w);
                    _ = self.app.send(AppEvent::Closed(w));
                }
            }
            Request::Open(_, WindowOptions { kind: WindowKind::Popup { parent, .. }, .. }) if waits(*parent) => return later.push(r),
            _ if r.window().is_some_and(waits) => return later.push(r),
            _ => {}
        }
        later.extend(self.request(driver, r));
    }

    /// Does what the app asked for. Returns what has to wait.
    fn request(&mut self, driver: &mut Driver, r: Request) -> Option<Request> {
        let top = |s: &State, id: WindowId| s.windows.iter().find(|w| w.id == id).and_then(|w| w.top().cloned());
        match r {
            Request::Open(id, o) => {
                if !self.open(driver, id, &o) {
                    return Some(Request::Open(id, o));
                }
            }
            Request::Close(id) => self.close(driver, id),
            Request::Title(id, t) => _ = top(self, id).map(|w| w.set_title(wire(&t))),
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
            Request::Activate(id) => match linux_portal::TOKEN.lock().unwrap().take() {
                Some(t) => self.activate(id, Some(t)),
                None => self.token(For::Window(id)),
            },
            Request::Minimize(id) => _ = top(self, id).map(|w| w.set_minimized()),
            Request::ToggleMaximize(id) => self.toggle_maximize(id),
            Request::Fullscreen(id, on) => _ = top(self, id).map(|t| if on { t.set_fullscreen(None) } else { t.unset_fullscreen() }),
            Request::OpenUrl(u) => self.token(For::Url(u)),
            Request::CopyText(t) => self.copy(Payload::text(&t)),
            Request::CopyImage(i) => self.copy(Payload::image(i)),
            Request::CopySelection(t) => self.select(&t),
            Request::PasteText(id) => self.paste(id, Want::Text, false),
            Request::PasteImage(id) => self.paste(id, Want::Image, false),
            Request::PasteSelection(id) => self.paste(id, Want::Text, true),
            Request::StartDrag(id, d) => self.start_drag(id, d),
            Request::AcceptDrag(_, yes) => self.accept_drag(yes),
            Request::Ime(id, at) => self.text_place(id, at),
            Request::ImeText(id, around) => self.text_around(id, around),
            Request::Export(id, to) => self.export(id, to),
        }
        None
    }
}

pub(crate) fn run(mut driver: Driver, opts: WindowOptions, wake_out: SyncSender<Wake>) -> Result<(), String> {
    let wake = WakeFd::new();
    _ = wake_out.send(wake.handle());
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
    driver.step("connected");
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    driver.step("desktop known");
    let qh = queue.handle();
    let need = |e: wayland_client::globals::BindError| format!("the desktop lacks something Hayai needs: {e}");
    let g = Globals {
        compositor: globals.bind(&qh, 4..=6, ()).map_err(need)?,
        wm: globals.bind(&qh, 1..=6, ()).map_err(need)?,
        seat: globals.bind(&qh, 5..=9, ()).ok(),
        shm: globals.bind(&qh, 1..=1, ()).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        scales: globals.bind(&qh, 1..=1, ()).ok(),
        decos: globals.bind(&qh, 1..=1, ()).ok(),
        presentation: globals.bind(&qh, 1..=1, ()).ok(),
        shapes: globals.bind(&qh, 1..=1, ()).ok(),
        gestures: globals.bind(&qh, 1..=1, ()).ok(),
        data: globals.bind(&qh, 1..=3, ()).ok(),
        primary: globals.bind(&qh, 1..=1, ()).ok(),
        activation: globals.bind(&qh, 1..=1, ()).ok(),
        exporter: globals.bind(&qh, 1..=1, ()).ok(),
        effects: globals.bind(&qh, 1..=1, ()).ok(),
        icons: globals.bind(&qh, 1..=1, ()).ok(),
        screens: globals.bind(&qh, 1..=3, ()).ok(),
        layers: globals.bind(&qh, 1..=4, ()).ok(),
    };
    let mut data = Data::default();
    let mut ime = ime::Method::default();
    if let Some(seat) = &g.seat {
        data.device = g.data.as_ref().map(|m| m.get_data_device(seat, &qh, ()));
        data.primary = g.primary.as_ref().map(|m| m.get_device(seat, &qh, ()));
        ime.input = globals.bind::<text_input::ZwpTextInputManagerV3, _, _>(&qh, 1..=1, ()).ok().map(|m| m.get_text_input(seat, &qh, ()));
    }
    let mut st = State {
        conn: conn.clone(), qh: qh.clone(), g, app: driver.app(), windows: vec![], events: vec![], frames: vec![], refresh: vec![],
        screens: vec![], screens_changed: false, closing: vec![], pointer: None, keyboard: None, touch: None, shape: None, pinch: None,
        pinch_scale: 1.0, pointer_in: None, keys_in: None, focus_told: None, pointer_serial: 0, press_serial: 0, serial: 0, pointer_at: (0.0, 0.0),
        held: vec![], on_edge: None, axis: Default::default(), fingers: Default::default(), raw_fingers: vec![],
        title_bar: Default::default(), cursors: Default::default(), keys: keyboard::Keys::new(wake.handle()), ime, data,
    };
    globals.contents().with_list(|l| l.iter().filter(|g| g.interface == "wl_output").for_each(|g| st.screen_added(globals.registry(), g.name, g.version)));
    let soft = st.g.shm.clone().map(|shm| {
        let conn = conn.clone();
        Box::new(move || Box::new(Soft::on_wayland(conn.clone(), shm.clone())) as Box<dyn Renderer>) as StandIn
    });
    driver.start(soft, || Ok(Box::new(Gpu::new()?)), wake.handle())?;
    st.open(&mut driver, WindowId(0), &opts);
    // Whoever started the app may have left a note that lets it come to the front.
    let mut token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    let mut later: Vec<Request> = vec![];

    loop {
        // ---- Wait until there is something to do. Idle means asleep, not polling. ----
        let next = st.windows.iter().filter(|w| w.ready).filter_map(|w| driver.due(w.id)).chain(st.keys.due()).chain(st.fingers.due()).min();
        let timeout = next.map(|t| t.saturating_duration_since(Instant::now()));
        // A desktop that is busy may not take everything at once.
        let full = matches!(conn.flush(), Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock);
        if queue.dispatch_pending(&mut st).map_err(lost)? == 0 {
            if let Some(guard) = queue.prepare_read() {
                let mut fds = [
                    libc::pollfd { fd: conn.as_fd().as_raw_fd(), events: if full { libc::POLLIN | libc::POLLOUT } else { libc::POLLIN }, revents: 0 },
                    libc::pollfd { fd: wake.0, events: libc::POLLIN, revents: 0 },
                ];
                let ts = timeout.map(|t| libc::timespec { tv_sec: t.as_secs() as _, tv_nsec: t.subsec_nanos() as _ });
                unsafe { libc::ppoll(fds.as_mut_ptr(), 2, ts.as_ref().map_or(std::ptr::null(), |t| t), std::ptr::null()) };
                if fds[0].revents & !libc::POLLOUT != 0 {
                    // The desktop itself is gone: end instead of spinning.
                    if let Err(wayland_client::backend::WaylandError::Io(e)) = guard.read() {
                        if e.kind() != std::io::ErrorKind::WouldBlock {
                            return Err(lost(e));
                        }
                    }
                }
                if fds[1].revents != 0 {
                    wake.clear();
                }
            }
            queue.dispatch_pending(&mut st).map_err(lost)?;
        }

        // ---- What happened ----
        driver.check_gpu()?;
        for (id, d) in st.refresh.drain(..) {
            driver.set_period(id, d);
        }
        for (id, t) in st.frames.drain(..) {
            driver.vsync(id, t);
        }
        driver.screen = st.largest_screen();
        st.tell_screens();
        st.type_keys();
        st.run_touch(&driver);
        for (id, ev) in std::mem::take(&mut st.events) {
            if ev == Input::CloseRequest && st.windows.iter().any(|w| w.id == id && !w.confirm_close) {
                st.close(&mut driver, id);
            } else {
                driver.input(id, ev);
            }
        }
        for id in std::mem::take(&mut st.closing) {
            st.close(&mut driver, id);
        }
        st.settle(&mut driver)?;
        for r in std::mem::take(&mut later).into_iter().chain(driver.pump()?) {
            st.order(&mut driver, r, &mut later);
        }
        // The app may have changed sizes or the background.
        st.settle(&mut driver)?;
        if st.windows.is_empty() {
            driver.finish();
            return Ok(());
        }

        // ---- Draw ----
        let State { windows, g, .. } = &mut st;
        // What has no place yet, or lost it, must not be shown.
        for w in windows.iter_mut().filter(|w| w.ready) {
            let part = driver.roomy(w.id)?;
            let drawn = driver.draw(w.id, &mut || {
                let (width, height) = w.picture();
                match &w.viewport {
                    Some(v) => {
                        v.set_destination(width, height);
                        let (sw, sh) = part.map_or((-1.0, -1.0), |p| (p.0 as f64, p.1 as f64));
                        v.set_source(if part.is_some() { 0.0 } else { -1.0 }, if part.is_some() { 0.0 } else { -1.0 }, sw, sh);
                    }
                    None => w.surface.set_buffer_scale(w.scale as i32),
                }
                w.surface.frame(&qh, w.id);
                if let Some(p) = g.presentation.as_ref().filter(|_| std::mem::take(&mut w.asks_refresh)) {
                    p.feedback(&w.surface, &qh, w.id);
                }
            })?;
            if drawn && !std::mem::replace(&mut w.shown, true) {
                if let (Some(a), Some(t)) = (&g.activation, token.take()) {
                    a.activate(wire(&t), &w.surface);
                }
                // Popups may be waiting for this.
                wake.handle().wake();
            }
        }
    }
}

/// Desktops cut off apps that send longer messages than 4 KB.
const MOST_TEXT: usize = 4000;

/// The beginning of `s`, at most `most` bytes.
fn clip(s: &str, most: usize) -> &str {
    &s[..(0..=s.len().min(most)).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0)]
}

/// Text as the protocol can carry it: not too long, and without zeros, which end a text there.
fn wire(s: &str) -> String {
    clip(s, MOST_TEXT).replace('\0', " ")
}

fn lost(e: impl std::fmt::Display) -> String {
    format!("lost the connection to the desktop: {e}")
}

// ---- Events ----

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &Qh) {
        match e {
            wl_registry::Event::Global { name, interface, version } if interface == "wl_output" => s.screen_added(r, name, version),
            wl_registry::Event::GlobalRemove { name } => s.screen_gone(name),
            _ => {}
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(_: &mut Self, wm: &xdg_wm_base::XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &Qh) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            wm.pong(serial);
        }
    }
}
impl Dispatch<wl_callback::WlCallback, WindowId> for State {
    fn event(s: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, id: &WindowId, _: &Connection, _: &Qh) {
        s.frames.push((*id, Instant::now()));
    }
}
impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, WindowId> for State {
    fn event(s: &mut Self, _: &wp_presentation_feedback::WpPresentationFeedback, e: wp_presentation_feedback::Event, id: &WindowId, _: &Connection, _: &Qh) {
        match e {
            // 0: the screen has no fixed rate.
            wp_presentation_feedback::Event::Presented { refresh, .. } if refresh > 0 => s.refresh.push((*id, Duration::from_nanos(refresh as u64))),
            wp_presentation_feedback::Event::Discarded => _ = s.win(*id).map(|w| w.asks_refresh = true),
            _ => {}
        }
    }
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore effects::ExtBackgroundEffectManagerV1);
delegate_noop!(State: ignore wp_presentation::WpPresentation);
delegate_noop!(State: ignore scale_manager::WpFractionalScaleManagerV1);
delegate_noop!(State: ignore deco_manager::ZxdgDecorationManagerV1);
