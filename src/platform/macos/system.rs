//! The user's preferences, file dialogs and notifications.

use super::{MAC, main_thread};
use crate::{
    base::Color,
    platform::{Chosen, OnClick},
    system::{Clicked, FileDialog, FileKind, Notification, Prefs},
};
use block2::{Block, RcBlock};
use objc2::{
    AnyThread, ClassType, MainThreadMarker, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    sync::OnceLock,
};

// ---- Preferences ----

static REPORT: OnceLock<fn(Prefs)> = OnceLock::new();
thread_local!(static TOLD: RefCell<Option<Prefs>> = const { RefCell::new(None) });

pub(crate) fn preferences(report: fn(Prefs)) -> Prefs {
    _ = REPORT.set(report);
    main_thread(watch);
    // AppKit answers on the main thread only. Whether it is dark can be read from here, so nothing flashes.
    let style = NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle"));
    Prefs { dark: style.is_some_and(|s| s.to_string() == "Dark"), ..Default::default() }
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses.
    #[unsafe(super(NSObject))]
    struct Watcher;

    impl Watcher {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn changed(&self, _path: Option<&NSString>, _of: Option<&AnyObject>, _change: Option<&AnyObject>, _context: *mut std::ffi::c_void) {
            main_thread(tell);
        }
    }
);

fn watch(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let look = sel!(look:);
    // SAFETY: the app object has this method and lives as long as the program.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&app, look, Some(NSSystemColorsDidChangeNotification), None);
        let c = NSWorkspace::sharedWorkspace().notificationCenter();
        c.addObserver_selector_name_object(&app, look, Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification), None);
        // Dark or light. The windows do not hear of it, as each has the look of its own content.
        let w: Retained<Watcher> = msg_send![Watcher::class(), new];
        app.addObserver_forKeyPath_options_context(&w, ns_string!("effectiveAppearance"), NSKeyValueObservingOptions::New, std::ptr::null_mut());
        std::mem::forget(w);
    }
    tell(mtm);
}

/// Reports the preferences if anybody asked and they are not what was said last.
pub(super) fn tell(mtm: MainThreadMarker) {
    let Some(report) = REPORT.get() else { return };
    let look = NSApplication::sharedApplication(mtm).effectiveAppearance();
    let dark = unsafe { look.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua])) }
        .is_some_and(|n| &*n == unsafe { NSAppearanceNameDarkAqua });
    // The accent is a little different in dark and light, so it is asked for in the look of the app.
    let accent = Cell::new(None);
    look.performAsCurrentDrawingAppearance(&RcBlock::new(|| {
        if let Some(c) = NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) {
            accent.set(Some([c.redComponent(), c.greenComponent(), c.blueComponent()]));
        }
    }));
    let w = NSWorkspace::sharedWorkspace();
    let p = Prefs {
        dark,
        accent: accent.get().map(|c| Color(c.iter().rev().fold(255, |a, v| a << 8 | (v.clamp(0.0, 1.0) * 255.0).round() as u32))),
        high_contrast: w.accessibilityDisplayShouldIncreaseContrast(),
        reduced_motion: w.accessibilityDisplayShouldReduceMotion(),
        ..Default::default()
    };
    if TOLD.replace(Some(p.clone())).as_ref() != Some(&p) {
        report(p);
    }
}

// ---- File dialogs ----

fn path(u: &NSURL) -> Option<PathBuf> {
    Some(u.path()?.to_string().into())
}

