//! The app thread: runs signals, layout and painting, and sends patches to the render thread.

use crate::{
    clock::mark,
    base::{Color, rgb},
    dev::span,
    driver::Driver,
    input::{Input, WindowState},
    platform,
    reactive::{Scope, Signal, flush, global, scope, waiting},
    scene::*,
    ui::{Align, El, frame, handle_input, settle_focus, ui, update_lists},
};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

/// What sort of window it is.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum WindowKind {
    /// A window of its own.
    #[default]
    Normal,
    /// Belongs to `parent`, sits next to `anchor` (logical x y w h in the parent) and goes away with a click outside.
    Popup {
        /// The window it belongs to.
        parent: WindowId,
        /// What it opens next to: x, y, width and height.
        anchor: [f32; 4],
    },
    /// A bar, dock, wallpaper or notice at the edges of a screen. Linux only: on Wayland desktops with layer shell
    /// (Hyprland, Sway, KDE and most others, but not GNOME) and on X11. Elsewhere it is a window without a title bar.
    Panel(Panel),
}

/// Where a panel is and how it gets along with windows. Change it later with `Request::Panel`.
///
/// ```no_run
/// # use hayai::*;
/// // A bar along the top of the screen, for which windows make room.
/// let bar = Panel { edges: Edges::TOP_BAR, reserve: Reserve::Own, ..Default::default() };
/// run(WindowOptions { height: 32, kind: WindowKind::Panel(bar), ..Default::default() }, || row());
/// ```
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Panel {
    /// What it is above of.
    pub level: Level,
    /// The edges of the screen it holds on to. Between two opposite ones it is as long as there is room, whatever its
    /// size in `WindowOptions` says. Without any it is in the middle.
    pub edges: Edges,
    /// Distance to these edges: top, right, bottom, left.
    pub margin: [f32; 4],
    /// Whether windows leave room for it.
    pub reserve: Reserve,
    /// Whether it gets the keyboard.
    pub keys: PanelKeys,
    /// The screen it is on. Without one the desktop picks one, and again when that screen is gone.
    /// With one it closes together with the screen.
    pub screen: Option<ScreenId>,
    /// Clicks go to what is behind it.
    pub click_through: bool,
}

/// How far up a panel is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    /// Behind everything, like a wallpaper.
    Background,
    /// Above the wallpaper and below windows.
    Bottom,
    /// Above windows, but not above one that fills the screen.
    #[default]
    Top,
    /// Above everything.
    Overlay,
}

/// Edges of a screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub struct Edges {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}
impl Edges {
    /// Along the top, from side to side.
    pub const TOP_BAR: Edges = Edges { top: true, right: true, bottom: false, left: true };
    /// Along the bottom, from side to side.
    pub const BOTTOM_BAR: Edges = Edges { top: false, right: true, bottom: true, left: true };
    /// The whole screen.
    pub const ALL: Edges = Edges { top: true, right: true, bottom: true, left: true };

    /// Whether its width and its height come from the screen.
    #[cfg(target_os = "linux")]
    pub(crate) fn stretch(&self) -> [bool; 2] {
        [self.left && self.right, self.top && self.bottom]
    }
    /// The one edge it belongs to, if there is one: 0 to 3, from the top clockwise.
    #[cfg(target_os = "linux")]
    pub(crate) fn side(&self) -> Option<usize> {
        match (self.top, self.right, self.bottom, self.left) {
            (true, r, false, l) if r == l => Some(0),
            (t, true, b, false) if t == b => Some(1),
            (false, r, true, l) if r == l => Some(2),
            (t, false, b, true) if t == b => Some(3),
            _ => None,
        }
    }
}

/// Whether windows leave room for a panel. They only can for one that belongs to one edge: held there, and by both or
/// none of the edges next to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Reserve {
    /// No, but it stays clear of panels that have room of their own.
    #[default]
    None,
    /// As much as it covers, with its margin.
    Own,
    /// So many logical pixels, for a panel that hides or that reaches over windows.
    Room(u32),
    /// No, and it lies over or under other panels.
    Ignore,
}

/// When a panel gets the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelKeys {
    /// Never.
    #[default]
    Never,
    /// Like a window: when it is clicked.
    OnDemand,
    /// As long as it is there, if the desktop allows it. For launchers and lock screens.
    Always,
}

/// One of the screens in `screens()`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ScreenId(pub(crate) u32);

