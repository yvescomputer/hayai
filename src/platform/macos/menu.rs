//! The menu bar.

use super::{main_thread, native::{Action, on_app}};
use crate::{
    input::{Key, Mods},
    menu::{AppMenu, What},
    ui::first_key,
};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::{AnyObject, Sel}, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::sync::OnceLock;

/// The same without anything tied to the app thread.
enum Entry {
    Separator,
    Run { title: String, keys: Option<(Mods, Key)>, disabled: bool, checked: bool, run: Box<dyn Fn(()) + Send> },
    Sub(Bar),
}
pub(super) struct Bar {
    title: String,
    entries: Vec<Entry>,
}

fn take(m: AppMenu) -> Bar {
    let entries = m.items.into_iter().map(|i| match i.what {
        What::Separator => Entry::Separator,
        What::Note(_) => Entry::Run { title: i.title, keys: None, disabled: true, checked: false, run: Box::new(|()| ()) },
        What::Sub(m) => Entry::Sub(take(m)),
        What::Run(f) => Entry::Run { title: i.title, keys: first_key(&i.keys), disabled: i.disabled, checked: i.checked == Some(true), run: Box::new(on_app(move |()| f())) },
    });
    Bar { title: m.title, entries: entries.collect() }
}

pub(crate) fn menu_bar(menus: Vec<AppMenu>) {
    let bars: Vec<Bar> = menus.into_iter().map(take).collect();
    main_thread(move |mtm| show(bars, mtm));
}

static NAME: OnceLock<String> = OnceLock::new();

/// A bundled app has a name; one started from a terminal goes by its first window.
pub(super) fn set_name(title: &str) {
    let bundle = NSBundle::mainBundle().objectForInfoDictionaryKey(ns_string!("CFBundleName")).and_then(|n| n.downcast::<NSString>().ok());
    _ = NAME.set(bundle.map_or(title.to_string(), |n| n.to_string()));
}

fn item(title: &str, act: Option<Sel>, key: &str, mods: NSEventModifierFlags, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), act, &NSString::from_str(key)) };
    i.setKeyEquivalentModifierMask(mods);
    i
}

fn submenu(menu: &NSMenu, title: &str, mtm: MainThreadMarker) -> Retained<NSMenu> {
    let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    let i = item(title, None, "", NSEventModifierFlags::empty(), mtm);
    i.setSubmenu(Some(&m));
    menu.addItem(&i);
    m
}

