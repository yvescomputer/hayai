//! Windows: windows, input, and the message loop that draws when the driver says so.
//!
//! Windows calls `proc` at any time, also from inside loops of its own (while a window is moved or resized) and
//! from inside most calls that touch a window. So `proc` only writes down what happened, in cells. `tick` does the
//! work: the main loop calls it, and `proc` does while Windows runs its own loop.

mod clipboard;
pub(crate) mod com;
mod dialogs;
mod drag;
mod logic;
mod pace;
mod picture;
mod prefs;
mod system;
mod watch;

use crate::{
    app::{Icon, Place, Wake, WindowKind, WindowOptions},
    driver::Driver,
    input::{Dragged, Ime, Input, Key, KeyEvent, Mods, PointerButton, WindowState},
    render::{Behind, RawWindow, soft::{Soft, gdi}, vulkan::Gpu},
    scene::{Cursor, DragData, Edge, Request, WindowId, Zone},
};
pub(crate) use dialogs::{file_dialog, last_words, notify};
pub(crate) use logic::is_dark;
pub(crate) use watch::watch;
pub(crate) use prefs::{preferences, smoothing, transparency};
use logic::{Hit, px};
use super::touch::{Raw, Touch};
use pace::{Alarm, Pacer};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::{Ime::*, KeyboardAndMouse::*, Pointer::*, *},
            Shell::SetCurrentProcessExplicitAppUserModelID,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

/// The app thread sent something.
const WM_WAKE: u32 = WM_APP;
/// A monitor was refreshed.
const WM_SHOWN: u32 = WM_APP + 1;
/// Something about a notification.
const WM_NOTE: u32 = WM_APP + 2;
// Asked for by the app, and run after `tick` because they start a loop of Windows' own.
const WM_MENU: u32 = WM_APP + 3;
const WM_DRAG: u32 = WM_APP + 4;
/// The first picture is up: time for what only takes time.
const WM_LATER: u32 = WM_APP + 5;

struct Win {
    id: WindowId,
    hwnd: Cell<HWND>,
    /// The window it belongs to, for popups.
    parent: Option<WindowId>,
    place: Place,
    /// What a popup belongs next to, in its parent (logical x y w h).
    anchor: Cell<[f32; 4]>,
    /// Draws its own title bar.
    bare: bool,
    resizable: bool,
    confirm_close: bool,
    min: (f32, f32),
    dpi: Cell<u32>,
    /// Client size in physical pixels.
    size: Cell<(i32, i32)>,
    /// The driver does not know the size yet, or the picture was lost.
    changed: Cell<bool>,
    minimized: Cell<bool>,
    /// Hidden until its first picture is ready, so it never flashes white.
    visible: Cell<bool>,
    /// A picture was handed over and the monitor has not shown it yet.
    waiting: Cell<bool>,
    monitor: Cell<HMONITOR>,
    zones: RefCell<Vec<(Hit, [f32; 4])>>,
    cursor: Cell<Cursor>,
    /// Pointer buttons held down.
    held: Cell<u32>,
    /// Windows was asked to report when the pointer leaves.
    /// Whether Windows says when the pointer leaves, and what: the frame (`true`) or the content.
    tracked: Cell<Option<bool>>,
    /// Where to go back to from full screen.
    before_fullscreen: Cell<Option<(u32, WINDOWPLACEMENT)>>,
    touch: RefCell<Touch>,
    /// First half of a character outside the basic plane.
    surrogate: Cell<u16>,
    caret: Cell<Option<[f32; 4]>>,
    /// The text around the caret, with it and the other end of the selection. None: a password.
    around: RefCell<Option<(String, usize, usize)>>,
    /// What the app was told last.
    state: Cell<WindowState>,
    /// Whether the title bar is a dark one.
    dark: Cell<Option<bool>>,
    icons: Cell<[HICON; 2]>,
    /// What another program drags over the window, and whether the app would take it.
    dragged: Cell<Option<Dragged>>,
    takes: Cell<bool>,
    #[cfg(feature = "a11y")]
    a11y: std::cell::OnceCell<crate::a11y::Adapter>,
}

/// Everything that is only touched by `tick`.
struct App {
    driver: Driver,
    pacers: Vec<Pacer>,
}

struct Shared {
    hub: Cell<HWND>,
    windows: RefCell<Vec<Rc<Win>>>,
    events: RefCell<Vec<(WindowId, Input)>>,
    app: RefCell<Option<App>>,
    /// More than 0 while Windows runs a loop of its own inside one of our calls.
    inside: Cell<u32>,
    mods: Cell<Mods>,
    /// The window Windows sends keys to, and who gets them: the menu that is open in it, if there is one.
    focused: Cell<Option<WindowId>>,
    keys: Cell<Option<WindowId>>,
    drag: RefCell<Option<DragData>>,
    /// When a touchpad last scrolled, and where.
    finger: Cell<Option<(WindowId, Instant)>>,
    error: RefCell<Option<String>>,
    woken: Arc<AtomicBool>,
}

thread_local!(static SHARED: Shared = Shared {
    hub: Cell::new(std::ptr::null_mut()), windows: Default::default(), events: Default::default(), app: Default::default(), inside: Cell::new(0),
    mods: Default::default(), focused: Cell::new(None), keys: Cell::new(None), drag: Default::default(), finger: Cell::new(None), error: Default::default(), woken: Default::default(),
});

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub(crate) fn run(driver: Driver, opts: WindowOptions, wake_out: SyncSender<Wake>) -> Result<(), String> {
    SHARED.with(|s| unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        // The icon with number 1 in the program file, or else the plain one Windows has.
        let icon = LoadIconW(instance, 1 as _);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: w!("Hayai"),
            hIcon: if icon.is_null() { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) } else { icon }, ..std::mem::zeroed()
        };
        RegisterClassExW(&class);
        let hub = CreateWindowExW(0, w!("Hayai"), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), instance, std::ptr::null());
        if hub.is_null() {
            return Err(format!("could not create a window: {}", std::io::Error::last_os_error()));
        }
        s.hub.set(hub);
        dialogs::HUB.store(hub as usize, Relaxed);
        let (target, woken) = (hub as usize, s.woken.clone());
        let wake = Wake::new(move || {
            if !woken.swap(true, AcqRel) {
                PostMessageW(target as HWND, WM_WAKE, 0, 0);
            }
        });
        _ = wake_out.send(wake.clone());
        let mut driver = driver;
        // Drivers take a good part of a second to start. The first pictures do not wait for them.
        driver.start(Some(Box::new(|| Box::new(Soft::new()))), || Ok(Box::new(Gpu::new()?)), wake)?;
        SetCurrentProcessExplicitAppUserModelID(wide(&opts.app_id).as_ptr());
        let mut app = App { driver, pacers: vec![] };
        open(s, &mut app, WindowId(0), &opts);
        *s.app.borrow_mut() = Some(app);
        let r = main_loop(s);
        if let Some(app) = s.app.borrow_mut().as_mut() {
            app.driver.finish();
        }
        dialogs::end();
        r
    })
}