/// A screen that is plugged in and on.
#[derive(Clone, PartialEq, Debug)]
pub struct Screen {
    /// For `Panel::screen`.
    pub id: ScreenId,
    /// What the desktop calls it, such as `DP-1`.
    pub name: String,
    /// Where it is among the others: x, y, width and height in logical pixels.
    pub area: [f32; 4],
    /// Pixels per logical pixel.
    pub scale: f32,
}

/// The side of its anchor a popup opens on. It goes to the other side when there is no room.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub enum Side {
    #[default]
    Below,
    Above,
    Left,
    Right,
}

/// Where a popup goes and how it behaves.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// Which side of the anchor it opens on.
    pub side: Side,
    /// Which edges line up with the anchor. `Stretch` is the same as `Start`.
    pub align: Align,
    /// Distance to the anchor.
    pub gap: f32,
    /// Takes the keyboard and closes with Escape or a click elsewhere, like a menu. Turn off for tooltips.
    pub grab: bool,
    /// See-through space around the content, for its shadow. Part of the window's size, but not counted when it is
    /// placed, and clicks go through it.
    pub margin: f32,
}
impl Default for Place {
    fn default() -> Self {
        Place { side: Side::Below, align: Align::Start, gap: 0.0, grab: true, margin: 0.0 }
    }
}

/// A picture for the window: `size` x `size` pixels, straight alpha, sRGB.
#[derive(Clone, PartialEq)]
pub struct Icon {
    /// Pixels in each direction.
    pub size: u32,
    /// Red, green, blue and alpha, row by row from the top.
    pub rgba: Arc<[u8]>,
}
impl Icon {
    fn whole(&self) -> bool {
        self.size > 0 && self.rgba.len() as u64 == self.size as u64 * self.size as u64 * 4
    }
}
impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Icon({0}x{0})", self.size)
    }
}

/// A material behind the whole window, made by the system out of what is behind it. It takes the place of the
/// window's background, so leave open what it should fill. Macs have materials of their own that come closest;
/// for glass inside of a window see `El::native`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Backdrop {
    /// Nothing: `background` is all there is.
    #[default]
    None,
    /// Windows 11: the wallpaper, heavily blurred and tinted. For windows that stay open for long.
    Mica,
    /// Windows 11: a stronger tint, for windows with tabs in the title bar.
    MicaAlt,
    /// Windows 11: frosted glass, for windows that come and go.
    Acrylic,
}

/// Everything about a new window. `WindowOptions { title: "Notes".into(), ..Default::default() }`
#[derive(Clone, Debug)]
pub struct WindowOptions {
    /// Shown in the title bar and in lists of windows.
    pub title: String,
    /// Used by the desktop to find the icon and window rules.
    pub app_id: String,
    /// 0 for width or height: as large as the content, and following it.
    pub width: u32,
    /// See `width`.
    pub height: u32,
    /// The user cannot make it smaller than this many logical pixels.
    pub min_size: Option<(u32, u32)>,
    /// Shown behind everything. With alpha below 1 the desktop shows through.
    pub background: Color,
    /// On Linux any of them blurs what is behind, tinted with `background`, where the desktop can do that.
    /// Where the system has no such material, `background` is drawn.
    pub backdrop: Backdrop,
    /// Title bar drawn by the desktop. Turn off to draw your own.
    pub decorations: bool,
    /// macOS, without decorations: how far in the close button sits from the left and the top. The three
    /// buttons then take up about 60 x 14 from there.
    pub traffic_lights: Option<(f32, f32)>,
    /// Whether the user can change its size.
    pub resizable: bool,
    /// Asks the app (`Event::CloseRequest`) instead of closing right away.
    pub confirm_close: bool,
    /// A window of its own, or a popup.
    pub kind: WindowKind,
    /// For popups.
    pub place: Place,
    /// Without one, the desktop finds the icon by `app_id`.
    pub icon: Option<Icon>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        WindowOptions {
            title: "Hayai".into(), app_id: "hayai".into(), width: 1200, height: 800, min_size: None, background: rgb(0x101114), backdrop: Backdrop::None,
            decorations: true, traffic_lights: None, resizable: true, confirm_close: false, kind: WindowKind::Normal,
            place: Place::default(), icon: None,
        }
    }
}

