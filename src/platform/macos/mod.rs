//! macOS: windows, menus and the loop that draws when the driver says so.
//!
//! AppKit owns the loop. Its callbacks only queue what happened (`push`) and ask for a `turn`, which works
//! everything off and draws. A turn also runs whenever the loop is about to sleep, so nothing is left waiting.
//! While the user drags a window edge or has a menu open, AppKit runs a loop of its own; turns work there too.

mod data;
mod menu;
mod native;
mod stage;
mod system;
mod view;
mod watch;

pub(crate) use {menu::menu_bar, system::{file_dialog, notify, preferences}, watch::watch};
pub use native::{connect, native_button, native_slider, native_switch, native_view, on_app, with_native};

use crate::{
    app::{Backdrop, Place, Side, Wake, WindowKind, WindowOptions},
    base::Color,
    driver::Driver,
    input::{Input, WindowState},
    render::{RawWindow, metal::Gpu},
    scene::{Cursor, Request, WindowId},
    ui::Align,
};
use objc2::{
    ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_core_foundation::{CFAbsoluteTimeGetCurrent, CFRetained, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver, CFRunLoopTimer, kCFRunLoopCommonModes};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::*;
use objc2_quartz_core::{CADisplayLink, CAFrameRateRange, CAMetalLayer, CATransaction, kCAGravityTopLeft};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    sync::{
        Mutex, OnceLock,
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};
use view::View;

// The clock Core Animation counts in.
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    safe fn CACurrentMediaTime() -> f64;
}

/// What happened since the last turn.
pub(super) enum Ev {
    Input(WindowId, Input),
    /// The display showed a frame: when (in media time), and how long until the next.
    Tick(WindowId, f64, f64),
    Resized(WindowId),
    /// Something about how the window is used or shown may be different.
    State(WindowId),
    /// The user started or stopped dragging an edge.
    Live(WindowId, bool),
    Seen(WindowId),
    Resigned(WindowId),
    /// Dark mode, accent colour and so on.
    Look,
    Quit,
}

struct Win {
    id: WindowId,
    window: Retained<NSWindow>,
    view: Retained<View>,
    link: Retained<CADisplayLink>,
    /// A frame was drawn and the display has not shown it yet.
    waiting: bool,
    shown: bool,
    confirm_close: bool,
    parent: Option<Retained<NSWindow>>,
    /// For popups: the window they belong to and what they are next to in it.
    anchor: (WindowId, [f32; 4]),
    place: Place,
    state: WindowState,
    /// Where the app wants the close button, for windows without a title bar of their own.
    lights: Option<(f32, f32)>,
    /// Whether its title bar and materials are dark, if that is not left to the system.
    dark: Option<bool>,
    #[cfg(feature = "a11y")]
    a11y: crate::a11y::Adapter,
}

struct Mac {
    driver: Driver,
    windows: Vec<Win>,
    timer: CFRetained<CFRunLoopTimer>,
    mtm: MainThreadMarker,
    background: bool,
    /// The press that closed a popup, which does nothing else.
    swallowed: bool,
    failed: Option<String>,
}

type Call = Box<dyn FnOnce(MainThreadMarker) + Send>;
/// Things AppKit has to do while the state is not in use, because it may call back or take its time.
type Later = Box<dyn FnOnce()>;

thread_local! {
    static MAC: RefCell<Option<Mac>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(vec![]) };
    /// No display is running. Pictures then only get through as part of a transaction.
    static PRETEND: Cell<bool> = const { Cell::new(false) };
}
static CALLS: Mutex<Vec<Call>> = Mutex::new(vec![]);
static WAKE: OnceLock<Wake> = OnceLock::new();

fn push(e: Ev) {
    EVENTS.with(|v| {
        let mut v = v.borrow_mut();
        // Only the newest position matters.
        if let (Some(Ev::Input(a, Input::Pointer(old))), Ev::Input(b, Input::Pointer(new))) = (v.last_mut(), &e) {
            if a == b {
                *old = *new;
                return;
            }
        }
        v.push(e)
    })
}

/// Runs `f` on the main thread, where AppKit lives. Callable from any thread.
pub fn main_thread(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    CALLS.lock().unwrap().push(Box::new(f));
    if let Some(w) = WAKE.get() {
        w.wake();
    }
}

/// Works off everything that happened and draws what is due.
fn turn() {
    let mut later: Vec<Later> = vec![];
    let ran = MAC.with(|m| {
        // Called from inside a turn, by something that turn did: it will get to it.
        let Ok(mut m) = m.try_borrow_mut() else { return false };
        let Some(mac) = m.as_mut() else { return false };
        if let Err(e) = autoreleasepool(|_| mac.turn(&mut later)) {
            mac.failed = Some(e);
            later.push(Box::new(stop));
        }
        true
    });
    if ran {
        later.into_iter().for_each(|f| f());
        let calls = std::mem::take(&mut *CALLS.lock().unwrap());
        if let Some(mtm) = MainThreadMarker::new() {
            calls.into_iter().for_each(|f| f(mtm));
        }
    }
}

