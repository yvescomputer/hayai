//! Swaps new code into the running window.
//!
//! `hayai dev` starts a small host program that shares one copy of Hayai with every version of the
//! app. Each version is a dynamic library with one entry, the app's `main`. Loading a new version
//! runs that `main` again, takes the `build` closure it hands to `run`, builds the new tree from it
//! and drops the old one. Libraries are never unloaded: old threads, timers and strings may still
//! point into them.

use super::{notice, source};
use crate::{
    app::{self, WindowOptions, post},
    keep::{Keep, Saved},
    reactive::{self, Signal, scope, signal},
    scene::{Request, WindowId},
    task,
    ui::{El, NONE, NodeId, col, ui},
};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::CString,
    io::BufRead,
    panic::{AssertUnwindSafe, Location, catch_unwind, resume_unwind},
    sync::Mutex,
};

type Entry = fn();
type Build = Box<dyn FnOnce() -> El + Send>;

struct Kept {
    key: String,
    first: Option<Saved>,
    /// None once the signal is gone.
    save: Box<dyn Fn() -> Option<Saved>>,
}

#[derive(Default)]
struct State {
    entry: Option<Entry>,
    /// How many versions of the app ran in this window.
    version: u32,
    /// Signals to save at the next reload.
    kept: Vec<Kept>,
    /// Saved values nobody has asked for yet, with the initial value they had.
    saved: HashMap<String, (Option<Saved>, Saved)>,
    /// How often a key was used in this version.
    used: HashMap<String, u32>,
    tweaks: HashMap<(String, u32, u32), String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static HOSTED: Cell<bool> = const { Cell::new(false) };
    /// `run` hands its arguments over instead of opening a window.
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    static CAUGHT: RefCell<Option<(WindowOptions, Build)>> = const { RefCell::new(None) };
    /// The scope the window's first build runs in; signals made directly in it keep their value.
    static BUILDING: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
}
static PANIC: Mutex<Option<notice::Problem>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ---- The host program ----

/// What the program `hayai dev` starts consists of. Loads the app and runs its `main`.
#[doc(hidden)]
pub fn host() {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        old(p);
        let text = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.payload().downcast_ref::<String>().cloned());
        let at = p.location().map(|l| (l.file().to_string(), l.line(), l.column())).unwrap_or_default();
        *PANIC.lock().unwrap() = Some(notice::Problem { text: text.unwrap_or_else(|| "panic".into()), file: at.0, line: at.1, col: at.2, ..Default::default() });
    }));
    let entry = std::env::var("HAYAI_DEV_APP").map_err(|_| "start this with `hayai dev`".to_string()).and_then(|p| load(&p));
    match entry {
        Ok(entry) => {
            FIRST.lock().unwrap().replace(entry);
            std::thread::spawn(commands);
            entry()
        }
        Err(e) => {
            eprintln!("hayai: {e}");
            std::process::exit(1)
        }
    }
}
static FIRST: Mutex<Option<Entry>> = Mutex::new(None);