impl WindowOptions {
    /// What a platform can do something with.
    pub(crate) fn sane(mut self) -> Self {
        (self.width, self.height) = (side(self.width), side(self.height));
        self.min_size = self.min_size.map(|(w, h)| (side(w), side(h)));
        self.icon = self.icon.filter(Icon::whole);
        self.place.margin = self.place.margin.clamp(0.0, 1000.0);
        self.place.gap = self.place.gap.clamp(-1000.0, 1000.0);
        if let WindowKind::Panel(p) = &mut self.kind {
            *p = p.sane();
            if cfg!(not(target_os = "linux")) {
                (self.kind, self.decorations) = (WindowKind::Normal, false);
            }
        }
        self
    }
}
impl Panel {
    pub(crate) fn sane(mut self) -> Self {
        self.margin = self.margin.map(|m| if m.is_finite() { m.clamp(-10_000.0, 10_000.0) } else { 0.0 });
        self.reserve = if let Reserve::Room(r) = self.reserve { Reserve::Room(r.min(10_000)) } else { self.reserve };
        self
    }
    /// The room windows have to leave at its side, without its margin. None: it does not care about others either.
    #[cfg(target_os = "linux")]
    pub(crate) fn room(&self, (w, h): (i32, i32)) -> Option<i32> {
        Some(match (self.reserve, self.edges.side()) {
            (Reserve::Ignore, _) => return None,
            (Reserve::None, _) | (_, None) => 0,
            (Reserve::Room(r), _) => r as i32,
            (Reserve::Own, Some(side)) => if side % 2 == 0 { h } else { w },
        })
    }
}

/// Windows larger than any screen only waste memory, or do not work at all.
pub(crate) fn side(v: u32) -> u32 {
    v.clamp(1, 8192)
}

pub(crate) enum AppEvent {
    Resize { window: WindowId, w: f32, h: f32, scale: f32, serial: u32 },
    Input(WindowId, Input),
    Scrolled { layer: LayerId, at: [f64; 2], zoom: f32 },
    Run(Box<dyn FnOnce() + Send>),
    /// A spawned future's waker fired.
    Wake(u64),
    /// A mailbox has queued messages to drain.
    Mailbox(crate::task::Delivery),
    /// The desktop is ready for the next frame.
    Refresh,
    #[cfg(target_os = "linux")]
    Screens(Vec<Screen>),
    Closed(WindowId),
    /// Another renderer took over, which has nothing yet: no content, textures, shaders or glyphs.
    Lost,
}

/// Wakes the render thread from its sleep.
#[derive(Clone)]
pub(crate) struct Wake(Arc<dyn Fn() + Send + Sync>);
impl Wake {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Wake(Arc::new(f))
    }
    pub fn wake(&self) {
        (self.0)()
    }
}

/// Stack of the app thread: as much as the main thread usually has. Layout goes as deep as the tree does.
pub(crate) const STACK: usize = 8 << 20;
static MAIN: OnceLock<Sender<AppEvent>> = OnceLock::new();
/// Name and id of the app, as given with its first window.
pub(crate) static APP: OnceLock<(String, String)> = OnceLock::new();

/// Runs `f` on the app thread. Callable from any thread: this is how background work reports back.
pub fn post(f: impl FnOnce() + Send + 'static) {
    if let Some(s) = reports_to(None) {
        _ = s.send(AppEvent::Run(Box::new(f)));
    }
}

thread_local!(static HOME: RefCell<Option<Sender<AppEvent>>> = const { RefCell::new(None) });

/// The app this thread works for. There can be several only in tests, which then say so with `set`.
pub(crate) fn reports_to(set: Option<Sender<AppEvent>>) -> Option<Sender<AppEvent>> {
    HOME.with(|h| {
        if set.is_some() {
            *h.borrow_mut() = set;
        }
        h.borrow().clone().or_else(|| MAIN.get().cloned())
    })
}