/// Ends the loop. `stop:` only counts once another event comes by.
fn stop() {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    app.stop(None);
    let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0, 0, None, 0, 0, 0,
    );
    if let Some(e) = e {
        app.postEvent_atStart(&e, true);
    }
}

define_class!(
    #[unsafe(super(NSApplication, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HayaiApplication"]
    struct App;
    unsafe impl NSObjectProtocol for App {}
    impl App {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, e: &NSEvent) {
            // AppKit keeps to itself that a key was released while Command is held.
            if e.r#type() == NSEventType::KeyUp && e.modifierFlags().contains(NSEventModifierFlags::Command) {
                if let Some(w) = self.keyWindow() {
                    w.sendEvent(e);
                }
                return;
            }
            unsafe { msg_send![super(self), sendEvent: e] }
        }
    }
    impl App {
        #[unsafe(method(look:))]
        fn look(&self, _n: &NSNotification) {
            push(Ev::Look);
        }
    }
    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            push(Ev::Quit);
            turn();
            NSApplicationTerminateReply::TerminateCancel // `run` returns instead, so the app can finish up
        }
        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restorable_state(&self, _app: &NSApplication) -> bool {
            true
        }
    }
);

define_class!(
    /// Popups have no title bar and still want the keyboard.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HayaiPanel"]
    struct Panel;
    unsafe impl NSObjectProtocol for Panel {}
    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

/// What every layer Hayai draws into has in common.
fn set_up_layer(l: &CAMetalLayer) {
    l.setMaximumDrawableCount(3);
    // Hayai's colours are sRGB. Saying so is what makes them right on wide gamut and HDR screens.
    l.setColorspace(CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).as_deref());
    l.setContentsGravity(unsafe { kCAGravityTopLeft });
}