#[cfg(unix)]
fn load(path: &str) -> Result<Entry, String> {
    // Own declarations: libc is only a dependency on Linux.
    unsafe extern "C" {
        fn dlopen(path: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
        fn dlsym(lib: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
        fn dlerror() -> *const std::ffi::c_char;
    }
    const RTLD_NOW: i32 = 2;
    let c = CString::new(path).map_err(|e| e.to_string())?;
    unsafe {
        let error = || std::ffi::CStr::from_ptr(dlerror()).to_string_lossy().into_owned();
        let lib = dlopen(c.as_ptr(), RTLD_NOW);
        if lib.is_null() {
            return Err(error());
        }
        let f = dlsym(lib, c"__hayai_main".as_ptr());
        if f.is_null() {
            return Err(error());
        }
        Ok(std::mem::transmute::<*mut std::ffi::c_void, Entry>(f))
    }
}
#[cfg(not(unix))]
fn load(_: &str) -> Result<Entry, String> {
    Err("live reload does not work on this system yet".into())
}

/// Orders from `hayai dev`: one line each, fields separated by tabs.
fn commands() {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let f: Vec<String> = line.split('\t').map(|f| f.replace('\x1f', "\n").replace('\x1e', "\t")).collect();
        post(move || super::as_tool(|| obey(&f)));
    }
    // Whoever started this is gone.
    std::process::exit(0);
}

fn obey(f: &[String]) {
    let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    match f[0].as_str() {
        "load" => match load(&f[1]) {
            Ok(entry) => {
                state(|s| s.tweaks.clear());
                if swap(entry, true) {
                    super::profile::saved_at(n(2), "Reloaded");
                }
            }
            Err(e) => notice::show(vec![notice::Problem { text: e, ..Default::default() }]),
        },
        "tweak" => {
            state(|s| s.tweaks = f[2..].chunks_exact(4).map(|t| ((t[0].clone(), t[1].parse().unwrap_or(0), t[2].parse().unwrap_or(0)), t[3].clone())).collect());
            if let Some(entry) = state(|s| s.entry) {
                if swap(entry, false) {
                    super::profile::saved_at(n(1), "Tweaked");
                }
            }
        }
        "errors" => notice::show(
            f[1..].chunks_exact(7).map(|e| notice::Problem {
                text: e[0].clone(), file: e[1].clone(), line: e[2].parse().unwrap_or(0), col: e[3].parse().unwrap_or(0),
                source: e[4].clone(), label: e[5].clone(), help: e[6].clone(), compiler: true,
            }).collect(),
        ),
        "save" => {
            collect();
            let text = state(|s| s.saved.iter().map(|(k, (first, v))| {
                let mut out = String::new();
                write(&Saved::List(vec![Saved::Text(k.clone()), first.clone().map_or(Saved::Nothing, |f| Saved::List(vec![f])), v.clone()]), &mut out);
                out
            }).collect::<String>());
            // `hayai dev` waits for the file, so it must be complete when it appears.
            let part = format!("{}.part", f[1]);
            _ = std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, &f[1]));
            std::process::exit(0);
        }
        _ => {}
    }
}

// ---- Swapping ----

/// Called by `run`: while a new version is being loaded, its arguments are all that is wanted.
pub(crate) fn caught(opts: WindowOptions, build: impl FnOnce() -> El + Send + 'static) -> (WindowOptions, impl FnOnce() -> El + Send + 'static) {
    if CATCHING.get() {
        CAUGHT.set(Some((opts, Box::new(build))));
        // Ends the app's `main` right here, so that what it does after `run` does not happen.
        resume_unwind(Box::new(()));
    }
    (opts, build)
}

/// Runs app code and returns what it panicked with.
pub(crate) fn catch(f: impl FnOnce()) -> Result<(), notice::Problem> {
    if !HOSTED.get() {
        f();
        return Ok(());
    }
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| {
        reactive::recover();
        PANIC.lock().unwrap().take().unwrap_or_default()
    })
}

/// Builds a window's first tree on the app thread.
pub(crate) fn first(build: impl FnOnce() -> El) -> El {
    if let Some(e) = FIRST.lock().unwrap().take() {
        HOSTED.set(true);
        state(|s| (s.entry, s.version) = (Some(e), 1));
        read_saved();
    }
    let mut out = None;
    if let Err(p) = catch(|| out = Some(building(build))) {
        super::as_tool(|| notice::panicked(p));
    }
    out.unwrap_or_else(col)
}

fn building(build: impl FnOnce() -> El) -> El {
    state(|s| s.used.clear());
    BUILDING.set(reactive::owner());
    let root = build();
    BUILDING.set(None);
    root
}