pub(crate) fn file_dialog(d: FileDialog, done: Chosen) {
    main_thread(move |mtm| {
        let open = (d.kind != FileKind::Save).then(|| NSOpenPanel::openPanel(mtm));
        let panel: Retained<NSSavePanel> = open.clone().map_or_else(|| NSSavePanel::savePanel(mtm), Retained::into_super);
        if let Some(o) = &open {
            o.setCanChooseFiles(d.kind == FileKind::Open);
            o.setCanChooseDirectories(d.kind == FileKind::Folder);
            o.setAllowsMultipleSelection(d.many);
        }
        panel.setCanCreateDirectories(d.kind != FileKind::Open);
        if !d.title.is_empty() {
            // On a sheet only the message can be seen.
            panel.setTitle(Some(&NSString::from_str(&d.title)));
            panel.setMessage(Some(&NSString::from_str(&d.title)));
        }
        if !d.name.is_empty() {
            panel.setNameFieldStringValue(&NSString::from_str(&d.name));
        }
        if let Some(f) = &d.folder {
            panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&f.to_string_lossy()))));
        }
        let types = types(&d.filters);
        if !types.is_empty() {
            unsafe { msg_send![&*panel, setAllowedContentTypes: &*NSArray::from_retained_slice(&types)] }
            // Lets the user switch between them, from macOS 15 on. Panels for opening have no such thing, whatever they say.
            if d.kind == FileKind::Save && types.len() > 1 && panel.respondsToSelector(sel!(setShowsContentTypes:)) {
                panel.setShowsContentTypes(true);
            }
        }
        let done = Cell::new(Some(done));
        let p = panel.clone();
        let end = RcBlock::new(move |r: NSModalResponse| {
            let files = match &open {
                _ if r != NSModalResponseOK => vec![],
                Some(o) => o.URLs().iter().filter_map(|u| path(&u)).collect(),
                None => p.URL().and_then(|u| path(&u)).into_iter().collect(),
            };
            if let Some(d) = done.take() {
                d(files);
            }
        });
        let window = MAC.with(|m| m.borrow().as_ref().and_then(|m| m.win(d.window)).map(|w| w.window.clone()));
        match window {
            Some(w) => panel.beginSheetModalForWindow_completionHandler(&w, &end),
            None => panel.beginWithCompletionHandler(&end),
        }
    });
}

/// File endings as the system's types. Nothing if any file will do.
fn types(filters: &[(String, Vec<String>)]) -> Vec<Retained<AnyObject>> {
    let endings: Vec<&String> = filters.iter().flat_map(|f| &f.1).collect();
    let Some(class) = AnyClass::get(c"UTType").filter(|_| !endings.iter().any(|e| *e == "*" || e.is_empty())) else { return vec![] };
    endings.into_iter().filter_map(|e| unsafe { msg_send![class, typeWithFilenameExtension: &*NSString::from_str(e)] }).collect()
}

// ---- Notifications ----

thread_local! {
    static ASKED: RefCell<HashMap<String, OnClick>> = RefCell::new(HashMap::new());
    static CENTER: RefCell<Option<Center>> = const { RefCell::new(None) };
}
struct Center {
    center: Retained<AnyObject>,
    _delegate: Retained<Delegate>,
    /// Kinds of notifications, told apart by their buttons.
    kinds: Vec<(Vec<String>, Retained<AnyObject>)>,
    count: u32,
}

const DISMISSED: &str = "com.apple.UNNotificationDismissActionIdentifier";

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "HayaiNotified"]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    impl Delegate {
        /// Shown even while the app is in front: the app decided to send it.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &AnyObject, _n: &AnyObject, done: &Block<dyn Fn(usize)>) {
            done.call((1 << 1 | 1 << 3 | 1 << 4,)) // sound, list, banner
        }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &AnyObject, r: &AnyObject, done: &Block<dyn Fn()>) {
            let (action, id) = unsafe {
                let action: Retained<NSString> = msg_send![r, actionIdentifier];
                let n: Retained<AnyObject> = msg_send![r, notification];
                let request: Retained<AnyObject> = msg_send![&*n, request];
                let id: Retained<NSString> = msg_send![&*request, identifier];
                (action.to_string(), id.to_string())
            };
            let what = match action.as_str() {
                DISMISSED => None,
                a => Some(a.parse().map_or(Clicked::Body, Clicked::Button)),
            };
            main_thread(move |_| answer(&id, what));
            done.call(());
        }
    }
);

fn answer(id: &str, what: Option<Clicked>) {
    if let Some(f) = ASKED.with(|a| a.borrow_mut().remove(id)) {
        f(what);
    }
}

fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    // Loaded with the first notification, because most apps never show one.
    static LOADED: OnceLock<()> = OnceLock::new();
    LOADED.get_or_init(|| {
        _ = NSBundle::bundleWithPath(ns_string!("/System/Library/Frameworks/UserNotifications.framework")).map(|b| unsafe { b.load() });
    });
    AnyClass::get(name)
}

pub(crate) fn notify(n: Notification, done: Option<OnClick>) {
    main_thread(move |_| {
        // Programs that are not in a bundle have no notifications: asking for the centre would end them.
        let id = NSBundle::mainBundle().bundleIdentifier().and_then(|_| show(&n));
        match (id, done) {
            (Some(id), Some(f)) => _ = ASKED.with(|a| a.borrow_mut().insert(id, f)),
            (None, Some(f)) => f(None),
            _ => {}
        }
    });
}