/// Opens a window showing what `build` returns, and runs until the last window is closed.
/// Has to be called on the main thread.
pub fn run(opts: WindowOptions, build: impl FnOnce() -> El + Send + 'static) {
    #[cfg(feature = "dev")]
    let (opts, build) = crate::dev::reload::caught(opts, build);
    let started = Instant::now();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    platform::glibc::few_heaps();
    crate::dev::started();
    crate::clock::trace_from(started);
    let (to_app, events) = channel();
    let (to_window, commits) = channel();
    _ = MAIN.set(to_app.clone());
    _ = APP.set((opts.title.clone(), opts.app_id.clone()));
    let driver = Driver::new(commits, to_app, started);
    // The platform decides how to be woken, so it hands that over before the app can commit.
    let (wake_out, wake_in) = std::sync::mpsc::sync_channel::<Wake>(1);
    let (title, background, size) = (opts.title.clone(), opts.background, (opts.width, opts.height));
    let tight = opts.clone().sane().kind != WindowKind::Normal;
    let (size_out, size_in) = channel();
    watch_for_crashes();
    // For this thread and the app's: both have frames to finish.
    #[cfg(target_os = "linux")]
    crate::platform::linux_sched::short_turns();
    std::thread::Builder::new().name("app".into()).stack_size(STACK).spawn(move || {
        let mut wake = None;
        let app = std::panic::AssertUnwindSafe(|| {
            begin(&title, background, size, tight, build);
            // The first window need not wait for the app, unless that has to say how large it is.
            _ = size_out.send(ui(|u| u.windows[0].follows).map_or(size, |f| f.1));
            app_thread(events, &to_window, &wake_in, &mut wake)
        });
        let end = std::panic::catch_unwind(app);
        // Hanging up tells the windows, which would otherwise stay there without anything happening in them.
        drop((to_window, size_out));
        if let Err(p) = end {
            *CRASH.lock().unwrap() = Some(message(&*p));
            wake.or_else(|| wake_in.recv().ok()).inspect(|w| w.wake());
        }
        // Not to the end of the thread: there the app's own values would be dropped one after the other, and what they do
        // then, such as stopping a timer, may need what is already gone. The process ends with the main thread.
        loop {
            std::thread::park();
        }
    }).unwrap();
    let (width, height) = if size.0 == 0 || size.1 == 0 { size_in.recv().unwrap_or(size) } else { size };
    // Threads the app started may still be busy; the windows are gone, so the process can end.
    let end = platform::run(driver, WindowOptions { width, height, ..opts }.sane(), wake_out);
    crate::files::run_ends();
    crate::dev::ended();
    if let Err(e) = end {
        eprintln!("hayai: {e}");
        if let Some(m) = CRASH.lock().unwrap().take() {
            report(&m);
            std::process::exit(101); // as after any other panic
        }
        std::process::exit(1);
    }
}

/// What the app's own code panicked with.
static CRASH: Mutex<Option<String>> = Mutex::new(None);

fn message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default()
}

/// Programs that end at the first panic have to say so before it is over.
fn watch_for_crashes() {
    if cfg!(panic = "abort") {
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            old(p);
            crate::files::ends_in_time();
            report(&message(p.payload()));
        }));
    }
}

/// Tells the person in front of the screen why the app is gone, if they cannot have read it in a terminal.
fn report(what: &str) {
    use std::io::IsTerminal;
    if !std::io::stderr().is_terminal() {
        let name = APP.get().map_or("The app", |a| &a.0);
        platform::last_words(&format!("{name} has crashed"), what);
    }
}

thread_local!(static SCOPES: RefCell<Vec<(WindowId, Scope)>> = const { RefCell::new(vec![]) });

/// Opens another window. Call on the app thread.
pub fn open_window(opts: WindowOptions, build: impl FnOnce() -> El) -> WindowId {
    let id = ui(|u| u.reserve_window());
    let (root, s) = in_window(id, || scope(build));
    ui(|u| u.open_window(id, root.0, opts));
    SCOPES.with(|v| v.borrow_mut().push((id, s)));
    id
}

thread_local! {
    static HERE: Cell<WindowId> = const { Cell::new(WindowId(0)) };
    /// Kept when a window closes, because others may still look at its signal. Numbers are used again.
    static STATES: RefCell<Vec<(WindowId, Signal<WindowState>)>> = const { RefCell::new(vec![]) };
    /// Only of windows somebody asked about.
    static SIZES: RefCell<Vec<(WindowId, Signal<(f32, f32)>)>> = const { RefCell::new(vec![]) };
    static SCREENS: Cell<Option<Signal<Vec<Screen>>>> = const { Cell::new(None) };
}

/// The window that is being built or that received the event being handled.
pub fn this_window() -> WindowId {
    HERE.get()
}
pub(crate) fn window_changed(id: WindowId, s: WindowState) {
    window_state(id).set(s);
    if let Some(f) = frame(id, s) {
        SCOPES.with(|v| v.borrow_mut().push((id, f)));
    }
}
fn in_window<R>(id: WindowId, f: impl FnOnce() -> R) -> R {
    // Set back even if `f` panics, which live reload survives.
    struct Back(WindowId);
    impl Drop for Back {
        fn drop(&mut self) {
            HERE.set(self.0);
        }
    }
    let _back = Back(HERE.replace(id));
    f()
}