/// Replaces the first window's content by what `entry` builds. False if that failed: then everything
/// stays as it was. With `new_code`, the text of the source has changed too.
fn swap(entry: Entry, new_code: bool) -> bool {
    super::inspect::before_swap();
    let _app = super::as_owner(false);
    CATCHING.set(true);
    let ran = catch(|| entry());
    CATCHING.set(false);
    let Some((opts, build)) = CAUGHT.take() else {
        let p = ran.err().filter(|p| !p.text.is_empty()).unwrap_or_else(|| notice::Problem { text: "main ended without calling hayai::run".into(), ..Default::default() });
        notice::panicked(p);
        return false;
    };
    let places = Places::take();
    collect();
    if new_code {
        source::forget();
    }
    let tasks = task::take_app();
    let old_kept = state(|s| std::mem::take(&mut s.kept));
    let mut built = None;
    if let Err(p) = catch(|| built = Some(scope(|| building(build)))) {
        // Back to the version that works.
        task::put_back(tasks);
        state(|s| s.kept = old_kept);
        notice::panicked(p);
        return false;
    }
    let (root, new_scope) = built.unwrap();
    app::replace_root(WindowId(0), root, new_scope);
    drop(tasks);
    drop(old_kept);
    places.put_back(root);
    app::request(Request::Title(WindowId(0), opts.title));
    app::set_background(WindowId(0), opts.background);
    state(|s| {
        s.entry = Some(entry);
        s.version += 1;
    });
    notice::clear();
    super::inspect::after_swap();
    true
}

/// Scroll positions and focus, by where in the source their elements are made.
struct Places {
    scrolled: Vec<(String, [f32; 2])>,
    focus: Option<(String, usize)>,
}

fn places_of(root: NodeId, want: impl Fn(&crate::ui::Node) -> bool) -> Vec<(NodeId, &'static Location<'static>)> {
    ui(|u| {
        let (mut out, mut todo) = (vec![], vec![root]);
        while let Some(i) = todo.pop() {
            let n = u.n(i);
            if let Some(at) = n.site.at.filter(|_| want(n)) {
                out.push((i, at));
            }
            todo.extend(n.children.iter().rev());
        }
        out
    })
}
fn scrolls(n: &crate::ui::Node) -> bool {
    n.ext.as_ref().is_some_and(|e| e.scrolls != [false; 2])
}
fn takes_focus(n: &crate::ui::Node) -> bool {
    n.ext.as_ref().is_some_and(|e| e.focusable)
}

impl Places {
    fn take() -> Places {
        let Some((root, focus)) = ui(|u| u.win(WindowId(0)).map(|w| (w.root, w.focus))) else { return Places { scrolled: vec![], focus: None } };
        let scrolled = places_of(root, scrolls).into_iter()
            .map(|(i, at)| (source::place(at), ui(|u| u.n(i).ext.as_ref().unwrap().scroll_at))).collect();
        let all: Vec<_> = places_of(root, takes_focus).into_iter().map(|(i, at)| (i, source::place(at))).collect();
        let focus = all.iter().position(|(i, _)| *i == focus && focus != NONE)
            .map(|at| (all[at].1.clone(), all[..at].iter().filter(|a| a.1 == all[at].1).count()));
        Places { scrolled, focus }
    }
    fn put_back(mut self, root: El) {
        for (id, at) in places_of(root.0, scrolls) {
            let place = source::place(at);
            let Some(i) = self.scrolled.iter().position(|s| s.0 == place) else { continue };
            let [x, y] = self.scrolled.remove(i).1;
            if [x, y] != [0.0; 2] {
                // Known before the first layout, so lists build the right rows straight away.
                ui(|u| u.nodes[id as usize].ext().scroll_at = [x, y]);
                El(id).scroll_to(Some(x), Some(y), false);
            }
        }
        if let Some((place, n)) = self.focus {
            if let Some((id, _)) = places_of(root.0, takes_focus).into_iter().filter(|p| source::place(p.1) == place).nth(n) {
                El(id).focus();
            }
        }
    }
}

// ---- State ----

/// Saves every kept signal that is still alive.
fn collect() {
    let now: Vec<_> = state(|s| std::mem::take(&mut s.kept));
    for k in &now {
        if let Some(v) = (k.save)() {
            state(|s| s.saved.insert(k.key.clone(), (k.first.clone(), v)));
        }
    }
    state(|s| s.kept = now);
}

fn numbered(key: String) -> String {
    let n = state(|s| {
        let n = s.used.entry(key.clone()).or_default();
        *n += 1;
        *n
    });
    if n == 1 { key } else { format!("{key}#{n}") }
}