fn show(n: &Notification) -> Option<String> {
    CENTER.with(|c| {
        let mut c = c.borrow_mut();
        let c = match &mut *c {
            Some(c) => c,
            none => {
                let center: Retained<AnyObject> = unsafe { msg_send![class(c"UNUserNotificationCenter")?, currentNotificationCenter] };
                let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
                unsafe { msg_send![&*center, setDelegate: &*delegate] }
                none.insert(Center { center, _delegate: delegate, kinds: vec![], count: 0 })
            }
        };
        c.count += 1;
        let (id, kind) = (format!("hayai-{}-{}", std::process::id(), c.count), n.buttons.join("\n"));
        if !c.kinds.iter().any(|k| k.0 == n.buttons) {
            c.kinds.push((n.buttons.clone(), category(&kind, &n.buttons)?));
            let all = NSSet::from_retained_slice(&c.kinds.iter().map(|k| k.1.clone()).collect::<Vec<_>>());
            unsafe { msg_send![&*c.center, setNotificationCategories: &*all] }
        }
        let request = request(n, &id, &kind)?;
        let (center, name) = (c.center.clone(), id.clone());
        let added = {
            let name = name.clone();
            RcBlock::new(move |e: *mut NSError| {
                if !e.is_null() {
                    let name = name.clone();
                    main_thread(move |_| answer(&name, None));
                }
            })
        };
        // The system asks the user once, with the first notification.
        let allowed = RcBlock::new(move |yes: Bool, _: *mut NSError| {
            if yes.as_bool() {
                unsafe { msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: &*added] }
            } else {
                let name = name.clone();
                main_thread(move |_| answer(&name, None));
            }
        });
        unsafe { msg_send![&*c.center, requestAuthorizationWithOptions: 1usize << 1 | 1 << 2, completionHandler: &*allowed] } // sound, alert
        Some(id)
    })
}

/// A kind of notification with these buttons. It also reports when it is dismissed.
fn category(id: &str, buttons: &[String]) -> Option<Retained<AnyObject>> {
    let (action, category) = (class(c"UNNotificationAction")?, class(c"UNNotificationCategory")?);
    let actions: Vec<Retained<AnyObject>> = buttons.iter().enumerate().map(|(i, b)| unsafe {
        // 4: brings the app to the front.
        msg_send![action, actionWithIdentifier: &*NSString::from_str(&i.to_string()), title: &*NSString::from_str(b), options: 4usize]
    }).collect();
    let none = NSArray::<NSString>::new();
    Some(unsafe {
        msg_send![category, categoryWithIdentifier: &*NSString::from_str(id), actions: &*NSArray::from_retained_slice(&actions), intentIdentifiers: &*none, options: 1usize]
    })
}

fn request(n: &Notification, id: &str, kind: &str) -> Option<Retained<AnyObject>> {
    let content: Retained<AnyObject> = unsafe { msg_send![class(c"UNMutableNotificationContent")?, new] };
    unsafe {
        let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&n.title)];
        let _: () = msg_send![&*content, setBody: &*NSString::from_str(&n.body)];
        let _: () = msg_send![&*content, setCategoryIdentifier: &*NSString::from_str(kind)];
        if n.urgent {
            let sound: Retained<AnyObject> = msg_send![class(c"UNNotificationSound")?, defaultSound];
            let _: () = msg_send![&*content, setSound: &*sound];
            let _: () = msg_send![&*content, setInterruptionLevel: 2usize]; // time sensitive
        }
        Some(msg_send![class(c"UNNotificationRequest")?, requestWithIdentifier: &*NSString::from_str(id), content: &*content, trigger: std::ptr::null::<AnyObject>()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_can_be_built() {
        let n = Notification::new("Title", "Body").button("Show").button("Later").urgent();
        let c = category("a", &n.buttons).unwrap();
        let actions: Retained<NSArray<AnyObject>> = unsafe { msg_send![&*c, actions] };
        assert_eq!(actions.len(), 2);
        let r = request(&n, "id", "a").unwrap();
        let id: Retained<NSString> = unsafe { msg_send![&*r, identifier] };
        assert_eq!(id.to_string(), "id");
    }

    #[test]
    fn endings_become_types() {
        let f = |e: &[&str]| types(&[("x".into(), e.iter().map(|e| e.to_string()).collect())]).len();
        assert_eq!((f(&["png", "jpg"]), f(&["png", "*"]), f(&[])), (2, 0, 0));
    }
}