fn color(c: Color) -> Retained<NSColor> {
    let [r, g, b, a] = c.f().map(|v| v as f64);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

pub(crate) fn run(mut driver: Driver, opts: WindowOptions, wake_out: SyncSender<Wake>) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("on a Mac, `run` has to be called on the main thread")?;
    let main = CFRunLoop::main().ok_or("no main loop")?;
    let wake = {
        struct Loop(CFRetained<CFRunLoop>);
        unsafe impl Send for Loop {} // waking a loop is what other threads may do
        unsafe impl Sync for Loop {}
        let l = Loop(main.clone());
        Wake::new(move || {
            let l = &l;
            l.0.wake_up()
        })
    };
    _ = WAKE.set(wake.clone());
    _ = wake_out.send(wake.clone());
    // The GPU takes longest to get ready, so it starts first and on its own.
    driver.start(None, || {
        let mut g = Gpu::new()?;
        g.stage = Some(Box::new(stage::Views));
        Ok(Box::new(g))
    }, wake)?;

    let app: Retained<App> = unsafe { msg_send![App::class(), sharedApplication] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    driver.step("AppKit ready");
    // For tests: windows open behind everything else and nobody loses the keyboard.
    let background = std::env::var_os("HAYAI_BACKGROUND").is_some();
    app.setActivationPolicy(if background { NSApplicationActivationPolicy::Accessory } else { NSApplicationActivationPolicy::Regular });

    unsafe extern "C-unwind" fn due(_: *mut CFRunLoopTimer, _: *mut c_void) {
        turn()
    }
    unsafe extern "C-unwind" fn idle(_: *mut CFRunLoopObserver, _: CFRunLoopActivity, _: *mut c_void) {
        turn()
    }
    let timer = unsafe { CFRunLoopTimer::new(None, f64::MAX, f64::MAX, 0, 0, Some(due), std::ptr::null_mut()) }.ok_or("no timer")?;
    let observer = unsafe { CFRunLoopObserver::new(None, CFRunLoopActivity::BeforeWaiting.0, true, 0, Some(idle), std::ptr::null_mut()) }.ok_or("no observer")?;
    let modes = unsafe { kCFRunLoopCommonModes };
    main.add_timer(Some(&timer), modes);
    main.add_observer(Some(&observer), modes);

    let mut mac = Mac { driver, windows: vec![], timer, mtm, background, swallowed: false, failed: None };
    mac.driver.system_momentum = true;
    mac.open(WindowId(0), &opts)?;
    mac.driver.step("window made");
    MAC.with(|m| *m.borrow_mut() = Some(mac));
    // Before the first turn, which brings the app's own menus if it has some.
    menu::set_name(&opts.title);
    menu::show(vec![], mtm);
    turn(); // The first picture is usually ready by now; AppKit still has things to do before it asks for it.
    let _tests = pretend_display(&main);
    if !background {
        app.activate();
    }
    app.run();

    main.remove_observer(Some(&observer), modes);
    let mac = MAC.with(|m| m.borrow_mut().take());
    mac.and_then(|m| m.failed).map_or(Ok(()), Err)
}

/// `HAYAI_HZ=120` stands in for a display, so tests and measurements work on a Mac whose screen is off.
fn pretend_display(main: &CFRunLoop) -> Option<CFRetained<CFRunLoopTimer>> {
    let hz: f64 = std::env::var("HAYAI_HZ").ok()?.parse().ok()?;
    PRETEND.with(|p| p.set(true));
    unsafe extern "C-unwind" fn tick(t: *mut CFRunLoopTimer, _: *mut c_void) {
        let period = unsafe { &*t }.interval();
        let ids: Vec<WindowId> = MAC.with(|m| m.borrow().iter().flat_map(|m| m.windows.iter().filter(|w| w.waiting).map(|w| w.id)).collect());
        ids.into_iter().for_each(|id| push(Ev::Tick(id, CACurrentMediaTime(), period)));
        turn();
    }
    let t = unsafe { CFRunLoopTimer::new(None, CFAbsoluteTimeGetCurrent(), 1.0 / hz, 0, 0, Some(tick), std::ptr::null_mut()) }?;
    main.add_timer(Some(&t), unsafe { kCFRunLoopCommonModes });
    Some(t)
}

impl Mac {
    fn win(&self, id: WindowId) -> Option<&Win> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn open(&mut self, id: WindowId, o: &WindowOptions) -> Result<(), String> {
        let mtm = self.mtm;
        let popup = matches!(o.kind, WindowKind::Popup { .. });
        let size = NSSize::new(o.width as f64, o.height as f64);
        let frame = NSRect::new(NSPoint::ZERO, size);
        let background = if matches!(o.backdrop, Backdrop::None) { o.background } else { Color::CLEAR };
        // Making a window takes AppKit a while. The app can lay out its content meanwhile, so it learns the size first;
        // should the scale turn out to be another one, `Resized` below says so.
        let view = View::new(mtm, id, frame);
        let layer = view.metal();
        set_up_layer(&layer);
        self.driver.open(id, RawWindow::Metal { layer: Retained::as_ptr(&layer) as *mut c_void }, background);
        let scale = NSScreen::mainScreen(mtm).map_or(1.0, |s| s.backingScaleFactor());
        self.driver.set_size(id, size.width as f32, size.height as f32, scale as f32)?;
        type M = NSWindowStyleMask;
        let mut style = M::Titled | M::Closable | M::Miniaturizable;
        if o.resizable {
            style |= M::Resizable;
        }
        if !o.decorations {
            style |= M::FullSizeContentView;
        }
        let window: Retained<NSWindow> = if popup {
            let style = M::Borderless | M::NonactivatingPanel;
            let p: Retained<Panel> = unsafe {
                let this = Panel::alloc(mtm).set_ivars(());
                msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
            };
            p.into_super().into_super()
        } else {
            unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false) }
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(&o.title));
        window.setTabbingMode(NSWindowTabbingMode::Disallowed);
        if !o.decorations && !popup {
            window.setTitlebarAppearsTransparent(true);
            window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        }
        if o.resizable && !popup {
            window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        }
        if let Some((w, h)) = o.min_size {
            window.setContentMinSize(NSSize::new(w as f64, h as f64));
        }
        let material = match o.backdrop {
            Backdrop::None => None,
            Backdrop::Mica => Some(NSVisualEffectMaterial::UnderWindowBackground),
            Backdrop::MicaAlt => Some(NSVisualEffectMaterial::Sidebar),
            Backdrop::Acrylic => Some(NSVisualEffectMaterial::Popover),
        };
        window.setBackgroundColor(Some(&color(background)));
        let opaque = background.0 >> 24 == 255;
        window.setOpaque(opaque);

        layer.setOpaque(opaque);
        match material {
            Some(m) => {
                let behind = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
                behind.setMaterial(m);
                behind.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
                view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
                behind.addSubview(&view);
                window.setContentView(Some(&behind));
            }
            None => window.setContentView(Some(&view)),
        }
        window.setDelegate(Some(ProtocolObject::from_ref(&*view)));
        window.makeFirstResponder(Some(&view));

        let (mut parent, mut anchor) = (None, Default::default());
        if let WindowKind::Popup { parent: p, anchor: a } = o.kind {
            anchor = (p, a);
            if let Some(p) = self.win(p) {
                window.setFrameOrigin(p.popup_origin(a, size, &o.place));
                parent = Some(p.window.clone());
            }
            window.setLevel(NSPopUpMenuWindowLevel);
            // Space around it means that the app draws a shadow there itself.
            window.setHasShadow(o.place.margin == 0.0);
            window.setAnimationBehavior(NSWindowAnimationBehavior::UtilityWindow);
        } else if let Some(w) = self.windows.iter().rev().find(|w| w.parent.is_none()) {
            let f = w.window.frame();
            window.cascadeTopLeftFromPoint(NSPoint::new(f.origin.x, f.origin.y + f.size.height));
            let next = window.cascadeTopLeftFromPoint(NSPoint::new(f.origin.x, f.origin.y + f.size.height));
            window.setFrameTopLeftPoint(next);
        } else {
            window.center();
            if let Some(i) = o.icon.as_ref().and_then(data::picture) {
                unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&i)) };
            }
        }

        let link = unsafe { view.displayLinkWithTarget_selector(&view, sel!(tick:)) };
        link.setPaused(true);
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        stage::add(id, Retained::into_super(view.clone()));
        let w = Win {
            #[cfg(feature = "a11y")]
            a11y: crate::a11y::Adapter::new(id, Retained::as_ptr(&view) as *mut c_void, window.backingScaleFactor() as f32),
            id, window, view, link, waiting: false, shown: false, confirm_close: o.confirm_close, parent, anchor, place: o.place, state: WindowState::default(),
            lights: o.traffic_lights,
            dark: None,
        };
        w.follow_screen(&mut self.driver);
        self.windows.push(w);
        push(Ev::Resized(id));
        Ok(())
    }

    fn close(&mut self, id: WindowId, later: &mut Vec<Later>) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let children: Vec<_> = self.windows.iter().filter(|w| w.parent.as_ref() == Some(&self.windows[i].window)).map(|w| w.id).collect();
        for c in children {
            self.close(c, later);
        }
        self.driver.close(id);
        let i = self.windows.iter().position(|w| w.id == id).unwrap();
        let w = self.windows.remove(i);
        w.link.invalidate();
        let last = self.windows.is_empty();
        if last {
            self.driver.finish();
        }
        later.push(Box::new(move || {
            #[cfg(feature = "a11y")]
            w.a11y.close();
            w.window.setDelegate(None);
            if let Some(p) = &w.parent {
                p.removeChildWindow(&w.window);
                if w.window.isKeyWindow() {
                    p.makeKeyWindow();
                }
            }
            stage::remove(w.id);
            w.window.orderOut(None);
            w.window.close();
            if last {
                stop();
            }
        }));
    }

    fn popup_origin(&self, id: WindowId, size: NSSize) -> Option<NSPoint> {
        let w = self.win(id)?;
        Some(self.win(w.anchor.0)?.popup_origin(w.anchor.1, size, &w.place))
    }

    /// The top left corner stays where it is; popups are placed again.
    fn resize(&mut self, id: WindowId, size: NSSize, later: &mut Vec<Later>) {
        let Some(w) = self.win(id).filter(|w| !w.window.styleMask().contains(NSWindowStyleMask::FullScreen)) else { return };
        let mut f = w.window.frameRectForContentRect(NSRect::new(NSPoint::ZERO, size));
        let old = w.window.frame();
        f.origin = self.popup_origin(id, size).unwrap_or(NSPoint::new(old.origin.x, old.origin.y + old.size.height - f.size.height));
        let w = w.window.clone();
        later.push(Box::new(move || w.setFrame_display(f, true)));
    }

    fn pasteboard(&self) -> Retained<NSPasteboard> {
        // Tests leave the user's clipboard alone.
        if self.background { NSPasteboard::pasteboardWithName(ns_string!("hayai-test")) } else { NSPasteboard::generalPasteboard() }
    }

    fn request(&mut self, r: Request, later: &mut Vec<Later>) -> Result<(), String> {
        let window = |m: &Mac, id| m.win(id).map(|w| w.window.clone());
        match r {
            Request::Open(id, o) => self.open(id, &o)?,
            Request::Close(id) => self.close(id, later),
            Request::Title(id, t) => _ = window(self, id).map(|w| w.setTitle(&NSString::from_str(&t))),
            Request::Cursor(id, c) => _ = self.win(id).map(|w| w.view.set_cursor(cursor(c))),
            Request::DragWindow(id) => {
                if let Some((w, e)) = self.win(id).and_then(|w| Some((w.window.clone(), w.view.last_press()?))) {
                    later.push(Box::new(move || {
                        w.performWindowDragWithEvent(&e);
                        push(Ev::Input(id, Input::PointerCancel)); // the release went to the system
                    }));
                }
            }
            Request::Minimize(id) => _ = window(self, id).map(|w| later.push(Box::new(move || w.miniaturize(None)))),
            Request::ToggleMaximize(id) => _ = window(self, id).map(|w| later.push(Box::new(move || w.zoom(None)))),
            Request::Fullscreen(id, on) => {
                if let Some(w) = window(self, id).filter(|w| w.styleMask().contains(NSWindowStyleMask::FullScreen) != on) {
                    later.push(Box::new(move || w.toggleFullScreen(None)));
                }
            }
            Request::OpenUrl(u) => {
                if let Some(u) = NSURL::URLWithString(&NSString::from_str(&u)) {
                    NSWorkspace::sharedWorkspace().openURL(&u);
                }
            }
            Request::CopyText(t) => data::copy_text(&self.pasteboard(), &t),
            Request::CopyImage(i) => data::copy_image(&self.pasteboard(), &i),
            Request::Paste(id) => {
                let p = self.pasteboard();
                let files = data::paths(&p);
                let i = if !files.is_empty() { Some(Input::PasteFiles(files)) } else { data::text(&p).map(Input::Paste).or_else(|| data::image(&p).map(Input::PasteImage)) };
                if let Some(i) = i {
                    push(Ev::Input(id, i));
                }
            }
            Request::PasteText(id) => {
                if let Some(t) = data::text(&self.pasteboard()) {
                    push(Ev::Input(id, Input::Paste(t)));
                }
            }
            Request::PasteImage(id) => {
                if let Some(i) = data::image(&self.pasteboard()) {
                    push(Ev::Input(id, Input::PasteImage(i)));
                }
            }
            Request::Size(id, w, h) => self.resize(id, NSSize::new(w as f64, h as f64), later),
            Request::Anchor(id, a) => {
                let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.parent.is_some()) else { return Ok(()) };
                w.anchor.1 = a;
                let (window, size) = (w.window.clone(), w.view.bounds().size);
                if let Some(at) = self.popup_origin(id, size) {
                    later.push(Box::new(move || window.setFrameOrigin(at)));
                }
            }
            Request::Panel(..) => {}
            Request::Icon(_, i) => {
                if let Some(i) = data::picture(&i) {
                    unsafe { NSApplication::sharedApplication(self.mtm).setApplicationIconImage(Some(&i)) };
                }
            }
            Request::Activate(id) => {
                let (app, w) = (NSApplication::sharedApplication(self.mtm), window(self, id).filter(|_| !self.background));
                later.push(Box::new(move || if let Some(w) = w {
                    app.activate();
                    w.makeKeyAndOrderFront(None);
                }));
            }
            Request::StartDrag(id, d) => {
                if let Some(v) = self.win(id).map(|w| w.view.clone()) {
                    push(Ev::Input(id, Input::PointerCancel));
                    later.push(Box::new(move || data::drag(&v, d)));
                }
            }
            Request::AcceptDrag(id, yes) => _ = self.win(id).map(|w| w.view.accept_drag(yes)),
            Request::Zones(id, z) => _ = self.win(id).map(|w| w.view.set_zones(z)),
            Request::Ime(id, at) => _ = self.win(id).map(|w| w.view.set_caret(at)),
            Request::ImeText(id, around) => {
                let (t, cursor, anchor) = around.unwrap_or_default();
                _ = self.win(id).map(|w| w.view.set_text(t, cursor, anchor));
            }
            // What a Mac does not have: windows are resized at their edges and have no menu, selecting does not copy.
            Request::ResizeWindow(..) | Request::WindowMenu(..) | Request::CopySelection(_) | Request::PasteSelection(_) | Request::Export(..) => {}
        }
        Ok(())
    }

    fn event(&mut self, e: Ev, later: &mut Vec<Later>) -> Result<(), String> {
        match e {
            Ev::Input(id, Input::CloseRequest) if self.win(id).is_some_and(|w| !w.confirm_close) => self.close(id, later),
            Ev::Input(id, Input::Button { down, .. }) if self.closes_popups(id, down, later) => {}
            Ev::Input(id, i) => {
                #[cfg(feature = "a11y")]
                if let (Input::Focus(on), Some(w)) = (&i, self.win(id)) {
                    w.a11y.focus(*on);
                }
                self.driver.input(id, i)
            }
            Ev::Tick(id, at, period) => {
                let at = Instant::now() - Duration::from_secs_f64((CACurrentMediaTime() - at).clamp(0.0, 1.0));
                self.driver.set_period(id, Duration::from_secs_f64(period.max(0.0)));
                self.driver.vsync(id, at);
                _ = self.windows.iter_mut().find(|w| w.id == id).map(|w| w.waiting = false);
            }
            Ev::Resized(id) => {
                let Some(w) = self.win(id) else { return Ok(()) };
                let (s, scale) = (w.view.bounds().size, w.window.backingScaleFactor());
                w.view.metal().setContentsScale(scale);
                self.driver.set_size(id, s.width as f32, s.height as f32, scale as f32)?;
                // The new size has to be drawn now, not at the next refresh.
                self.driver.vsync(id, Instant::now() - Duration::from_secs(1));
            }
            Ev::Live(id, on) => stage::set_in_step(id, on),
            Ev::Seen(id) => {
                let Some(w) = self.windows.iter().find(|w| w.id == id) else { return Ok(()) };
                w.follow_screen(&mut self.driver);
                if w.window.occlusionState().contains(NSWindowOcclusionState::Visible) {
                    self.driver.vsync(id, Instant::now());
                }
            }
            Ev::Resigned(id) => {
                // A popup goes away with a click elsewhere, but not when that opened a popup of its own.
                let Some(w) = self.win(id).filter(|w| w.parent.is_some() && w.shown && w.place.grab) else { return Ok(()) };
                let window = w.window.clone();
                if !self.windows.iter().any(|w| w.parent.as_ref() == Some(&window)) {
                    self.close(id, later);
                }
            }
            Ev::Look => {
                let mtm = self.mtm;
                later.push(Box::new(move || system::tell(mtm)));
            }
            Ev::State(id) => {
                let active = NSApplication::sharedApplication(self.mtm).isActive();
                let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.shown) else { return Ok(()) };
                let fullscreen = w.window.styleMask().contains(NSWindowStyleMask::FullScreen);
                let s = WindowState {
                    // A popup does not make its window look unused.
                    active: active && if w.parent.is_some() { w.window.isKeyWindow() } else { w.window.isMainWindow() },
                    maximized: !fullscreen && w.parent.is_none() && w.window.isZoomed(), fullscreen, ..Default::default()
                };
                if std::mem::replace(&mut w.state, s) != s {
                    self.driver.input(id, Input::State(s));
                }
            }
            Ev::Quit => {
                let ids: Vec<_> = self.windows.iter().filter(|w| w.parent.is_none()).map(|w| (w.id, w.confirm_close)).collect();
                for (id, ask) in ids {
                    if ask {
                        self.driver.input(id, Input::CloseRequest);
                    } else {
                        self.close(id, later);
                    }
                }
            }
        }
        Ok(())
    }

    /// A press outside of a popup closes it, and like with the system's menus does nothing else.
    fn closes_popups(&mut self, id: WindowId, down: bool, later: &mut Vec<Later>) -> bool {
        if !down {
            return std::mem::take(&mut self.swallowed);
        }
        let Some(w) = self.win(id) else { return false };
        // The space for a shadow is not part of a popup.
        let (at, size, m) = (w.view.pointer(), w.view.bounds().size, w.place.margin as f64);
        let missed = m > 0.0 && (at.x < m || at.y < m || at.x > size.width - m || at.y > size.height - m);
        let (mut above, mut inside) = (if missed { w.parent.clone() } else { Some(w.window.clone()) }, vec![]);
        while let Some(w) = above {
            above = self.windows.iter().find(|o| o.window == w).and_then(|w| w.parent.clone());
            inside.push(w);
        }
        let popup = w.parent.is_some() && !missed;
        let gone: Vec<_> = self.windows.iter().filter(|w| w.parent.is_some() && w.shown && w.place.grab && !inside.contains(&w.window)).map(|w| w.id).collect();
        self.swallowed = !gone.is_empty() && !popup;
        gone.into_iter().for_each(|id| self.close(id, later));
        self.swallowed
    }

    fn turn(&mut self, later: &mut Vec<Later>) -> Result<(), String> {
        self.driver.check_gpu()?;
        loop {
            for e in EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut())) {
                self.event(e, later)?;
            }
            for r in self.driver.pump()? {
                self.request(r, later)?;
            }
            if EVENTS.with(|v| v.borrow().is_empty()) {
                break;
            }
        }
        for i in 0..self.windows.len() {
            #[cfg(feature = "a11y")]
            self.windows[i].a11y.update(self.windows[i].window.backingScaleFactor() as f32);
            let id = self.windows[i].id;
            let drew = self.driver.draw(id, &mut || {})?;
            let w = &mut self.windows[i];
            w.place_lights();
            // The title bar and native parts go with what is in the window, whatever the rest of the desktop is like.
            let dark = self.driver.brightness(id);
            if std::mem::replace(&mut w.dark, dark) != dark {
                let (window, name) = (w.window.clone(), dark.map(|d| unsafe { if d { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } }));
                later.push(Box::new(move || window.setAppearance(name.and_then(NSAppearance::appearanceNamed).as_deref())));
            }
            w.waiting |= drew;
            if drew && !w.shown {
                w.shown = true;
                w.show(self.background, later);
            }
            // Refreshes are only wanted while something moves. Asleep otherwise.
            let paused = !w.waiting && self.driver.due(id).is_none();
            if w.link.isPaused() != paused {
                w.link.setPaused(paused);
            }
        }
        let next = self.windows.iter().filter_map(|w| self.driver.due(w.id)).min();
        self.timer.set_next_fire_date(match next {
            Some(t) => CFAbsoluteTimeGetCurrent() + t.saturating_duration_since(Instant::now()).as_secs_f64(),
            None => f64::MAX,
        });
        Ok(())
    }
}