pub(super) fn show(bars: Vec<Bar>, mtm: MainThreadMarker) {
    use NSEventModifierFlags as F;
    let app = NSApplication::sharedApplication(mtm);
    let name = NAME.get().map_or("App", |n| n);
    let bar = NSMenu::new(mtm);
    let (cmd, opt, shift) = (F::Command, F::Command | F::Option, F::Command | F::Shift);
    let add = |m: &NSMenu, title: &str, act: Sel, key: &str, mods: F| m.addItem(&item(title, Some(act), key, mods, mtm));
    let line = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));

    // A menu that is called like the app is the application menu: what it has comes first, the system's entries after it.
    let (own, bars): (Vec<_>, Vec<_>) = bars.into_iter().partition(|b| b.title == *name);
    let m = submenu(&bar, name, mtm);
    if own.is_empty() {
        add(&m, &format!("About {name}"), sel!(orderFrontStandardAboutPanel:), "", cmd);
    }
    own.into_iter().for_each(|b| fill(&m, b.entries, mtm));
    line(&m);
    let services = submenu(&m, "Services", mtm);
    app.setServicesMenu(Some(&services));
    line(&m);
    add(&m, &format!("Hide {name}"), sel!(hide:), "h", cmd);
    add(&m, "Hide Others", sel!(hideOtherApplications:), "h", opt);
    add(&m, "Show All", sel!(unhideAllApplications:), "", cmd);
    line(&m);
    add(&m, &format!("Quit {name}"), sel!(terminate:), "q", cmd);

    let has = |t: &str| bars.iter().any(|b| b.title == t);
    let (edit, window) = (has("Edit"), has("Window"));
    // File comes before Edit, everything else after it.
    let (files, others): (Vec<_>, Vec<_>) = bars.into_iter().partition(|b| b.title == "File");
    files.into_iter().for_each(|b| fill(&submenu(&bar, &b.title, mtm), b.entries, mtm));
    if !edit {
        let m = submenu(&bar, "Edit", mtm);
        add(&m, "Undo", sel!(undo:), "z", cmd);
        add(&m, "Redo", sel!(redo:), "z", shift);
        line(&m);
        add(&m, "Cut", sel!(cut:), "x", cmd);
        add(&m, "Copy", sel!(copy:), "c", cmd);
        add(&m, "Paste", sel!(paste:), "v", cmd);
        add(&m, "Select All", sel!(selectAll:), "a", cmd);
    }
    let mut windows = None;
    for b in others {
        let m = submenu(&bar, &b.title, mtm);
        windows = windows.or((b.title == "Window").then(|| m.clone()));
        fill(&m, b.entries, mtm);
    }
    if !window {
        let m = submenu(&bar, "Window", mtm);
        add(&m, "Close", sel!(performClose:), "w", cmd);
        add(&m, "Minimize", sel!(performMiniaturize:), "m", cmd);
        add(&m, "Zoom", sel!(performZoom:), "", cmd);
        add(&m, "Enter Full Screen", sel!(toggleFullScreen:), "f", F::Command | F::Control);
        line(&m);
        add(&m, "Bring All to Front", sel!(arrangeInFront:), "", cmd);
        windows = Some(m);
    }
    app.setWindowsMenu(windows.as_deref());
    app.setMainMenu(Some(&bar));
}

fn fill(menu: &NSMenu, entries: Vec<Entry>, mtm: MainThreadMarker) {
    menu.setAutoenablesItems(false);
    for e in entries {
        match e {
            Entry::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
            Entry::Sub(b) => fill(&submenu(menu, &b.title, mtm), b.entries, mtm),
            Entry::Run { title, keys, disabled, checked, run } => {
                let (mods, key) = keys.map_or((Mods::default(), String::new()), |(m, k)| (m, symbol(k)));
                let mut f = NSEventModifierFlags::empty();
                for (on, flag) in [
                    (mods.meta, NSEventModifierFlags::Command), (mods.shift, NSEventModifierFlags::Shift),
                    (mods.alt, NSEventModifierFlags::Option), (mods.ctrl, NSEventModifierFlags::Control),
                ] {
                    if on {
                        f |= flag;
                    }
                }
                let i = item(&title, Some(sel!(act:)), &key, f, mtm);
                let a = Action::new(mtm, move |_: &AnyObject| run(()));
                unsafe {
                    i.setTarget(Some(&a));
                    i.setRepresentedObject(Some(&a)); // an item does not keep its target alive
                }
                i.setEnabled(!disabled);
                i.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff });
                menu.addItem(&i);
            }
        }
    }
}

/// How AppKit writes a key of a shortcut.
fn symbol(k: Key) -> String {
    let c = match k {
        Key::Char(c) => c,
        Key::Enter => '\r',
        Key::Tab => '\t',
        Key::Space => ' ',
        Key::Escape => '\u{1B}',
        Key::Backspace => '\u{8}',
        Key::Delete => '\u{F728}',
        Key::Up => '\u{F700}',
        Key::Down => '\u{F701}',
        Key::Left => '\u{F702}',
        Key::Right => '\u{F703}',
        Key::F(n) => char::from_u32(0xF703 + n as u32).unwrap_or(' '),
        Key::Home => '\u{F729}',
        Key::End => '\u{F72B}',
        Key::PageUp => '\u{F72C}',
        Key::PageDown => '\u{F72D}',
        Key::Insert | Key::Other(_) => return String::new(),
    };
    c.to_string()
}