unsafe fn main_loop(s: &Shared) -> Result<(), String> {
    let alarm = Alarm::new();
    let mut m: MSG = unsafe { std::mem::zeroed() };
    loop {
        unsafe {
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        tick(s);
        if let Some(e) = s.error.borrow_mut().take() {
            return Err(e);
        }
        if s.windows.borrow().is_empty() {
            return Ok(());
        }
        // Idle means asleep, not polling.
        let now = Instant::now();
        let after = next(s).map(|t| t.saturating_duration_since(now));
        if after == Some(Duration::ZERO) {
            continue;
        }
        unsafe {
            let timer = after.map(|d| alarm.set(d));
            let n = timer.is_some() as u32;
            MsgWaitForMultipleObjectsEx(n, timer.as_ref().map_or(std::ptr::null(), |t| t), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

const INFINITE: u32 = u32::MAX;
/// A touchpad says nothing when the fingers lift; this much silence means they did.
const FINGERS_UP: Duration = Duration::from_millis(100);

/// When something has to happen next without a message.
fn next(s: &Shared) -> Option<Instant> {
    let app = s.app.borrow();
    let app = app.as_ref()?;
    let windows = s.windows.borrow();
    let draw = windows.iter().filter(|w| !w.minimized.get()).filter_map(|w| app.driver.due(w.id));
    let press = windows.iter().filter_map(|w| w.touch.borrow().due());
    draw.chain(press).chain(s.finger.get().map(|f| f.1 + FINGERS_UP)).min()
}

/// Does everything there is to do now. Returns at once when it is already running further up.
fn tick(s: &Shared) {
    let Ok(mut app) = s.app.try_borrow_mut() else { return };
    let Some(app) = app.as_mut() else { return };
    if let Err(e) = work(s, app) {
        *s.error.borrow_mut() = Some(e);
        unsafe { PostMessageW(s.hub.get(), WM_WAKE, 0, 0) };
    }
}

fn work(s: &Shared, app: &mut App) -> Result<(), String> {
    let own_loop = s.inside.get() > 0;
    s.woken.store(false, Release);
    app.driver.check_gpu()?;

    let windows = s.windows.borrow().clone();
    for p in &app.pacers {
        let Some(at) = p.take() else { continue };
        for w in windows.iter().filter(|w| w.monitor.get() == p.monitor && w.waiting.replace(false)) {
            // Inside Windows' own loop there is no waiting for the best moment: draw right away.
            app.driver.vsync(w.id, if own_loop { at.checked_sub(p.period).unwrap_or(at) } else { at });
        }
    }
    let (now, mut out) = (Instant::now(), vec![]);
    if let Some((id, at)) = s.finger.get().filter(|f| now - f.1 >= FINGERS_UP) {
        _ = at;
        s.finger.set(None);
        out.push((id, Input::FingerEnd));
    }
    for w in &windows {
        let mut v = vec![];
        w.touch.borrow_mut().tick(now, &mut v);
        out.extend(v.into_iter().map(|e| (w.id, e)));
    }
    let events = s.events.take();
    for (id, ev) in events.into_iter().chain(out) {
        let Some(w) = windows.iter().find(|w| w.id == id) else { continue };
        if ev == Input::CloseRequest && !w.confirm_close {
            close(s, app, id);
        } else {
            app.driver.input(id, ev);
        }
    }
    for w in windows.iter().filter(|w| !w.minimized.get() && w.size.get().0 > 0 && w.changed.replace(false)) {
        let (scale, (pw, ph)) = (w.scale(), w.size.get());
        app.driver.set_size(w.id, pw as f32 / scale, ph as f32 / scale, scale)?;
        if own_loop {
            // The frame around the picture has already moved on, so this does not wait for the monitor.
            app.driver.vsync(w.id, now - Duration::from_millis(100));
        }
    }
    for r in app.driver.pump()? {
        request(s, app, r);
    }
    for w in s.windows.borrow().iter() {
        // The title bar and Windows' materials go with what is in the window, whatever the rest of the desktop is like.
        let dark = app.driver.is_dark(w.id);
        if w.dark.replace(Some(dark)) != Some(dark) {
            system::dress(w.hwnd.get(), dark, w.parent.map(|_| w.place.margin > 0.0));
        }
    }
    #[cfg(feature = "a11y")]
    for w in s.windows.borrow().clone() {
        w.a11y.get().inspect(|a| a.update(w.scale()));
    }

    for w in s.windows.borrow().clone().iter().filter(|w| !w.minimized.get()) {
        if !app.driver.draw(w.id, &mut || ())? {
            continue;
        }
        w.waiting.set(true);
        arm(s, app, w);
        if !w.visible.replace(true) {
            unsafe {
                ShowWindow(w.hwnd.get(), if w.parent.is_some() { SW_SHOWNOACTIVATE } else { SW_SHOWNORMAL });
                PostMessageW(w.hwnd.get(), WM_LATER, 0, 0);
            }
        }
    }
    Ok(())
}

/// Asks to be told when the window's monitor has shown the picture.
fn arm(s: &Shared, app: &mut App, w: &Win) {
    let m = w.monitor.get();
    if !app.pacers.iter().any(|p| p.monitor == m) {
        // Monitors come and go; only those with windows keep a thread.
        let windows = s.windows.borrow();
        app.pacers.retain(|p| windows.iter().any(|w| w.monitor.get() == p.monitor));
        let p = Pacer::new(m, s.hub.get(), WM_SHOWN);
        windows.iter().filter(|w| w.monitor.get() == m).for_each(|w| app.driver.set_period(w.id, p.period));
        app.pacers.push(p);
    }
    app.pacers.iter().find(|p| p.monitor == m).unwrap().arm();
}

// ---- Windows ----

impl Win {
    fn scale(&self) -> f32 {
        self.dpi.get() as f32 / logic::BASE_DPI as f32
    }
    fn style(&self) -> u32 {
        unsafe { GetWindowLongPtrW(self.hwnd.get(), GWL_STYLE) as u32 }
    }
    /// What the frame adds around the client area: left, top, right, bottom.
    fn frame(&self, dpi: u32) -> [i32; 4] {
        let mut r = RECT::default();
        unsafe { AdjustWindowRectExForDpi(&mut r, self.style(), 0, GetWindowLongPtrW(self.hwnd.get(), GWL_EXSTYLE) as u32, dpi) };
        [-r.left, if self.bare { 0 } else { -r.top }, r.right, r.bottom]
    }
    /// Thickness of the border one can resize with.
    fn edge(&self) -> i32 {
        unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, self.dpi.get()) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, self.dpi.get()) }
    }
    fn maximized(&self) -> bool {
        unsafe { IsZoomed(self.hwnd.get()) != 0 }
    }
    /// Client position in logical pixels.
    fn logical(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale(), y as f32 / self.scale())
    }
}

fn find(s: &Shared, id: WindowId) -> Option<Rc<Win>> {
    s.windows.borrow().iter().find(|w| w.id == id).cloned()
}

fn open(s: &Shared, app: &mut App, id: WindowId, o: &WindowOptions) {
    let popup = match o.kind {
        WindowKind::Popup { parent, anchor } => match find(s, parent) {
            Some(p) => Some((p, anchor)),
            // Closed in the meantime, and its popups go with it.
            None => {
                app.driver.close(id);
                return;
            }
        },
        WindowKind::Normal | WindowKind::Panel(_) => None,
    };
    let min = o.min_size.map_or((0.0, 0.0), |m| (m.0 as f32, m.1 as f32));
    let w = Rc::new(Win {
        id, hwnd: Cell::new(std::ptr::null_mut()), parent: popup.as_ref().map(|p| p.0.id), bare: !o.decorations && popup.is_none(), resizable: o.resizable,
        confirm_close: o.confirm_close, min, dpi: Cell::new(logic::BASE_DPI), size: Cell::new((0, 0)), changed: Cell::new(true), minimized: Cell::new(false),
        visible: Cell::new(false), waiting: Cell::new(false), monitor: Cell::new(std::ptr::null_mut()), zones: Default::default(), cursor: Default::default(),
        held: Cell::new(0), tracked: Cell::new(None), before_fullscreen: Cell::new(None), touch: Default::default(), surrogate: Cell::new(0), caret: Cell::new(None),
        place: o.place, anchor: Cell::new(popup.as_ref().map_or([0.0; 4], |p| p.1)), around: RefCell::new(Some(Default::default())), state: Default::default(), dark: Cell::new(None),
        icons: Cell::new([std::ptr::null_mut(); 2]), dragged: Cell::new(None), takes: Cell::new(false),
        #[cfg(feature = "a11y")]
        a11y: Default::default(),
    });
    let (style, ex) = if popup.is_some() {
        (WS_POPUP, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW)
    } else if o.resizable {
        (WS_OVERLAPPEDWINDOW, 0)
    } else {
        (WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0)
    };
    unsafe {
        let owner = popup.as_ref().map_or(std::ptr::null_mut(), |p| p.0.hwnd.get());
        let instance = GetModuleHandleW(std::ptr::null());
        // Windows picks the place; the size follows once the monitor and its scale are known.
        let hwnd = CreateWindowExW(
            ex, w!("Hayai"), wide(&o.title).as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, owner, std::ptr::null_mut(), instance,
            Rc::as_ptr(&w) as _,
        );
        if hwnd.is_null() {
            eprintln!("hayai: could not open a window: {}", std::io::Error::last_os_error());
            _ = app.driver.close(id);
            return;
        }
        if let Some((p, _)) = &popup {
            let dpi = p.dpi.get();
            put_popup(&w, p, (px(o.width as f32, dpi), px(o.height as f32, dpi)));
        } else {
            let dpi = GetDpiForWindow(hwnd);
            let f = w.frame(dpi);
            let work = work_area(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
            let (iw, ih) = (px(o.width as f32, dpi) + f[0] + f[2], px(o.height as f32, dpi) + f[1] + f[3]);
            let (iw, ih) = (iw.min(work[2] - work[0]), ih.min(work[3] - work[1]));
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r);
            let at = |v: i32, len: i32, lo: i32, hi: i32| v.min(hi - len).max(lo);
            let (x, y) = (at(r.left, iw, work[0], work[2]), at(r.top, ih, work[1], work[3]));
            SetWindowPos(hwnd, std::ptr::null_mut(), x, y, iw, ih, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        w.dpi.set(GetDpiForWindow(hwnd));
        w.monitor.set(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        w.size.set((r.right, r.bottom));
        ImmAssociateContextEx(hwnd, std::ptr::null_mut(), 0); // until something takes text
        let behind = match o.backdrop {
            b if system::backdrop(hwnd, b) => Behind::Backdrop,
            _ if o.background.f()[3] < 1.0 => Behind::Desktop,
            _ => Behind::Nothing,
        };
        if behind != Behind::Nothing {
            system::see_through(hwnd);
        }
        let raw = RawWindow::Win32 { hinstance: instance as _, hwnd: hwnd as _, behind };
        app.driver.open(id, raw, o.background);
        #[cfg(feature = "a11y")]
        w.a11y.get_or_init(|| crate::a11y::Adapter::new(id, hwnd as _, w.scale()));
    }
    if let Some(i) = &o.icon {
        set_icon(&w, i);
    }
    s.windows.borrow_mut().push(w);
    refocus(s);
}

/// Moves a popup of this size to where it belongs.
fn put_popup(w: &Win, parent: &Win, size: (i32, i32)) {
    let dpi = parent.dpi.get();
    let (p, a, m) = (&w.place, w.anchor.get(), px(w.place.margin, dpi));
    unsafe {
        let mut at = POINT::default();
        ClientToScreen(parent.hwnd.get(), &mut at);
        let [x0, y0, x1, y1] = [a[0], a[1], a[0] + a[2], a[1] + a[3]].map(|v| px(v, dpi));
        let work = work_area(MonitorFromWindow(parent.hwnd.get(), MONITOR_DEFAULTTONEAREST));
        // The margin is only there for the shadow, so it does not count.
        let (x, y) = logic::place_popup([x0 + at.x, y0 + at.y, x1 + at.x, y1 + at.y], p, px(p.gap, dpi), (size.0 - 2 * m, size.1 - 2 * m), work);
        SetWindowPos(w.hwnd.get(), std::ptr::null_mut(), x - m, y - m, size.0, size.1, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn set_icon(w: &Win, i: &Icon) {
    let new = [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)].map(|(which, metric)| unsafe {
        let n = GetSystemMetricsForDpi(metric, w.dpi.get());
        let b = picture::to_icon(n as u32, &picture::shrink(i.size, &i.rgba, n as u32));
        let icon = CreateIconFromResourceEx(b.as_ptr(), b.len() as u32, 1, 0x0003_0000, n, n, 0);
        SendMessageW(w.hwnd.get(), WM_SETICON, which as usize, icon as isize);
        icon
    });
    dialogs::ICON.store(new[0] as usize, Relaxed);
    for old in w.icons.replace(new) {
        unsafe { DestroyIcon(old) };
    }
}

/// Finds out who should get what is typed, and tells both sides when that changed.
fn refocus(s: &Shared) {
    let windows = s.windows.borrow();
    let inside = |w: &Win, of: WindowId| {
        let mut at = Some(w.id);
        while at.is_some() && at != Some(of) {
            at = windows.iter().find(|w| Some(w.id) == at).and_then(|w| w.parent);
        }
        at.is_some()
    };
    let new = s.focused.get().map(|f| windows.iter().rev().find(|w| w.parent.is_some() && w.place.grab && inside(w, f)).map_or(f, |w| w.id));
    let old = s.keys.replace(new);
    if new == old {
        return;
    }
    if let Some(o) = old {
        s.push(o, Input::Focus(false));
    }
    if let Some(n) = new {
        s.push(n, Input::Focus(true));
        s.push(n, Input::Mods(s.mods.get()));
        if let Some(w) = windows.iter().find(|w| w.id == n) {
            ime(s, w, w.caret.get());
        }
    }
}

fn work_area(m: HMONITOR) -> [i32; 4] {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(m, &mut i) };
    [i.rcWork.left, i.rcWork.top, i.rcWork.right, i.rcWork.bottom]
}

fn close(s: &Shared, app: &mut App, id: WindowId) {
    let children: Vec<_> = s.windows.borrow().iter().filter(|w| w.parent == Some(id)).map(|w| w.id).collect();
    children.into_iter().for_each(|c| close(s, app, c));
    let Some(w) = find(s, id) else { return };
    // The renderer lets go of the window before it disappears.
    app.driver.close(id);
    s.windows.borrow_mut().retain(|w| w.id != id);
    s.finger.set(s.finger.get().filter(|f| f.0 != id));
    s.focused.set(s.focused.get().filter(|f| *f != id));
    refocus(s);
    #[cfg(feature = "a11y")]
    w.a11y.get().inspect(|a| a.close());
    unsafe {
        drag::stop(w.hwnd.get());
        DestroyWindow(w.hwnd.get());
        for i in w.icons.get() {
            DestroyIcon(i);
        }
    }
}

/// Closes popups that a click in `at` (None: outside the app) is not in.
fn dismiss(s: &Shared, at: Option<WindowId>) {
    let windows = s.windows.borrow();
    let mut keep = vec![];
    let mut w = at;
    while let Some(id) = w {
        keep.push(id);
        w = windows.iter().find(|w| w.id == id).and_then(|w| w.parent);
    }
    let gone = windows.iter().filter(|w| w.parent.is_some() && w.place.grab && !keep.contains(&w.id));
    s.events.borrow_mut().extend(gone.map(|w| (w.id, Input::CloseRequest)));
}

fn request(s: &Shared, app: &mut App, r: Request) {
    let win = |id| find(s, id);
    // Posted, not called: these start loops of Windows' own, which have to run outside of `tick`.
    let command = |id, c: u32| _ = win(id).map(|w| unsafe { PostMessageW(w.hwnd.get(), WM_SYSCOMMAND, c as usize, 0) });
    match r {
        Request::Open(id, o) => open(s, app, id, &o),
        Request::Close(id) => close(s, app, id),
        Request::Title(id, t) => _ = win(id).map(|w| unsafe { SetWindowTextW(w.hwnd.get(), wide(&t).as_ptr()) }),
        Request::Cursor(id, c) => {
            if let Some(w) = win(id).filter(|w| w.cursor.replace(c) != c && w.tracked.get().is_some()) {
                show_cursor(&w);
            }
        }
        Request::DragWindow(id) => _ = win(id).map(|w| hand_over(s, &w, HTCAPTION)),
        Request::ResizeWindow(id, e) => {
            let e = match e {
                Edge::Top => HTTOP,
                Edge::TopRight => HTTOPRIGHT,
                Edge::Right => HTRIGHT,
                Edge::BottomRight => HTBOTTOMRIGHT,
                Edge::Bottom => HTBOTTOM,
                Edge::BottomLeft => HTBOTTOMLEFT,
                Edge::Left => HTLEFT,
                Edge::TopLeft => HTTOPLEFT,
            };
            _ = win(id).map(|w| hand_over(s, &w, e));
        }
        Request::WindowMenu(id, x, y) => {
            if let Some(w) = win(id) {
                let mut p = POINT { x: px(x, w.dpi.get()), y: px(y, w.dpi.get()) };
                unsafe {
                    ClientToScreen(w.hwnd.get(), &mut p);
                    PostMessageW(w.hwnd.get(), WM_MENU, 0, (p.y as isize) << 16 | (p.x as u16 as isize));
                }
            }
        }
        Request::Size(id, width, height) => _ = win(id).map(|w| resize(s, &w, width, height)),
        Request::Anchor(id, a) => {
            if let Some((w, p)) = win(id).and_then(|w| Some((w.clone(), win(w.parent?)?))) {
                w.anchor.set(a);
                put_popup(&w, &p, w.size.get());
            }
        }
        Request::Panel(..) => {}
        Request::Icon(id, i) => _ = win(id).map(|w| set_icon(&w, &i)),
        // Windows lets a program come to the front while it is being used; at other times its button lights up.
        Request::Activate(id) => _ = win(id).map(|w| unsafe {
            if IsIconic(w.hwnd.get()) != 0 {
                ShowWindow(w.hwnd.get(), SW_RESTORE);
            }
            SetForegroundWindow(w.hwnd.get())
        }),
        Request::Minimize(id) => command(id, SC_MINIMIZE),
        Request::ToggleMaximize(id) => command(id, if win(id).is_some_and(|w| w.maximized()) { SC_RESTORE } else { SC_MAXIMIZE }),
        Request::Fullscreen(id, on) => _ = win(id).map(|w| fullscreen(&w, on)),
        Request::CopyText(t) => clipboard::copy_text(s.hub.get(), &t),
        Request::Paste(id) => {
            let h = s.hub.get();
            let files = clipboard::paste_files(h);
            let i = if !files.is_empty() { Some(Input::PasteFiles(files)) } else { clipboard::paste_text(h).map(Input::Paste).or_else(|| clipboard::paste_image(h).map(|i| Input::PasteImage(i.into()))) };
            if let Some(i) = i {
                app.driver.input(id, i);
            }
        }
        Request::PasteText(id) => {
            if let Some(t) = clipboard::paste_text(s.hub.get()) {
                app.driver.input(id, Input::Paste(t));
            }
        }
        Request::CopyImage(i) => clipboard::copy_image(s.hub.get(), &i),
        Request::PasteImage(id) => {
            if let Some(i) = clipboard::paste_image(s.hub.get()) {
                app.driver.input(id, Input::PasteImage(i.into()));
            }
        }
        // Windows pastes with keys only.
        Request::CopySelection(_) | Request::PasteSelection(_) => {}
        Request::StartDrag(id, d) => {
            if let Some(w) = win(id).filter(|w| w.held.get() != 0) {
                *s.drag.borrow_mut() = Some(d);
                unsafe { PostMessageW(w.hwnd.get(), WM_DRAG, 0, 0) };
            }
        }
        Request::AcceptDrag(id, yes) => _ = win(id).map(|w| w.takes.set(yes)),
        Request::Ime(id, caret) => _ = win(id).map(|w| ime(s, &w, caret)),
        Request::ImeText(id, around) => _ = win(id).map(|w| w.around.replace(around)),
        Request::Export(id, to) => _ = to.send(win(id).map_or(0, |w| w.hwnd.get() as usize).to_string()),
        Request::OpenUrl(u) => system::open_url(u),
        Request::Zones(id, z) => {
            if let Some(w) = win(id) {
                let kind = |z| match z {
                    Zone::Drag => Hit::Caption,
                    Zone::Minimize => Hit::Minimize,
                    Zone::Maximize => Hit::Maximize,
                    Zone::Close => Hit::Close,
                    Zone::Content => Hit::Client,
                };
                *w.zones.borrow_mut() = z.into_iter().map(|(k, r)| (kind(k), r)).collect();
            }
        }
    }
}

/// Lets Windows move or resize the window with the button that is held.
fn hand_over(s: &Shared, w: &Win, part: u32) {
    if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } >= 0 {
        return;
    }
    // The press belongs to Windows from here on.
    if w.held.replace(0) != 0 {
        s.push(w.id, Input::PointerCancel);
    }
    unsafe {
        let p = GetMessagePos();
        ReleaseCapture();
        PostMessageW(w.hwnd.get(), WM_NCLBUTTONDOWN, part as usize, p as isize);
    }
}

fn resize(s: &Shared, w: &Win, width: u32, height: u32) {
    let dpi = w.dpi.get();
    let size = (px(width as f32, dpi), px(height as f32, dpi));
    if let Some(p) = w.parent {
        _ = find(s, p).map(|p| put_popup(w, &p, size));
    } else if !w.maximized() && w.before_fullscreen.get().is_none() {
        let f = w.frame(dpi);
        unsafe { SetWindowPos(w.hwnd.get(), std::ptr::null_mut(), 0, 0, size.0 + f[0] + f[2], size.1 + f[1] + f[3], SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

fn fullscreen(w: &Win, on: bool) {
    let hwnd = w.hwnd.get();
    unsafe {
        match (on, w.before_fullscreen.take()) {
            (true, None) => {
                let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                GetWindowPlacement(hwnd, &mut place);
                let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut i);
                let (style, r) = (w.style(), i.rcMonitor);
                w.before_fullscreen.set(Some((style, place)));
                SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE)) as isize);
                SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            }
            (false, Some((style, place))) => {
                SetWindowLongPtrW(hwnd, GWL_STYLE, (style | WS_VISIBLE) as isize);
                SetWindowPlacement(hwnd, &place);
                SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            }
            (_, before) => w.before_fullscreen.set(before),
        }
    }
}

fn show_cursor(w: &Win) {
    let c = match w.cursor.get() {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Hand | Cursor::Grab => IDC_HAND,
        Cursor::Text => IDC_IBEAM,
        Cursor::Grabbing => IDC_SIZEALL,
        Cursor::ResizeH => IDC_SIZEWE,
        Cursor::ResizeV => IDC_SIZENS,
        Cursor::Crosshair => IDC_CROSS,
        Cursor::NotAllowed => IDC_NO,
        Cursor::ResizeNwse => IDC_SIZENWSE,
        Cursor::ResizeNesw => IDC_SIZENESW,
        Cursor::Move => IDC_SIZEALL,
        Cursor::Wait => IDC_WAIT,
        Cursor::Progress => IDC_APPSTARTING,
        Cursor::Help => IDC_HELP,
        // Windows has no pictures for these.
        Cursor::Copy | Cursor::ZoomIn | Cursor::ZoomOut => IDC_ARROW,
        Cursor::Hidden => std::ptr::null(),
    };
    unsafe { SetCursor(if c.is_null() { std::ptr::null_mut() } else { LoadCursorW(std::ptr::null_mut(), c) }) };
}

/// Input methods are only on while something takes text; their list of candidates opens at the caret.
/// They belong to the window with Windows' focus, also when a popup gets what is typed. Passwords do without: they
/// would show up in the list of candidates, and be remembered.
fn ime(s: &Shared, w: &Win, caret: Option<[f32; 4]>) {
    w.caret.set(caret);
    let caret = caret.filter(|_| w.around.borrow().is_some());
    let Some(target) = s.focused.get().filter(|_| s.keys.get() == Some(w.id)).and_then(|f| if f == w.id { Some(w.hwnd.get()) } else { find(s, f).map(|f| f.hwnd.get()) }) else { return };
    let hwnd = target;
    unsafe {
        let was = ImmGetContext(hwnd);
        let on = !was.is_null();
        if on && caret.is_none() {
            ImmNotifyIME(was, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        }
        if on {
            ImmReleaseContext(hwnd, was);
        }
        if on != caret.is_some() {
            ImmAssociateContextEx(hwnd, std::ptr::null_mut(), if caret.is_some() { IACE_DEFAULT } else { 0 });
        }
        let Some(c) = caret else { return };
        let context = ImmGetContext(hwnd);
        if context.is_null() {
            return;
        }
        let [x, y, cw, ch] = c.map(|v| px(v, w.dpi.get()));
        let mut at = [POINT { x, y }];
        MapWindowPoints(w.hwnd.get(), hwnd, at.as_mut_ptr(), 1);
        let [POINT { x, y }] = at;
        let (at, area) = (POINT { x, y }, RECT { left: x, top: y, right: x + cw.max(1), bottom: y + ch });
        ImmSetCompositionWindow(context, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: at, rcArea: area });
        // Next to the caret's line, never on it.
        ImmSetCandidateWindow(context, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: at, rcArea: area });
        ImmReleaseContext(hwnd, context);
    }
}

// ---- Messages ----

fn lo(v: isize) -> i32 {
    v as i16 as i32
}
fn hi(v: isize) -> i32 {
    (v >> 16) as i16 as i32
}

fn mods() -> Mods {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k as i32) } < 0;
    Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU), meta: down(VK_LWIN) || down(VK_RWIN) }
}