/// Whether the window is active, maximised and so on, kept up to date.
pub fn window_state(id: WindowId) -> Signal<WindowState> {
    if let Some(s) = STATES.with(|s| s.borrow().iter().find(|s| s.0 == id).map(|s| s.1)) {
        return s;
    }
    let s = global(WindowState::default());
    STATES.with(|v| v.borrow_mut().push((id, s)));
    s
}

/// The screens there are, kept up to date. Empty for a moment at the start, and always where there are no panels.
/// For something on every screen, watch it and open a window for each that is new:
///
/// ```no_run
/// # use hayai::*;
/// # fn bar() -> El { row() }
/// let mut has = vec![];
/// effect(move || for s in screens().get() {
///     if !has.contains(&s.id) {
///         has.push(s.id);
///         let bar_there = Panel { edges: Edges::TOP_BAR, screen: Some(s.id), ..Default::default() };
///         open_window(WindowOptions { height: 32, kind: WindowKind::Panel(bar_there), ..Default::default() }, bar);
///     }
/// });
/// ```
pub fn screens() -> Signal<Vec<Screen>> {
    SCREENS.get().unwrap_or_else(|| {
        let s = global(vec![]);
        SCREENS.set(Some(s));
        s
    })
}

/// Its size, kept up to date.
pub(crate) fn size_of(id: WindowId) -> Signal<(f32, f32)> {
    if let Some(s) = SIZES.with(|s| s.borrow().iter().find(|s| s.0 == id).map(|s| s.1)) {
        return s;
    }
    let s = global(ui(|u| u.win(id).map_or((0.0, 0.0), |w| w.size)));
    SIZES.with(|v| v.borrow_mut().push((id, s)));
    s
}

fn tell_sizes(id: WindowId) {
    if let Some(s) = SIZES.with(|s| s.borrow().iter().find(|s| s.0 == id).map(|s| s.1)) {
        s.set(ui(|u| u.win(id).map_or((0.0, 0.0), |w| w.size)));
    }
}

/// How large everything in the app's windows is drawn, see [`set_zoom`]. Follow it to show it in a menu.
pub fn zoom() -> Signal<f32> {
    thread_local!(static ZOOM: Cell<Option<Signal<f32>>> = const { Cell::new(None) });
    // Tests run several apps on one thread, one after the other.
    ZOOM.get().filter(|z| z.alive()).unwrap_or_else(|| {
        let s = global(1.0);
        ZOOM.set(Some(s));
        s
    })
}

/// Draws everything in all windows this many times as large: text, spaces, corners, pictures. A logical pixel of the app is
/// then so many of the desktop's, so a window has room for less, and all stays sharp. For a "text size" setting or Ctrl and +.
///
/// The sizes in `WindowOptions` and `Request::Size` are those of the desktop and stay as they are.
pub fn set_zoom(z: f32) {
    let z = if z.is_finite() { z.clamp(0.2, 8.0) } else { 1.0 };
    if ui(|u| std::mem::replace(&mut u.zoom, z)) == z {
        return;
    }
    let ids: Vec<WindowId> = ui(|u| {
        u.set_zoom(z);
        u.windows.iter().map(|w| w.id).collect()
    });
    crate::a11y::set_zoomed(z);
    ids.into_iter().for_each(tell_sizes);
    zoom().set(z);
}

/// Closes a window at the end of the current event. The app ends with its last one.
pub fn close_window(id: WindowId) {
    request(Request::Close(id));
}

/// Closes all windows at the end of the current event, and with them the app. Nobody is asked, not even windows with
/// `confirm_close`.
pub fn quit() {
    ui(|u| u.windows.iter().map(|w| w.id).collect::<Vec<_>>()).into_iter().for_each(close_window);
}

/// Asks the platform for something, such as the clipboard or a window title.
pub fn request(mut r: Request) {
    match &mut r {
        Request::Size(_, w, h) => (*w, *h) = (side(*w), side(*h)),
        Request::Icon(_, i) if !i.whole() => return,
        Request::Panel(_, p) => *p = p.sane(),
        _ => {}
    }
    if let Request::Title(id, t) = &r {
        let frame = ui(|u| {
            let w = u.win(*id)?;
            let (root, frame) = (w.root, w.frame);
            w.title = t.clone();
            u.mark_meaning(root);
            frame
        });
        if let Some(f) = frame {
            f.title.set(t.clone());
        }
    }
    ui(|u| u.requests.push(r));
}

