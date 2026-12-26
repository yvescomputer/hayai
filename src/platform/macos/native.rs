//! Real AppKit views in Hayai's tree. The app thread describes them, the main thread makes and owns them.

use super::main_thread;
use crate::{
    app::post,
    reactive::{Signal, effect, on_cleanup, untrack},
    scene::System,
    ui::{El, col},
};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::{AnyObject, NSObject}, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSString};
use rustc_hash::FxHashMap;
use std::{
    cell::RefCell,
    sync::{Mutex, atomic::{AtomicU32, Ordering}},
};

type Make = Box<dyn FnOnce(MainThreadMarker) -> Retained<NSView> + Send>;
type OnSize = Box<dyn FnOnce(f32, f32) + Send>;

static NEXT: AtomicU32 = AtomicU32::new(1);
static NEW: Mutex<Vec<(u32, Make, OnSize)>> = Mutex::new(vec![]);
thread_local!(static VIEWS: RefCell<FxHashMap<u32, Retained<NSView>>> = RefCell::default());

pub(super) fn view(id: u32) -> Option<Retained<NSView>> {
    VIEWS.with(|v| v.borrow().get(&id).cloned())
}

/// Makes the views among `ids` that do not exist yet.
pub(super) fn make(ids: impl Iterator<Item = u32>, mtm: MainThreadMarker) {
    for id in ids {
        if VIEWS.with(|v| v.borrow().contains_key(&id)) {
            continue;
        }
        let found = {
            let mut new = NEW.lock().unwrap();
            new.iter().position(|n| n.0 == id).map(|i| new.swap_remove(i))
        };
        if let Some((_, f, on_size)) = found {
            let v = f(mtm);
            let s = v.fittingSize();
            VIEWS.with(|m| m.borrow_mut().insert(id, v));
            post(move || on_size(s.width as f32, s.height as f32));
        }
    }
}

/// A real AppKit view as an element. `make` runs on the main thread, when the element first shows.
/// Without a size of its own the element takes the one the view asks for.
///
/// Hayai can draw over it, move it, scroll it and fade it, but not rotate or blur it.
pub fn native_view(make: impl FnOnce(MainThreadMarker) -> Retained<NSView> + Send + 'static) -> El {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let el = col().props(|p| p.system = Some(System::View(id)));
    let on_size = move |w: f32, h: f32| el.own_size(w, h);
    NEW.lock().unwrap().push((id, Box::new(make), Box::new(on_size)));
    on_cleanup(move || {
        NEW.lock().unwrap().retain(|n| n.0 != id);
        main_thread(move |_| _ = VIEWS.with(|v| v.borrow_mut().remove(&id)));
    });
    el
}

/// Runs `f` with the view of an element made by `native_view`, on the main thread.
pub fn with_native<V: objc2::ClassType + objc2::DowncastTarget + 'static>(el: El, f: impl FnOnce(&V) + Send + 'static) {
    let Some(System::View(id)) = el.system() else { return };
    main_thread(move |mtm| {
        make([id].into_iter(), mtm);
        if let Some(v) = view(id).and_then(|v| v.downcast::<V>().ok()) {
            f(&v)
        }
    });
}

// ---- Ready-made controls ----

type OnAction = Box<dyn Fn(&AnyObject)>;

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "HayaiAction"]
    #[ivars = OnAction]
    pub(super) struct Action;
    unsafe impl NSObjectProtocol for Action {}
    impl Action {
        #[unsafe(method(act:))]
        fn act(&self, sender: &AnyObject) {
            (self.ivars())(sender)
        }
    }
);

impl Action {
    pub fn new(mtm: MainThreadMarker, f: impl Fn(&AnyObject) + 'static) -> Retained<Action> {
        let this = Self::alloc(mtm).set_ivars(Box::new(f) as OnAction);
        unsafe { msg_send![super(this), init] }
    }
}

/// Calls `f` on the main thread when the user uses the control. To get to signals from there, see `on_app`.
pub fn connect(c: &NSControl, mtm: MainThreadMarker, f: impl Fn(&NSControl) + 'static) {
    // A control does not keep its target alive, so it is attached to it.
    let a = Action::new(mtm, move |c| if let Some(c) = c.downcast_ref() { f(c) });
    static KEY: u8 = 0;
    unsafe {
        c.setTarget(Some(&a));
        c.setAction(Some(sel!(act:)));
        objc2::ffi::objc_setAssociatedObject(
            (c as *const NSControl).cast_mut().cast(), (&raw const KEY).cast(), Retained::as_ptr(&a).cast_mut().cast(), objc2::ffi::OBJC_ASSOCIATION_RETAIN,
        );
    }
}

/// What the closure of a `native_view` calls to get back to the app thread, where the signals are: `f` stays there and
/// the main thread calls it by number, since app code is not `Send`.
pub fn on_app<T: Send + 'static>(f: impl Fn(T) + 'static) -> impl Fn(T) + Send + 'static {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    thread_local!(static CALLS: RefCell<FxHashMap<u32, std::rc::Rc<dyn Fn(Box<dyn std::any::Any>)>>> = RefCell::default());
    let call = std::rc::Rc::new(move |v: Box<dyn std::any::Any>| if let Ok(v) = v.downcast::<T>() { f(*v) });
    CALLS.with(|c| c.borrow_mut().insert(id, call));
    on_cleanup(move || {
        let f = CALLS.with(|c| c.borrow_mut().remove(&id));
        drop(f);
    });
    move |v| {
        post(move || {
            if let Some(f) = CALLS.with(|c| c.borrow().get(&id).cloned()) {
                f(Box::new(v))
            }
        })
    }
}

/// The system's push button. On macOS 26 and later it is made of glass.
pub fn native_button(title: impl Into<String>, on_click: impl Fn() + 'static) -> El {
    let (title, call) = (title.into(), on_app(move |()| on_click()));
    native_view(move |mtm| {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(&title), None, None, mtm) };
        b.setBezelStyle(if super::stage::liquid() { NSBezelStyle::Glass } else { NSBezelStyle::Push });
        connect(&b, mtm, move |_| call(()));
        b.into_super().into_super()
    })
}

/// The system's switch, both ways bound to `on`.
pub fn native_switch(on: Signal<bool>) -> El {
    let (first, call) = (untrack(|| on.get()), on_app(move |v| on.set(v)));
    let el = native_view(move |mtm| {
        let s = NSSwitch::new(mtm);
        s.setState(first as isize);
        connect(&s, mtm, move |c| call(c.integerValue() != 0));
        s.into_super().into_super()
    });
    effect(move || {
        let v = on.get();
        with_native::<NSSwitch>(el, move |s| if s.state() != v as isize { s.setState(v as isize) });
    });
    el
}

/// The system's slider, both ways bound to `value`.
pub fn native_slider(from: f64, to: f64, value: Signal<f64>) -> El {
    let (first, call) = (untrack(|| value.get()), on_app(move |v| value.set(v)));
    let el = native_view(move |mtm| {
        let s = NSSlider::new(mtm);
        s.setMinValue(from);
        s.setMaxValue(to);
        s.setDoubleValue(first);
        connect(&s, mtm, move |c| call(c.doubleValue()));
        s.into_super().into_super()
    }).min_w(120.0);
    effect(move || {
        let v = value.get();
        with_native::<NSSlider>(el, move |s| if s.doubleValue() != v { s.setDoubleValue(v) });
    });
    el
}