impl Win {
    /// Shown only once its first picture is there, so it never flashes empty.
    fn show(&self, background: bool, later: &mut Vec<Later>) {
        let (w, parent, id, grab) = (self.window.clone(), self.parent.clone(), self.id, self.place.grab);
        later.push(Box::new(move || {
            CATransaction::flush();
            stage::set_in_step(id, false);
            if let Some(p) = parent {
                unsafe { p.addChildWindow_ordered(&w, NSWindowOrderingMode::Above) };
                w.invalidateShadow(); // it follows the shape that is there now
                if grab {
                    w.makeKeyWindow();
                }
            } else if background {
                w.orderBack(None);
            } else {
                w.makeKeyAndOrderFront(None);
            }
            push(Ev::State(id));
        }));
    }

    /// Where a popup of this window goes on the screen. `size` includes its margin.
    fn popup_origin(&self, anchor: [f32; 4], size: NSSize, p: &Place) -> NSPoint {
        let [x, y, w, h] = anchor.map(|v| v as f64);
        let a = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let a = self.window.convertRectToScreen(self.view.convertRect_toView(a, None));
        popup_place(a, size, self.window.screen().map_or(a, |s| s.visibleFrame()), p)
    }

    fn follow_screen(&self, driver: &mut Driver) {
        let hz = self.window.screen().map_or(60, |s| s.maximumFramesPerSecond()).max(30) as f32;
        // Scrolling and springs get everything the display can do, ProMotion included.
        self.link.setPreferredFrameRateRange(CAFrameRateRange::new(hz.min(60.0), hz, hz));
        driver.set_period(self.id, Duration::from_secs_f32(1.0 / hz));
    }