/// Drops everything the windows of this thread own.
pub(crate) fn forget_windows() {
    let _gone = SCOPES.with(|v| std::mem::take(&mut *v.borrow_mut()));
}

/// Builds the tree of the first window on this thread.
pub(crate) fn begin(title: &str, background: Color, size: (u32, u32), tight: bool, build: impl FnOnce() -> El) {
    let (root, s) = scope(|| crate::dev::first(build));
    let id = ui(|u| {
        let id = u.add_window(root.0);
        let background = u.early_background(id).unwrap_or(background);
        let w = u.win(id).unwrap();
        (w.title, w.background, w.tight) = (title.into(), background, tight);
        u.fit_content(id, size);
        id
    });
    SCOPES.with(|v| v.borrow_mut().push((id, s)));
}

/// Puts a new tree into a window. The old one goes away with everything it owned.
#[cfg(feature = "dev")]
pub(crate) fn replace_root(id: WindowId, root: El, s: Scope) {
    let old = SCOPES.with(|v| v.borrow_mut().iter_mut().find(|v| v.0 == id).map(|v| std::mem::replace(&mut v.1, s)));
    let gone = ui(|u| u.replace_content(id, root.0));
    drop((old, gone));
}

/// Changes the colour behind everything in a window. It can only become see-through if it was when the window opened.
pub fn set_background(id: WindowId, c: Color) {
    let frame = ui(|u| {
        let w = u.win(id)?;
        w.background = c;
        w.frame
    });
    match frame {
        Some(f) => f.background.set(c),
        None => ui(|u| u.ops.push(Op::Background(id, c))),
    }
}

fn app_thread(events: Receiver<AppEvent>, out: &Sender<Commit>, wakes: &Receiver<Wake>, woken: &mut Option<Wake>) {
    mark("built");
    let Ok(wake) = wakes.recv() else { return };
    *woken = Some(wake.clone());
    // Even an app that never asks for the preferences follows the wish for less movement.
    crate::task::after(Duration::from_millis(300), || {
        _ = crate::system::system();
        ui(|u| u.text.ask_look());
    });
    let (mut prefetch, mut listening) = (false, false);
    loop {
        // With nothing else to do, build one more tile of rows ahead of time.
        let first = match events.try_recv() {
            Ok(e) => Some(e),
            Err(TryRecvError::Empty) if prefetch => None,
            Err(_) => match crate::task::next_timer() {
                Some(t) => match events.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(e) => Some(e),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match events.recv() {
                    Ok(e) => Some(e),
                    Err(_) => return,
                },
            },
        };
        let idle = first.is_none();
        crate::dev::guard(|| span("timers", crate::task::run_timers));
        take(first, &events);
        // Until the first window has a size there is nothing to lay out, though other news may come before it.
        if ui(|u| !u.windows.is_empty() && u.windows.iter().all(|w| w.size.0 == 0.0)) {
            continue;
        }
        let mut c = None;
        crate::dev::guard(|| c = produce(idle, &mut prefetch));
        if let Some(c) = c {
            if out.send(c).is_err() {
                return;
            }
            wake.wake();
            if !listening {
                mark("sent the first content");
            }
            if !std::mem::replace(&mut listening, true) {
                crate::a11y::start(&wake);
            }
        }
    }
}

/// Handles what has arrived. Not for longer than a frame: whoever reports without a pause must not keep
/// the results from being seen.
fn take(first: Option<AppEvent>, events: &Receiver<AppEvent>) {
    let start = Instant::now();
    let mut next = first;
    while let Some(e) = next {
        crate::dev::guard(|| span("event", || handle(e)));
        next = if start.elapsed() < Duration::from_millis(8) { events.try_recv().ok() } else { None };
    }
}