impl Shared {
    fn push(&self, id: WindowId, ev: Input) {
        self.events.borrow_mut().push((id, ev));
    }
    fn tell_mods(&self, id: WindowId) -> Mods {
        let m = mods();
        if self.mods.replace(m) != m {
            self.push(id, Input::Mods(m));
            if let Some(k) = self.keys.get().filter(|k| *k != id) {
                self.push(k, Input::Mods(m));
            }
        }
        m
    }
    /// Something typed in this window.
    fn push_key(&self, w: &Win, ev: Input) {
        self.push(self.keys.get().unwrap_or(w.id), ev);
    }
    fn tell_state(&self, w: &Win, active: bool) {
        let new = WindowState { active, maximized: w.maximized(), fullscreen: w.before_fullscreen.get().is_some(), ..Default::default() };
        if w.parent.is_none() && w.state.replace(new) != new {
            self.push(w.id, Input::State(new));
        }
    }
    /// Calls something that may run a loop of Windows' own; `tick` keeps drawing from inside it.
    fn nested<R>(&self, f: impl FnOnce() -> R) -> R {
        self.inside.set(self.inside.get() + 1);
        let r = f();
        self.inside.set(self.inside.get() - 1);
        r
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    SHARED.with(|s| unsafe {
        if msg == WM_NCCREATE {
            let w = (*(lp as *const CREATESTRUCTW)).lpCreateParams as *const Win;
            if !w.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, w as isize);
                (*w).hwnd.set(hwnd);
                (*w).dpi.set(GetDpiForWindow(hwnd));
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let w = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Win;
        if w.is_null() {
            if s.hub.get() == hwnd && matches!(msg, WM_WAKE | WM_SHOWN) {
                if s.inside.get() > 0 {
                    tick(s);
                }
                return 0;
            }
            if msg == WM_NOTE {
                dialogs::note(wp as u32, lp as u32);
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        // The window may be closed while this runs: Windows has loops of its own in some of these calls.
        Rc::increment_strong_count(w);
        let w = Rc::from_raw(w);
        match handle(s, &w, msg, wp, lp) {
            Some(r) => r,
            // These are where Windows waits for the mouse in a loop of its own.
            None if matches!(msg, WM_NCLBUTTONDOWN | WM_SYSCOMMAND | WM_NCRBUTTONUP) => s.nested(|| DefWindowProcW(hwnd, msg, wp, lp)),
            None => DefWindowProcW(hwnd, msg, wp, lp),
        }
    })
}

/// None: Windows does what it always does.
unsafe fn handle(s: &Shared, w: &Win, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let hwnd = w.hwnd.get();
    unsafe {
        match msg {
            // ---- Frame ----
            WM_CLOSE => s.push(w.id, Input::CloseRequest),
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                gdi::lost(hwnd);
                w.changed.set(true);
                if s.inside.get() > 0 {
                    tick(s);
                }
            }
            WM_NCCALCSIZE if w.bare && wp != 0 => {
                let r = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                let top = r.top;
                DefWindowProcW(hwnd, msg, wp, lp);
                // The left, right and bottom borders stay, they are where one resizes. The top is ours, except that
                // a maximised window reaches over the edge of the screen by the thickness of its frame.
                r.top = if w.style() & WS_THICKFRAME != 0 && w.maximized() { top + w.edge() } else { top };
                return Some(0);
            }
            WM_NCHITTEST if w.parent.is_some() && w.place.margin > 0.0 => {
                let (mut p, m, (width, height)) = (POINT { x: lo(lp), y: hi(lp) }, px(w.place.margin, w.dpi.get()), w.size.get());
                ScreenToClient(hwnd, &mut p);
                let on = p.x >= m && p.y >= m && p.x < width - m && p.y < height - m;
                return Some(if on { HTCLIENT as isize } else { HTTRANSPARENT as isize });
            }
            WM_NCHITTEST if w.bare => {
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                if r != HTCLIENT as isize {
                    return Some(r);
                }
                let mut p = POINT { x: lo(lp), y: hi(lp) };
                ScreenToClient(hwnd, &mut p);
                let edge = if w.resizable && !w.maximized() && w.before_fullscreen.get().is_none() { w.edge() } else { 0 };
                let zones: Vec<_> = w.zones.borrow().iter().map(|(h, r)| (*h, r.map(|v| px(v, w.dpi.get())))).collect();
                return Some(match logic::hit((p.x, p.y), w.size.get(), edge, &zones) {
                    Hit::Client => HTCLIENT,
                    Hit::Caption => HTCAPTION,
                    Hit::Minimize => HTMINBUTTON,
                    // This answer is what makes Windows 11 show its snap layouts.
                    Hit::Maximize => HTMAXBUTTON,
                    Hit::Close => HTCLOSE,
                    Hit::Top => HTTOP,
                    Hit::TopLeft => HTTOPLEFT,
                    Hit::TopRight => HTTOPRIGHT,
                } as isize);
            }
            // Without a title bar there is nothing for Windows to repaint in it.
            WM_NCACTIVATE if w.bare => return Some(DefWindowProcW(hwnd, msg, wp, -1)),
            WM_GETMINMAXINFO => {
                let (i, f) = (&mut *(lp as *mut MINMAXINFO), w.frame(w.dpi.get()));
                i.ptMinTrackSize.x = i.ptMinTrackSize.x.max(px(w.min.0, w.dpi.get()) + f[0] + f[2]);
                i.ptMinTrackSize.y = i.ptMinTrackSize.y.max(px(w.min.1, w.dpi.get()) + f[1] + f[3]);
            }
            WM_SIZE => {
                w.minimized.set(wp as u32 == SIZE_MINIMIZED);
                s.tell_state(w, w.state.get().active);
                if !w.minimized.get() {
                    w.size.set((lp as u16 as i32, (lp >> 16) as u16 as i32));
                    w.changed.set(true);
                    if s.inside.get() > 0 && w.visible.get() {
                        tick(s);
                        DwmFlush();
                    }
                }
            }
            WM_WINDOWPOSCHANGED => {
                w.monitor.set(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
                return None;
            }
            WM_DPICHANGED => {
                w.dpi.set(wp as u16 as u32);
                w.changed.set(true);
                let r = &*(lp as *const RECT);
                SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_GETDPISCALEDSIZE => {
                // The same logical size on the other monitor, to the pixel.
                let (to, f) = (wp as u32, w.frame(wp as u32));
                let (cw, ch) = w.size.get();
                let k = |v: i32| (v as f32 * to as f32 / w.dpi.get() as f32).round() as i32;
                *(lp as *mut SIZE) = SIZE { cx: k(cw) + f[0] + f[2], cy: k(ch) + f[1] + f[3] };
                return Some(1);
            }
            WM_DISPLAYCHANGE => {
                if let Some(a) = s.app.try_borrow_mut().ok().as_mut().and_then(|a| a.as_mut()) {
                    a.pacers.clear();
                }
                w.waiting.set(false);
                w.changed.set(true);
                w.monitor.set(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
                return None;
            }
            WM_ENTERSIZEMOVE => dismiss(s, None),
            // Tapping Alt would start the loop of a menu that is not there.
            WM_SYSCOMMAND if wp as u32 & 0xFFF0 == SC_KEYMENU && lp == 0 => {}
            WM_MENUCHAR => return Some((MNC_CLOSE as isize) << 16), // no beep for Alt+letter
            WM_NCRBUTTONUP if w.bare && wp as u32 == HTCAPTION => system_menu(s, w, lo(lp), hi(lp)),

            // ---- Focus ----
            WM_MOUSEACTIVATE if w.parent.is_some() => return Some(MA_NOACTIVATE as isize),
            WM_ACTIVATEAPP if wp == 0 => dismiss(s, None),
            WM_SETFOCUS => {
                s.focused.set(Some(w.id));
                s.tell_mods(w.id);
                refocus(s);
            }
            WM_KILLFOCUS => {
                if s.mods.replace(Mods::default()) != Mods::default() {
                    s.push_key(w, Input::Mods(Mods::default()));
                }
                s.focused.set(None);
                refocus(s);
            }
            WM_ACTIVATE => {
                s.tell_state(w, wp as u16 != 0);
                return None;
            }

            // ---- Pointer ----
            WM_SETCURSOR if lo(lp) == HTCLIENT as i32 || (w.bare && matches!(lo(lp) as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE)) => {
                show_cursor(w);
                return Some(1);
            }
            WM_MOUSEMOVE => moved(s, w, lo(lp), hi(lp), false),
            // Can come late, when the pointer is on the buttons in the title bar already.
            WM_MOUSELEAVE if w.tracked.get() == Some(true) => {}
            WM_MOUSELEAVE => left(s, w),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
                let (button, bit) = match msg {
                    WM_LBUTTONDOWN | WM_LBUTTONUP => (PointerButton::Left, 1),
                    WM_RBUTTONDOWN | WM_RBUTTONUP => (PointerButton::Right, 2),
                    WM_MBUTTONDOWN | WM_MBUTTONUP => (PointerButton::Middle, 4),
                    _ => (if wp >> 16 == 1 { PointerButton::Back } else { PointerButton::Forward }, 8 << (wp >> 16)),
                };
                moved(s, w, lo(lp), hi(lp), false);
                pressed(s, w, button, bit, matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN));
                return Some(matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) as isize);
            }
            // The buttons an app draws in its own title bar: Windows thinks they are its own, the app gets the clicks.
            WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK if w.bare && matches!(wp as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) => {
                let mut p = POINT { x: lo(lp), y: hi(lp) };
                ScreenToClient(hwnd, &mut p);
                moved(s, w, p.x, p.y, true);
                if msg != WM_NCMOUSEMOVE {
                    pressed(s, w, PointerButton::Left, 1, msg != WM_NCLBUTTONUP);
                }
            }
            WM_NCMOUSEMOVE => {
                if w.tracked.get().is_some() {
                    left(s, w);
                }
                return None;
            }
            WM_NCMOUSELEAVE => {
                if w.tracked.get() != Some(false) {
                    left(s, w);
                }
                return None;
            }
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                dismiss(s, Some(w.id));
                return None;
            }
            WM_CAPTURECHANGED => {
                // Something else took the mouse in the middle of a press.
                if w.held.replace(0) != 0 {
                    s.push(w.id, Input::PointerCancel);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => wheel(s, w, msg == WM_MOUSEHWHEEL, hi(wp as isize) as f32, wp as u32 & 8 != 0), // 8: MK_CONTROL
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED => return touch(s, w, msg, wp, lp),

            // ---- Keyboard ----
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => return key(s, w, msg, wp, lp),
            // Text without a key: the emoji panel, Alt+number pad, on-screen keyboards.
            WM_CHAR => {
                if let Some(t) = units(w, &[wp as u16]) {
                    s.push_key(w, Input::Ime(Ime::Commit(t)));
                }
            }
            WM_IME_SETCONTEXT => {
                // The app shows the text being composed itself.
                return Some(DefWindowProcW(hwnd, msg, wp, lp & !(ISC_SHOWUICOMPOSITIONWINDOW as u32 as isize)));
            }
            WM_IME_STARTCOMPOSITION => {
                let to = s.keys.get().and_then(|k| find(s, k));
                let to = to.as_deref().unwrap_or(w);
                ime(s, to, to.caret.get());
            }
            WM_IME_ENDCOMPOSITION => s.push_key(w, Input::Ime(Ime::Preedit { text: String::new(), cursor: None })),
            WM_IME_COMPOSITION => compose(s, w, lp as u32),
            WM_IME_REQUEST if matches!(wp as u32, IMR_RECONVERTSTRING | IMR_DOCUMENTFEED) => {
                let to = s.keys.get().and_then(|k| find(s, k));
                let around = to.as_deref().unwrap_or(w).around.borrow();
                let Some(around) = &*around else { return Some(0) };
                let b = logic::reconvert(&around.0, around.1, around.2);
                // The first time it asks how much room that needs.
                if lp != 0 {
                    if (*(lp as *const u32) as usize) < b.len() {
                        return Some(0);
                    }
                    std::ptr::copy_nonoverlapping(b.as_ptr(), lp as *mut u8, b.len());
                }
                return Some(b.len() as isize);
            }

            WM_LATER => drag::accept(w),
            WM_DRAG => {
                if let Some(d) = s.drag.take() {
                    if w.held.replace(0) != 0 {
                        s.push(w.id, Input::PointerCancel);
                    }
                    ReleaseCapture();
                    if let Err(e) = s.nested(|| drag::start(hwnd, &d)) {
                        eprintln!("hayai: {e}");
                    }
                }
            }
            WM_MENU => system_menu(s, w, lo(lp), hi(lp)),
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED | WM_SYSCOLORCHANGE => {
                w.dark.set(None);
                prefs::changed();
                return None;
            }
            _ => return None,
        }
    }
    Some(0)
}

fn moved(s: &Shared, w: &Win, x: i32, y: i32, frame: bool) {
    if w.tracked.replace(Some(frame)) != Some(frame) {
        let flags = if frame { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: w.hwnd.get(), dwHoverTime: 0 };
        unsafe { TrackMouseEvent(&mut t) };
    }
    let at = Input::Pointer(Some(w.logical(x, y)));
    let mut events = s.events.borrow_mut();
    match events.last_mut() {
        // Only the newest position matters.
        Some((id, e @ Input::Pointer(Some(_)))) if *id == w.id => *e = at,
        _ => events.push((w.id, at)),
    }
}

fn left(s: &Shared, w: &Win) {
    w.tracked.set(None);
    if w.held.get() == 0 {
        s.push(w.id, Input::Pointer(None));
    }
}

fn pressed(s: &Shared, w: &Win, button: PointerButton, bit: u32, down: bool) {
    let was = w.held.get();
    s.tell_mods(w.id);
    if down {
        dismiss(s, Some(w.id));
        w.held.set(was | bit);
        // Dragging goes on outside of the window.
        unsafe { SetCapture(w.hwnd.get()) };
    } else if was & bit == 0 {
        return; // pressed somewhere else
    }
    s.push(w.id, Input::Button { button, down });
    if !down {
        w.held.set(was & !bit);
        if was & !bit == 0 {
            unsafe { ReleaseCapture() };
        }
    }
}

fn wheel(s: &Shared, w: &Win, sideways: bool, delta: f32, ctrl: bool) {
    let mut from = INPUT_MESSAGE_SOURCE::default();
    unsafe { GetCurrentInputMessageSource(&mut from) };
    let touchpad = from.deviceType == IMDT_TOUCHPAD;
    let m = s.tell_mods(w.id);
    if touchpad && ctrl && !sideways && !m.ctrl {
        // Windows pretends that Ctrl is held; the keyboard knows better.
        return s.push(w.id, Input::Pinch(logic::pinch(delta)));
    }
    let mut lines = 3u32;
    let what = if sideways { SPI_GETWHEELSCROLLCHARS } else { SPI_GETWHEELSCROLLLINES };
    unsafe { SystemParametersInfoW(what, 0, &mut lines as *mut u32 as _, 0) };
    let page = w.size.get().1 as f32 / w.scale();
    let d = delta / 120.0 * logic::notch(lines, page) * if sideways { 1.0 } else { -1.0 };
    let (dx, dy) = if sideways { (d, 0.0) } else if m.shift { (d, 0.0) } else { (0.0, d) };
    if touchpad {
        // Windows adds the momentum itself, so the content just follows.
        s.finger.set(Some((w.id, Instant::now())));
        s.push(w.id, Input::Finger { dx, dy });
    } else {
        s.push(w.id, Input::Wheel { dx, dy });
    }
}

unsafe fn touch(s: &Shared, w: &Win, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let (id, mut kind) = (wp as u16 as u32, 0);
    unsafe { GetPointerType(id, &mut kind) };
    if kind != PT_TOUCH {
        return None; // pens become a mouse
    }
    let mut p = POINT { x: lo(lp), y: hi(lp) };
    unsafe { ScreenToClient(w.hwnd.get(), &mut p) };
    let ((x, y), id, mut out) = (w.logical(p.x, p.y), id as i32, vec![]);
    let raw = match msg {
        WM_POINTERDOWN => {
            dismiss(s, Some(w.id));
            Raw::Down(w.id, id, x, y)
        }
        WM_POINTERUPDATE => Raw::Move(id, x, y),
        WM_POINTERUP => Raw::Up(id),
        _ => Raw::Cancel,
    };
    let app = s.app.try_borrow().ok();
    let scrolls = |id, at, (dx, dy): (f32, f32)| app.as_ref().and_then(|a| a.as_ref()).is_none_or(|a| a.driver.scrolls(id, at, dx, dy));
    w.touch.borrow_mut().step(raw, Instant::now(), scrolls, &mut out);
    s.events.borrow_mut().extend(out.into_iter().map(|e| (w.id, e)));
    Some(0)
}

/// UTF-16 units to text, remembering half a character for the next time.
fn units(w: &Win, u: &[u16]) -> Option<String> {
    let mut all = vec![];
    if w.surrogate.get() != 0 {
        all.push(w.surrogate.replace(0));
    }
    all.extend(u);
    if let Some(&last) = all.last().filter(|l| (0xD800..0xDC00).contains(*l)) {
        w.surrogate.set(last);
        all.pop();
    }
    logic::typed(&all)
}

unsafe fn key(s: &Shared, w: &Win, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let (vk, down) = (wp as u32, matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN));
    if vk == VK_PROCESSKEY as u32 {
        return None; // the input method took it
    }
    let mods = s.tell_mods(w.id);
    if mods.alt && !mods.ctrl && matches!(vk as u16, VK_F4 | VK_SPACE) {
        return None; // close, and the window's menu
    }
    // What it types is already waiting: TranslateMessage put it into the queue before this message was sent.
    let mut text = vec![];
    if down {
        let mut m: MSG = unsafe { std::mem::zeroed() };
        for range in [(WM_CHAR, WM_DEADCHAR), (WM_SYSCHAR, WM_SYSDEADCHAR)] {
            while unsafe { PeekMessageW(&mut m, w.hwnd.get(), range.0, range.1, PM_REMOVE) } != 0 {
                if matches!(m.message, WM_CHAR | WM_SYSCHAR) {
                    text.push(m.wParam as u16);
                }
            }
        }
    }
    let text = units(w, &text);
    let plain = unsafe {
        let (state, mut out) = ([0u8; 256], [0u16; 4]);
        // 4: leave a dead key that waits for its letter alone.
        let n = ToUnicodeEx(vk, lp as u32 >> 16 & 0xFF, state.as_ptr(), out.as_mut_ptr(), 4, 4, GetKeyboardLayout(0));
        (n > 0).then(|| logic::typed(&out[..n as usize])).flatten().and_then(|s| s.chars().next())
    };
    let mods = logic::without_alt_gr(mods, text.is_some());
    // Alt+letter is a shortcut, not text.
    let text = text.filter(|_| !mods.ctrl && !mods.alt && !mods.meta);
    let key = if vk == VK_PACKET as u32 { text.as_ref().and_then(|t| t.chars().next()).map_or(Key::Other(vk), Key::Char) } else { logic::key(vk, plain, mods) };
    s.push_key(w, Input::Key(KeyEvent { key, text, mods, down, repeat: down && lp >> 30 & 1 == 1 }));
    Some(0)
}

/// An input method changed the text being composed, or finished it.
unsafe fn compose(s: &Shared, w: &Win, what: u32) {
    unsafe {
        let c = ImmGetContext(w.hwnd.get());
        if c.is_null() {
            return;
        }
        let read = |kind: u32| {
            let n = ImmGetCompositionStringW(c, kind, std::ptr::null_mut(), 0).max(0) as usize;
            let mut b = vec![0u16; n.div_ceil(2)];
            ImmGetCompositionStringW(c, kind, b.as_mut_ptr() as _, n as u32);
            (b, n)
        };
        if what & GCS_RESULTSTR != 0 {
            if let Some(t) = logic::typed(&read(GCS_RESULTSTR).0) {
                s.push_key(w, Input::Ime(Ime::Preedit { text: String::new(), cursor: None }));
                s.push_key(w, Input::Ime(Ime::Commit(t)));
            }
        }
        if what & GCS_COMPSTR != 0 {
            let text = String::from_utf16_lossy(&read(GCS_COMPSTR).0);
            let (attrs, n) = read(GCS_COMPATTR);
            let attrs: Vec<u8> = attrs.iter().flat_map(|a| a.to_le_bytes()).take(n).collect();
            let at = ImmGetCompositionStringW(c, GCS_CURSORPOS, std::ptr::null_mut(), 0).max(0) as usize;
            let at = logic::utf8_at(&text, at);
            s.push_key(w, Input::Ime(Ime::Preedit { cursor: logic::target_clause(&text, &attrs).or(Some((at, at))), text }));
        } else if what == 0 {
            s.push_key(w, Input::Ime(Ime::Preedit { text: String::new(), cursor: None }));
        }
        ImmReleaseContext(w.hwnd.get(), c);
    }
}

/// The menu a title bar has on a right click.
unsafe fn system_menu(s: &Shared, w: &Win, x: i32, y: i32) {
    unsafe {
        let (hwnd, max) = (w.hwnd.get(), w.maximized());
        let menu = GetSystemMenu(hwnd, 0);
        let on = |id: u32, on: bool| _ = EnableMenuItem(menu, id, MF_BYCOMMAND | if on { MF_ENABLED } else { MF_GRAYED });
        on(SC_RESTORE, max);
        on(SC_MOVE, !max);
        on(SC_SIZE, !max && w.resizable);
        on(SC_MAXIMIZE, !max && w.resizable);
        SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let c = s.nested(|| TrackPopupMenu(menu, TPM_RETURNCMD, x, y, 0, hwnd, std::ptr::null()));
        if c != 0 {
            PostMessageW(hwnd, WM_SYSCOMMAND, c as usize, 0);
        }
    }
}