    /// AppKit moves the close button and its friends back whenever it lays the title bar out, so every turn looks.
    fn place_lights(&self) {
        let Some((x, y)) = self.lights.filter(|_| !self.window.styleMask().contains(NSWindowStyleMask::FullScreen)) else { return };
        let kinds = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton];
        let buttons: Vec<_> = kinds.iter().filter_map(|k| self.window.standardWindowButton(*k)).collect();
        let Some(first) = buttons.first() else { return };
        // The bar's holder has to be tall enough, or the buttons get cut off and take no clicks.
        let Some(bar) = (unsafe { first.superview() }) else { return };
        let Some(holder) = (unsafe { bar.superview() }) else { return };
        let (left, size) = (first.frame().origin.x, first.frame().size);
        let height = y as f64 * 2.0 + size.height;
        let mut f = holder.frame();
        let top = self.window.frame().size.height - height;
        if (f.origin.y, f.size.height, left) == (top, height, x as f64) {
            return;
        }
        (f.origin.y, f.size.height) = (top, height);
        holder.setFrame(f);
        for b in &buttons {
            let mut o = b.frame().origin;
            o.x += x as f64 - left;
            o.y = (height - size.height) / 2.0;
            b.setFrameOrigin(o);
        }
    }
}

/// On the wished side of the anchor if there is room, on the other one otherwise, and always on the screen.
/// Screens count from the bottom left.
fn popup_place(a: NSRect, size: NSSize, room: NSRect, p: &Place) -> NSPoint {
    let (m, gap) = (p.margin as f64, p.gap as f64);
    let (w, h) = (size.width - 2.0 * m, size.height - 2.0 * m);
    let (left, bottom, right, top) = (room.origin.x, room.origin.y, room.origin.x + room.size.width, room.origin.y + room.size.height);
    let (a0, a1, b0, b1) = (a.origin.x, a.origin.x + a.size.width, a.origin.y, a.origin.y + a.size.height);
    // Before and after the anchor on one axis: the first unless only the other one fits.
    let pick = |wish: f64, other: f64, len: f64, lo: f64, hi: f64| {
        let fits = |v: f64| v >= lo && v + len <= hi;
        if !fits(wish) && fits(other) { other } else { wish }
    };
    let (below, above, before, after) = (b0 - gap - h, b1 + gap, a0 - gap - w, a1 + gap);
    let across = |start: f64, center: f64, end: f64| match p.align { Align::Center => center, Align::End => end, _ => start };
    let (x, y) = match p.side {
        Side::Below => (across(a0, (a0 + a1 - w) / 2.0, a1 - w), pick(below, above, h, bottom, top)),
        Side::Above => (across(a0, (a0 + a1 - w) / 2.0, a1 - w), pick(above, below, h, bottom, top)),
        Side::Left => (pick(before, after, w, left, right), across(b1 - h, (b0 + b1 - h) / 2.0, b0)),
        Side::Right => (pick(after, before, w, left, right), across(b1 - h, (b0 + b1 - h) / 2.0, b0)),
    };
    NSPoint::new((x.min(right - w).max(left) - m).round(), (y.max(bottom).min(top - h) - m).round())
}