pub(crate) fn handle(e: AppEvent) {
    match e {
        AppEvent::Resize { window, w, h, scale, serial } => {
            ui(|u| u.resize(window, w, h, scale, serial));
            tell_sizes(window);
        }
        AppEvent::Input(w, i) => {
            // Presses, releases and keys arriving in one go: each meets the elements as the one before left them.
            if !matches!(i, Input::Pointer(_)) {
                flush();
            }
            in_window(w, || handle_input(w, i))
        }
        AppEvent::Scrolled { layer, at, zoom } => crate::ui::scrolled(layer, at, zoom),
        AppEvent::Run(f) => f(),
        AppEvent::Wake(n) => crate::task::poll(n),
        AppEvent::Mailbox(delivery) => delivery.drain(),
        AppEvent::Refresh => crate::task::run_frames(),
        #[cfg(target_os = "linux")]
        AppEvent::Screens(s) => if screens().peek() != s {
            screens().set(s);
        },
        AppEvent::Lost => crate::ui::send_again(),
        AppEvent::Closed(w) => {
            let s = SCOPES.with(|v| {
                let mut v = v.borrow_mut();
                v.extract_if(.., |s| s.0 == w).collect::<Vec<_>>()
            });
            drop(s);
            ui(|u| u.remove_window(w));
            window_state(w).set(WindowState::default());
            size_of(w).set((0.0, 0.0));
        }
    }
}

/// Brings everything up to date and returns what changed. Also what headless tests call.
pub(crate) fn produce(idle: bool, prefetch: &mut bool) -> Option<Commit> {
    span("effects", flush);
    span("layout", || ui(|u| u.layout()));
    *prefetch = span("rows", || update_lists(idle)) || !idle;
    // Rows of unknown height can turn out smaller than thought: then more of them are needed.
    let fill = || (0..8).any(|_| {
        span("layout", || ui(|u| u.layout()));
        !span("rows", || update_lists(false))
    });
    fill();
    crate::ui::tidy();
    settle_focus();
    crate::ui::settle_hover();
    span("effects", flush);
    // Elements that watch their own size, or where another one is, may change something in response. That usually ends soon, but two
    // that always answer each other must not stop everything.
    for _ in 0..16 {
        let (sized, moved) = span("layout", || ui(|u| {
            u.layout();
            (std::mem::take(&mut u.resized), u.moved_to())
        }));
        if sized.is_empty() && moved.is_empty() && !waiting() {
            break;
        }
        for (s, v) in sized {
            s.set(v);
        }
        for (s, v) in moved {
            s.set(v);
        }
        span("effects", flush);
        fill();
    }
    crate::dev::before_paint();
    let mut commit = span("paint", || ui(|u| {
        u.layout();
        u.sync_a11y();
        let mut c = Commit::default();
        u.paint(&mut c);
        c
    }));
    crate::dev::commit(&mut commit);
    commit.refresh = crate::task::wants_frames();
    (!commit.is_empty()).then_some(commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_events_leaves_room_for_the_picture() {
        let (to, events) = std::sync::mpsc::channel();
        for _ in 0..200 {
            to.send(AppEvent::Run(Box::new(|| std::thread::sleep(Duration::from_millis(1))))).unwrap();
        }
        take(events.recv().ok(), &events);
        assert!(events.try_iter().count() > 150);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_panel_belongs_to_one_edge_or_none() {
        let e = |s: &str| Edges { top: s.contains('t'), right: s.contains('r'), bottom: s.contains('b'), left: s.contains('l') };
        for (edges, side) in [("t", Some(0)), ("trl", Some(0)), ("r", Some(1)), ("trb", Some(1)), ("brl", Some(2)), ("l", Some(3)), ("tbl", Some(3)), ("", None), ("tl", None), ("tb", None), ("rl", None), ("trbl", None)] {
            assert_eq!(e(edges).side(), side, "{edges}");
        }
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn the_room_a_panel_keeps() {
        let room = |edges, reserve| Panel { edges, reserve, ..Default::default() }.room((300, 40));
        let left = Edges { left: true, ..Default::default() };
        assert_eq!((room(Edges::TOP_BAR, Reserve::Own), room(left, Reserve::Own), room(Edges::ALL, Reserve::Own)), (Some(40), Some(300), Some(0)));
        assert_eq!((room(left, Reserve::Room(7)), room(left, Reserve::None), room(left, Reserve::Ignore)), (Some(7), Some(0), None));
        let odd = Panel { margin: [f32::NAN, f32::INFINITY, 1e9, -3.0], reserve: Reserve::Room(u32::MAX), ..Default::default() }.sane();
        assert_eq!((odd.margin, odd.reserve), ([0.0, 0.0, 10_000.0, -3.0], Reserve::Room(10_000)));
    }
}