fn watch(k: Kept) {
    state(|s| {
        // Rows of a list come and go: do not let the dead pile up.
        if s.kept.len() == s.kept.capacity() {
            s.kept.retain(|k| (k.save)().is_some());
        }
        s.kept.push(k);
    });
}

#[track_caller]
pub(crate) fn persisted<T: Keep>(key: &str, initial: impl FnOnce() -> T) -> Signal<T> {
    let key = numbered(key.to_string());
    let old = state(|s| s.saved.remove(&key)).and_then(|(_, v)| T::load(&v));
    let first = old.unwrap_or_else(initial);
    // It has a name, so it is not kept by its place as well.
    let building = BUILDING.take();
    let s = signal(first);
    BUILDING.set(building);
    watch(Kept { key, first: None, save: Box::new(move || s.alive().then(|| s.peek_with(T::save))) });
    s
}

/// Signals made while a window is built keep their value too, if they have a simple type: a signal
/// is the same one if the line of source that makes it still says the same.
pub(crate) fn keep_by_place<T: 'static>(s: Signal<T>, site: super::Site) {
    let Some(at) = site.at.filter(|at| HOSTED.get() && BUILDING.get().is_some() && !source::is_ours(at)) else { return };
    if reactive::owner() != BUILDING.get() {
        return;
    }
    let Some(first) = s.peek_with(|v| simple_save(v)) else { return };
    let key = numbered(source::place(at));
    if let Some((_, v)) = state(|s| s.saved.remove(&key)).filter(|(f, _)| f.as_ref() == Some(&first)) {
        s.poke(|t| simple_load(t, &v));
    }
    watch(Kept { key, first: Some(first), save: Box::new(move || if s.alive() { s.peek_with(|v| simple_save(v)) } else { None }) });
}

/// Only types from the standard library: they are the same in every version of the app.
macro_rules! simple_types {
    ($($t:ty),*) => {
        fn simple_save(v: &dyn Any) -> Option<Saved> {
            $(if let Some(v) = v.downcast_ref::<$t>() { return Some(v.save()); })*
            None
        }
        fn simple_load(v: &mut dyn Any, s: &Saved) {
            $(if let Some(v) = v.downcast_mut::<$t>() {
                if let Some(new) = <$t>::load(s) {
                    *v = new;
                }
            })*
        }
    };
}
simple_types!(
    bool, i32, u32, i64, u64, usize, isize, u8, f32, f64, String, char, Option<usize>, Option<u32>, Option<i32>, Option<String>,
    Vec<String>, Vec<usize>, Vec<i32>, Vec<f32>, Vec<bool>, (f32, f32), (i32, i32), (usize, usize), crate::Color
);

// ---- Saved values as text, for a restart ----

fn write(v: &Saved, out: &mut String) {
    use std::fmt::Write;
    let mut text = |tag: char, s: &str| _ = write!(out, "{tag}{}:{s}", s.len());
    match v {
        Saved::Nothing => out.push('n'),
        Saved::Bool(b) => out.push(if *b { 't' } else { 'f' }),
        Saved::Int(i) => text('i', &i.to_string()),
        Saved::Float(f) => text('d', &f.to_string()),
        Saved::Text(s) => text('s', s),
        Saved::List(l) => {
            _ = write!(out, "l{}:", l.len());
            l.iter().for_each(|v| write(v, out));
        }
        Saved::Fields(l) => {
            _ = write!(out, "o{}:", l.len());
            for (k, v) in l {
                write(&Saved::Text(k.clone()), out);
                write(v, out);
            }
        }
    }
}