fn cursor(c: Cursor) -> Option<Retained<NSCursor>> {
    Some(match c {
        Cursor::Arrow => NSCursor::arrowCursor(),
        Cursor::Hand => NSCursor::pointingHandCursor(),
        Cursor::Text => NSCursor::IBeamCursor(),
        Cursor::Grab => NSCursor::openHandCursor(),
        Cursor::Grabbing => NSCursor::closedHandCursor(),
        #[allow(deprecated)]
        Cursor::ResizeH => NSCursor::resizeLeftRightCursor(),
        #[allow(deprecated)]
        Cursor::ResizeV => NSCursor::resizeUpDownCursor(),
        // New in macOS 15.
        Cursor::ResizeNwse | Cursor::ResizeNesw if NSCursor::class().responds_to(sel!(frameResizeCursorFromPosition:inDirections:)) => {
            let from = if c == Cursor::ResizeNwse { NSCursorFrameResizePosition::TopLeft } else { NSCursorFrameResizePosition::TopRight };
            NSCursor::frameResizeCursorFromPosition_inDirections(from, NSCursorFrameResizeDirections::All)
        }
        Cursor::ZoomIn if NSCursor::class().responds_to(sel!(zoomInCursor)) => NSCursor::zoomInCursor(),
        Cursor::ZoomOut if NSCursor::class().responds_to(sel!(zoomOutCursor)) => NSCursor::zoomOutCursor(),
        Cursor::Copy => NSCursor::dragCopyCursor(),
        Cursor::Move => NSCursor::openHandCursor(),
        Cursor::Crosshair => NSCursor::crosshairCursor(),
        Cursor::NotAllowed => NSCursor::operationNotAllowedCursor(),
        Cursor::Hidden => {
            // An empty picture: unlike `hide`, nothing has to be undone later.
            let i = NSImage::initWithSize(objc2::AnyThread::alloc(), NSSize::new(1.0, 1.0));
            NSCursor::initWithImage_hotSpot(objc2::AnyThread::alloc(), &i, NSPoint::ZERO)
        }
        _ => NSCursor::arrowCursor(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_stay_on_the_screen() {
        let r = |x: f64, y: f64, w: f64, h: f64| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let room = r(0.0, 50.0, 1000.0, 900.0);
        let s = NSSize::new(200.0, 300.0);
        let p = Place::default();
        let at = |a: NSRect, p: Place| {
            let o = popup_place(a, s, room, &p);
            (o.x, o.y)
        };
        assert_eq!(at(r(100.0, 600.0, 80.0, 30.0), p), (100.0, 300.0));
        assert_eq!(at(r(100.0, 200.0, 80.0, 30.0), p), (100.0, 230.0), "flips above");
        assert_eq!(at(r(950.0, 600.0, 80.0, 30.0), p), (800.0, 300.0), "moves left");
        assert_eq!(at(r(300.0, 600.0, 80.0, 30.0), Place { gap: 5.0, align: Align::Center, ..p }), (240.0, 295.0));
        assert_eq!(at(r(300.0, 600.0, 80.0, 30.0), Place { side: Side::Right, gap: 5.0, ..p }), (385.0, 330.0));
        assert_eq!(at(r(900.0, 600.0, 80.0, 30.0), Place { side: Side::Right, ..p }), (700.0, 330.0), "flips to the left");
        // The space for the shadow does not count.
        assert_eq!(at(r(300.0, 600.0, 80.0, 30.0), Place { margin: 20.0, ..p }), (280.0, 320.0));
    }
}