fn read(s: &mut &str) -> Option<Saved> {
    let tag = s.chars().next()?;
    *s = &s[tag.len_utf8()..];
    match tag {
        'n' => return Some(Saved::Nothing),
        't' | 'f' => return Some(Saved::Bool(tag == 't')),
        _ => {}
    }
    let (n, rest) = s.split_once(':')?;
    let n: usize = n.parse().ok()?;
    *s = rest;
    match tag {
        'l' => return (0..n).map(|_| read(s)).collect::<Option<_>>().map(Saved::List),
        'o' => {
            return (0..n).map(|_| match read(s)? { Saved::Text(k) => Some((k, read(s)?)), _ => None }).collect::<Option<_>>().map(Saved::Fields);
        }
        _ => {}
    }
    let text = s.get(..n)?;
    *s = &s[n..];
    match tag {
        'i' => text.parse().ok().map(Saved::Int),
        'd' => text.parse().ok().map(Saved::Float),
        's' => Some(Saved::Text(text.into())),
        _ => None,
    }
}

/// Values the program saved before it was restarted.
fn read_saved() {
    let Some(p) = std::env::var_os("HAYAI_DEV_STATE") else { return };
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    _ = std::fs::remove_file(&p);
    let mut rest = text.as_str();
    while let Some(Saved::List(l)) = read(&mut rest) {
        if let [Saved::Text(k), first, v] = &l[..] {
            let first = if let Saved::List(f) = first { f.first().cloned() } else { None };
            state(|s| s.saved.insert(k.clone(), (first, v.clone())));
        }
    }
}

// ---- Values changed in the source without compiling ----

pub trait Tweak: Sized {
    fn parse(text: &str) -> Option<Self>;
}
macro_rules! tweak_numbers {
    ($($t:ty)*) => { $(impl Tweak for $t {
        fn parse(s: &str) -> Option<Self> {
            let s: String = s.chars().filter(|c| *c != '_' && !c.is_whitespace()).collect();
            s.trim_end_matches(stringify!($t)).parse().ok()
        }
    })* };
}
tweak_numbers!(f32 f64 i32 u32 usize i64 u64 u8);
impl Tweak for bool {
    fn parse(s: &str) -> Option<Self> {
        s.trim().parse().ok()
    }
}
impl Tweak for crate::Color {
    /// `rgb(0x112233)`, with or without `.a(0.5)` behind it.
    fn parse(s: &str) -> Option<Self> {
        let s: String = s.chars().filter(|c| *c != '_' && !c.is_whitespace()).collect();
        let (hex, rest) = s.strip_prefix("rgb(0x")?.split_once(')')?;
        let c = crate::rgb(u32::from_str_radix(hex, 16).ok()?);
        match rest {
            "" => Some(c),
            a => Some(c.a(a.strip_prefix(".a(")?.strip_suffix(')')?.parse().ok()?)),
        }
    }
}

#[doc(hidden)]
pub fn tweak<T: Tweak>(v: T, file: &str, line: u32, col: u32) -> T {
    state(|s| s.tweaks.get(&(file.to_string(), line, col)).and_then(|t| T::parse(t))).unwrap_or(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_survive_as_text() {
        let v = Saved::Fields(vec![
            ("a:1".into(), Saved::List(vec![Saved::Int(-5), Saved::Float(0.1), Saved::Bool(true), Saved::Nothing])),
            ("ü".into(), Saved::Text("line\n3:é".into())),
        ]);
        let mut s = String::new();
        write(&v, &mut s);
        write(&Saved::Int(1), &mut s);
        let mut r = s.as_str();
        assert_eq!((read(&mut r), read(&mut r), read(&mut r)), (Some(v), Some(Saved::Int(1)), None));
        for broken in ["s99:x", "s1:é", "é", "l3:n", "o1:nn", "i2:xx", "l99999999999999:"] {
            assert_eq!(read(&mut &*broken), None, "{broken}");
        }
    }

    #[test]
    fn tweaks_parse_what_people_write() {
        assert_eq!(f32::parse(" 12.5 "), Some(12.5));
        assert_eq!(f32::parse("1_000f32"), Some(1000.0));
        assert_eq!(u32::parse("7u32"), Some(7));
        assert_eq!(crate::Color::parse("rgb(0xFF_8F6E)"), Some(crate::rgb(0xFF8F6E)));
        assert_eq!(crate::Color::parse("rgb(0xFF8F6E).a(0.5)"), Some(crate::rgb(0xFF8F6E).a(0.5)));
        assert_eq!(f32::parse("a + 1.0"), None);
    }
}
