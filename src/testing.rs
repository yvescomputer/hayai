//! Runs an app without a window, for tests: exact control over time, input through the same path as
//! on a real desktop, elements found by what they say, and pictures of the result.
//!
//! ```
//! use hayai::{*, testing::TestApp};
//!
//! let mut app = TestApp::new(300.0, 200.0, || {
//!     let n = signal(0);
//!     col().center().gap(8.0).children([
//!         text(move || format!("Clicked {} times", n.get())),
//!         text("More").on_click(move || n.update(|n| *n += 1)),
//!     ])
//! });
//! app.click(app.get("More"));
//! app.get("Clicked 1 times");
//! ```
//!
//! App and render thread both run on the test's thread, one after the other, so nothing here depends
//! on how busy the machine is. The clock stands still except in `advance` and `settle`.

mod picture;
pub use picture::{Difference, Picture, Tolerance};

use crate::{
    app::{self, AppEvent, WindowOptions, begin, handle, produce, reports_to},
    clock,
    driver::{ByHand, Driver},
    input::*,
    render::{RawWindow, Renderer, soft::Soft},
    scene::*,
    task,
    ui::{self, El, NONE, NodeId, Rect, Role, ui},
};
use std::{
    fmt::Write as _,
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

/// The app thread's half: takes events, sends commits.
struct AppSide {
    events: Receiver<AppEvent>,
    out: Sender<Commit>,
}

impl AppSide {
    /// Does everything the app would do right now.
    fn turn(&self) {
        for _ in 0..1000 {
            task::run_timers();
            let mut busy = false;
            while let Ok(e) = self.events.try_recv() {
                handle(e);
                busy = true;
            }
            if let Some(c) = produce(false, &mut false) {
                _ = self.out.send(c);
                busy = true;
            }
            if !busy {
                return;
            }
        }
        panic!("the app never comes to rest: something triggers itself without time passing");
    }
}

/// An app that runs without a window. See the module for an example.
pub struct TestApp {
    pub(crate) driver: Driver,
    app: Rc<AppSide>,
    window: WindowId,
    now: Instant,
    start: Instant,
    frame: Duration,
    /// What `Request::CopyText` stored; `Request::PasteText` answers with it.
    pub clipboard: String,
    /// Everything the app asked the desktop for (window titles, cursors, links to open), oldest first.
    pub requests: Vec<Request>,
}

/// An element as `TestApp::elements` lists it.
#[derive(Clone, Debug)]
pub struct Found {
    /// The element, for `click` and the like.
    pub el: El,
    /// What it is.
    pub role: Role,
    /// That of what names it, its label, or else all the text in it.
    pub name: String,
    /// The text of the element itself, if it is a text element.
    pub text: Option<String>,
    /// In the window, in logical pixels.
    pub bounds: Rect,
    /// How many elements are around it.
    pub depth: usize,
}

impl TestApp {
    /// Shows what `build` returns in a window of this many logical pixels.
    pub fn new(w: f32, h: f32, build: impl FnOnce() -> El) -> TestApp {
        Self::with(WindowOptions { width: w as u32, height: h as u32, ..Default::default() }, 1.0, build)
    }

    /// `scale` is physical pixels per logical pixel.
    pub fn with(opts: WindowOptions, scale: f32, build: impl FnOnce() -> El) -> TestApp {
        Self::with_renderer(opts, scale, Box::new(Soft::new()), build)
    }
    pub(crate) fn with_renderer(opts: WindowOptions, scale: f32, renderer: Box<dyn Renderer>, build: impl FnOnce() -> El) -> TestApp {
        ui::reset();
        crate::app::zoom().set(1.0);
        let now = Instant::now();
        clock::hold(Some(now));
        let (to_app, events) = channel();
        let (out, commits) = channel();
        reports_to(Some(to_app.clone()));
        let app = Rc::new(AppSide { events, out });
        begin(&opts.title, opts.background, (opts.width, opts.height), opts.clone().sane().kind != crate::WindowKind::Normal, build);
        let size = ui::ui(|u| u.win(WindowId(0)).and_then(|w| w.follows)).map_or((opts.width, opts.height), |f| f.1);
        let mut driver = Driver::new(commits, to_app, now);
        let a = app.clone();
        driver.by_hand = Some(ByHand { step: 0.0, app: Box::new(move || a.turn()) });
        driver.set_renderer(renderer, false).unwrap();
        let mut t = TestApp {
            driver, app, window: WindowId(0), now, start: now, frame: Duration::from_nanos(1_000_000_000 / 120), clipboard: String::new(), requests: vec![],
        };
        t.driver.open(t.window, RawWindow::Headless, opts.background);
        t.resize(size.0 as f32, size.1 as f32, scale);
        t
    }

    /// Size in logical pixels.
    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        self.driver.set_size(self.window, w, h, scale).unwrap();
        self.update();
    }

    /// Another window for input, search and pictures. The first one is `WindowId(0)`.
    pub fn use_window(&mut self, id: WindowId) {
        assert!(self.driver.ids().contains(&id), "there is no window {id:?}");
        self.window = id;
    }
    /// Windows that are open.
    pub fn windows(&self) -> Vec<WindowId> {
        self.driver.ids()
    }

    // ---- Time ----

    /// Handles everything that is due without letting time pass. All input does this by itself.
    pub fn update(&mut self) {
        self.step(Duration::ZERO)
    }

    /// Lets `d` pass, in frames of 1/120 s (the last one may be shorter).
    pub fn advance(&mut self, d: Duration) {
        let mut left = d;
        while !left.is_zero() {
            let part = left.min(self.frame);
            left -= part;
            self.step(part);
        }
        self.update();
    }
    /// Lets this many milliseconds pass, frame by frame.
    pub fn advance_ms(&mut self, ms: u64) {
        self.advance(Duration::from_millis(ms))
    }

    /// Lets time pass until nothing moves any more, and returns how much it was. Endless animations
    /// never settle: then this stops after ten seconds.
    pub fn settle(&mut self) -> Duration {
        let from = self.now;
        self.update();
        while self.driver.unsettled(self.window) && self.now - from < Duration::from_secs(10) {
            self.step(self.frame);
        }
        self.now - from
    }

    /// How long frames in `advance` are.
    pub fn set_frame(&mut self, d: Duration) {
        self.frame = d.max(Duration::from_micros(500));
    }

    /// How many frames were drawn so far. None are while nothing changes.
    pub fn frames(&self) -> u64 {
        self.driver.frames(self.window)
    }

    /// Time since the app started.
    pub fn time(&self) -> Duration {
        self.now - self.start
    }

    /// Waits (in real time) until all work given to `background` is done and has reported back.
    pub fn wait_background(&mut self) {
        let until = Instant::now() + Duration::from_secs(20);
        while task::unfinished() > 0 {
            assert!(Instant::now() < until, "background work does not finish");
            std::thread::sleep(Duration::from_micros(200));
            self.update();
        }
        self.update();
    }

    /// Waits (in real time) for the system fonts that text on screen needs. Pictures do this by themselves.
    pub fn wait_fonts(&mut self) {
        while ui(|u| u.text.settle_fonts()) {
            crate::ui::fonts_changed();
            self.update();
        }
    }

    fn step(&mut self, d: Duration) {
        clock::hold(Some(self.now));
        for id in self.driver.ids() {
            self.driver.vsync(id, self.now);
        }
        self.now += d;
        clock::hold(Some(self.now));
        self.driver.by_hand.as_mut().unwrap().step = d.as_secs_f32();
        self.exchange();
        for id in self.driver.ids() {
            self.driver.draw(id, &mut || ()).unwrap();
        }
        // Drawing may have scrolled something, which the app wants to know.
        self.exchange();
    }

    /// Lets both sides hear each other out.
    fn exchange(&mut self) {
        loop {
            self.app.turn();
            let asked = self.driver.pump().unwrap();
            if asked.is_empty() {
                return;
            }
            for r in asked {
                match &r {
                    Request::Open(id, o) => {
                        self.driver.open(*id, RawWindow::Headless, o.background);
                        self.driver.set_size(*id, o.width as f32, o.height as f32, 1.0).unwrap();
                    }
                    Request::Close(id) => self.driver.close(*id),
                    Request::CopyText(t) => self.clipboard = t.clone(),
                    Request::Paste(w) | Request::PasteText(w) => self.driver.input(*w, Input::Paste(self.clipboard.clone())),
                    _ => {}
                }
                self.requests.push(r);
            }
        }
    }

    // ---- Input ----

    /// Any input event, exactly as a platform would report it.
    pub fn input(&mut self, ev: Input) {
        self.driver.input(self.window, ev);
        self.update();
    }
    /// Moves the pointer.
    pub fn move_to(&mut self, x: f32, y: f32) {
        let z = ui(|u| u.zoom);
        self.input(Input::Pointer(Some((x * z, y * z))));
    }
    /// Presses the left button where the pointer is.
    pub fn press(&mut self) {
        self.input(Input::Button { button: PointerButton::Left, down: true });
    }
    /// Lets go of the left button.
    pub fn release(&mut self) {
        self.input(Input::Button { button: PointerButton::Left, down: false });
    }
    /// Moves to a point and clicks.
    pub fn click_at(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.press();
        self.release();
    }
    /// Moves the pointer onto an element. Panics if something else is in front of it.
    #[track_caller]
    pub fn hover(&mut self, el: El) {
        let b = self.on_screen(el);
        let (w, h) = ui(|u| u.win(self.window).map(|w| w.size)).unwrap();
        // The middle of what is inside the window.
        let mid = |a: f32, len: f32, max: f32| (a.max(0.0) + (a + len).min(max)) / 2.0;
        let (x, y) = (mid(b.x, b.w, w), mid(b.y, b.h, h));
        assert!(x >= 0.0 && y >= 0.0 && x < w && y < h && b.w > 0.0 && b.h > 0.0, "cannot reach \"{}\" at {b:?}: it is outside of the window, or still on its way (`settle` waits for that)\n{}", name(el.0), self.tree());
        self.move_to(x, y);
        let path = ui(|u| u.win(self.window).unwrap().input.path.clone());
        if let Some(top) = path.last() {
            assert!(holds(el.0, *top) || holds(*top, el.0), "\"{}\" at {b:?} is covered by \"{}\"\n{}", name(el.0), name(*top), self.tree());
        }
    }
    /// Clicks the middle of an element, wherever it is.
    #[track_caller]
    pub fn click(&mut self, el: El) {
        self.hover(el);
        self.press();
        self.release();
    }
    /// Presses the right button on it, for a context menu.
    pub fn right_click(&mut self, el: El) {
        self.hover(el);
        self.input(Input::Button { button: PointerButton::Right, down: true });
        self.input(Input::Button { button: PointerButton::Right, down: false });
    }
    /// Presses at one place and lets go at another, with moves in between.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.move_to(from.0, from.1);
        self.press();
        for i in 1..=8 {
            let k = i as f32 / 8.0;
            self.move_to(from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        }
        self.release();
    }
    /// Turns the wheel where the pointer is. Use `settle` to let the content arrive.
    pub fn wheel(&mut self, dx: f32, dy: f32) {
        self.input(Input::Wheel { dx, dy });
    }
    /// Presses and releases a key.
    pub fn key(&mut self, key: Key) {
        self.key_with(key, Mods::default());
    }
    /// Presses a key while others are held.
    pub fn key_with(&mut self, key: Key, mods: Mods) {
        let text = match key {
            Key::Char(c) if !mods.ctrl && !mods.alt && !mods.meta => Some(if mods.shift { c.to_uppercase().to_string() } else { c.to_string() }),
            Key::Space if mods == Mods::default() => Some(" ".into()),
            _ => None,
        };
        self.input(Input::Mods(mods));
        self.input(Input::Key(KeyEvent { key, text, mods, down: true, repeat: false }));
        self.input(Input::Key(KeyEvent { key, text: None, mods, down: false, repeat: false }));
        self.input(Input::Mods(Mods::default()));
    }
    /// Presses keys written like a shortcut: `app.keys("ctrl+k")`.
    pub fn keys(&mut self, keys: &str) {
        let (mods, key) = ui::first_key(keys).unwrap_or_else(|| panic!("no key called {keys:?}"));
        self.key_with(key, mods);
    }
    /// Types into whatever has the focus.
    pub fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            let key = match c {
                '\n' => Key::Enter,
                ' ' => Key::Space,
                c => Key::Char(c.to_lowercase().next().unwrap()),
            };
            let mods = Mods { shift: c.is_uppercase(), ..Mods::default() };
            for down in [true, false] {
                let text = (down && c != '\n').then(|| c.to_string());
                self.input(Input::Key(KeyEvent { key, text, mods, down, repeat: false }));
            }
        }
    }

    // ---- Looking at the tree ----

    /// All visible elements of the window, in tree order.
    pub fn elements(&self) -> Vec<Found> {
        ui(|u| {
            let Some(root) = u.win(self.window).map(|w| w.root) else { return vec![] };
            let (mut out, mut todo) = (vec![], vec![(root, 0)]);
            while let Some((id, depth)) = todo.pop() {
                let n = u.n(id);
                if n.st.away() {
                    continue;
                }
                out.push(Found {
                    el: El(id), role: u.shown_role(id), name: u.name(id), text: u.nodes.text_of(n.text).map(|t| t.0.clone()),
                    bounds: u.bounds(id), depth,
                });
                todo.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
            }
            out
        })
    }

    /// The element with this label, text or hint: an exact match first, else the first that contains it.
    pub fn find(&self, s: &str) -> Option<El> {
        let all = self.elements();
        let own = |f: &&Found| f.text.is_some() || ui(|u| u.n(f.el.0).ext.as_ref().is_some_and(|e| e.semantics.label.is_some() || matches!(e.edit, Some((_, ui::Part::Outer)))));
        let named = |hit: &dyn Fn(&str) -> bool| all.iter().filter(own).find(|f| hit(&f.name)).map(|f| f.el);
        named(&|n| n == s).or_else(|| named(&|n| n.contains(s)))
    }
    /// Like `find`, but panics with a listing of the tree.
    #[track_caller]
    pub fn get(&self, s: &str) -> El {
        match self.find(s) {
            Some(e) => e,
            None => panic!("nothing here says \"{s}\"\n{}", self.tree()),
        }
    }
    /// The first element with this role whose name contains `name`. A plain role also finds the more exact ones: `Dialog` an
    /// `AlertDialog`, `MenuItem` one with a tick, `List` and `ListItem` a `ListBox` and what is in it.
    pub fn find_role(&self, role: Role, name: &str) -> Option<El> {
        self.elements().into_iter().find(|f| is_a(f.role, role) && f.name.contains(name)).map(|f| f.el)
    }
    /// Like `get`, but only finds elements of this kind.
    #[track_caller]
    pub fn get_role(&self, role: Role, name: &str) -> El {
        match self.find_role(role, name) {
            Some(e) => e,
            None => panic!("there is no {role:?} named \"{name}\"\n{}", self.tree()),
        }
    }
    /// The element that has the keyboard.
    pub fn focused(&self) -> Option<El> {
        ui(|u| u.win(self.window).map(|w| w.focus)).filter(|f| *f != NONE).map(El)
    }

    /// What a screen reader is told about the element.
    pub fn semantics(&self, el: El) -> ui::Semantics {
        ui(|u| u.meaning(el.0))
    }

    /// Where the element was in the last frame, in logical pixels: with animations, scrolling and
    /// scaling, unlike `El::bounds`. For something turned, the box around it.
    pub fn on_screen(&self, el: El) -> Rect {
        let found = ui(|u| {
            let (mut x, mut y, mut id) = (0.0, 0.0, el.0);
            while u.n(id).layer.is_none() {
                (x, y) = (x + u.n(id).rect.x, y + u.n(id).rect.y);
                id = u.n(id).parent;
                if id == NONE {
                    return None;
                }
            }
            let (off, k) = if id == el.0 { ([0.0; 2], 1.0) } else { u.content_shift(id) };
            Some((u.n(id).layer.as_ref()?.0, x * k + off[0], y * k + off[1], u.n(id).rect, u.n(el.0).rect, u.win(self.window)?.scale))
        });
        let Some((layer, x, y, whole, own, scale)) = found else { return el.bounds() };
        let Some(b) = self.driver.on_screen(layer) else { return el.bounds() };
        let k = |a: f32, b: f32, size: f32| if size > 0.0 { (b - a) / scale / size } else { 1.0 };
        let (kx, ky) = (k(b[0], b[2], whole.w), k(b[1], b[3], whole.h));
        Rect { x: b[0] / scale + x * kx, y: b[1] / scale + y * ky, w: own.w * kx, h: own.h * ky }
    }

    /// The visible elements as text, one per line: role, name, position and size.
    pub fn tree(&self) -> String {
        let mut s = String::new();
        for f in self.elements() {
            let b = f.bounds;
            let what = if f.role != Role::None { format!("{:?} ", f.role) } else if f.text.is_some() { "text ".into() } else { String::new() };
            let name = if f.role != Role::None || f.text.is_some() { format!("{:?} ", f.name) } else { String::new() };
            _ = writeln!(s, "{}{what}{name}{:.0},{:.0} {:.0}x{:.0}", "  ".repeat(f.depth), b.x, b.y, b.w, b.h);
        }
        s
    }

    /// Everything can be used with the keyboard and a screen reader: every control has a name, says its
    /// state and takes focus.
    #[track_caller]
    pub fn assert_accessible(&self) {
        let p = crate::accessibility_problems(self.window);
        assert!(p.is_empty(), "{}", p.join("\n"));
    }

    // ---- Checking layout ----

    /// Position and size in the window, within half a pixel.
    #[track_caller]
    pub fn assert_rect(&self, el: El, x: f32, y: f32, w: f32, h: f32) {
        let b = el.bounds();
        let off = [b.x - x, b.y - y, b.w - w, b.h - h].iter().any(|d| d.abs() > 0.5);
        assert!(!off, "\"{}\" is at {},{} {}x{}, not at {x},{y} {w}x{h}", name(el.0), b.x, b.y, b.w, b.h);
    }
    /// No part of `el` sticks out of `outer`.
    #[track_caller]
    pub fn assert_inside(&self, el: El, outer: El) {
        let (a, b) = (el.bounds(), outer.bounds());
        let fits = a.x >= b.x - 0.5 && a.y >= b.y - 0.5 && a.x + a.w <= b.x + b.w + 0.5 && a.y + a.h <= b.y + b.h + 0.5;
        assert!(fits, "\"{}\" at {a:?} sticks out of \"{}\" at {b:?}", name(el.0), name(outer.0));
    }
    /// None of these cover each other.
    #[track_caller]
    pub fn assert_apart(&self, els: &[El]) {
        for (i, a) in els.iter().enumerate() {
            for b in &els[i + 1..] {
                let (p, q) = (a.bounds(), b.bounds());
                let over = p.x + p.w > q.x + 0.5 && q.x + q.w > p.x + 0.5 && p.y + p.h > q.y + 0.5 && q.y + q.h > p.y + 0.5;
                assert!(!over, "\"{}\" at {p:?} overlaps \"{}\" at {q:?}", name(a.0), name(b.0));
            }
        }
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return; // the tree may be borrowed; the thread ends anyway
        }
        app::forget_windows();
        task::forget_all();
        ui::reset();
        crate::kit::forget();
        clock::hold(None);
    }
}

fn is_a(r: Role, want: Role) -> bool {
    use Role::*;
    r == want || matches!((r, want), (ListBox, List) | (ListBoxOption, ListItem) | (MenuItemCheckbox | MenuItemRadio, MenuItem) | (AlertDialog, Dialog))
}
fn name(id: NodeId) -> String {
    ui(|u| u.name(id))
}
/// Whether `inner` is somewhere in `outer`.
fn holds(outer: NodeId, mut inner: NodeId) -> bool {
    ui(|u| loop {
        if inner == outer {
            return true;
        }
        inner = u.n(inner).parent;
        if inner == NONE {
            return false;
        }
    })
}

impl ui::Ui {
    /// The name of an element: that of what names it, its label, or else all the text in it.
    fn name(&self, id: NodeId) -> String {
        let n = self.n(id);
        if let Some(l) = n.ext.as_ref().and_then(|e| e.semantics.labelled_by).filter(|l| l.0 != id && self.nodes[l.0 as usize].live) {
            let mut out = String::new();
            self.words(l.0, &mut out);
            return out;
        }
        if let Some(l) = n.ext.as_ref().and_then(|e| e.semantics.label.clone()) {
            return l;
        }
        if let Some(t) = self.nodes.text_of(n.text) {
            return t.0.clone();
        }
        if let Some((f, _)) = n.ext.as_ref().and_then(|e| e.edit.as_ref()) {
            return f.hint();
        }
        let parts: Vec<String> = n.children.iter().filter(|c| !self.n(**c).st.away()).map(|c| self.name(*c)).filter(|s| !s.is_empty()).collect();
        parts.join(" ")
    }
}

/// Numbers that look random and are the same every time: below what it is asked for. `HAYAI_SEED=7` gives others.
#[cfg(test)]
pub(crate) fn dice() -> impl FnMut(usize) -> usize {
    let seed = std::env::var("HAYAI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0u64);
    let mut r = 0x9E3779B97F4A7C15 ^ seed.wrapping_mul(0xD1342543DE82EF95);
    move |n| {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        (r >> 20) as usize % n
    }
}
/// A file as it arrives from bad disks and worse people.
#[cfg(test)]
pub(crate) fn broken(file: &[u8], dice: &mut impl FnMut(usize) -> usize) -> Vec<u8> {
    let mut b = file.to_vec();
    for _ in 0..1 + dice(6) {
        // Most of what matters is at the start.
        let at = if dice(2) == 0 { dice(b.len().min(100)) } else { dice(b.len()) };
        match dice(6) {
            0 => b[at] = [0, 1, 127, 128, 255, b'-'][dice(6)],
            1 => b[at] ^= 1 << dice(8),
            2 => b.truncate(at.max(1)),
            3 => _ = b.remove(at),
            4 => b.insert(at, dice(256) as u8),
            _ => {
                let end = (at + dice(40)).min(b.len());
                let to = dice(b.len());
                let part = b[at..end].to_vec();
                b.splice(to..to, part);
            }
        }
        if b.is_empty() {
            b.push(0);
        }
    }
    b
}
/// How often a test with dice goes round: `HAYAI_ROUNDS=100` makes that a hundred times as much.
#[cfg(test)]
pub(crate) fn rounds(n: usize) -> usize {
    n * std::env::var("HAYAI_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base::*, reactive::signal, task::{after, background, every, spawn}, ui::*};
    use std::cell::{Cell, RefCell};

    #[test]
    fn clicks_find_their_element_and_effects_run() {
        let mut app = TestApp::new(300.0, 200.0, || {
            let n = signal(0);
            col().center().gap(8.0).children([
                text(move || format!("Clicked {} times", n.get())),
                row().pad(10.0, 5.0).role(Role::Button).label("More").on_click(move || n.update(|n| *n += 1)).child(text("+")),
            ])
        });
        app.click(app.get("More"));
        app.click(app.get("+"));
        app.get("Clicked 2 times");
        assert_eq!(app.get_role(Role::Button, "More"), app.get("More"));
        assert!(app.find("Clicked 1 times").is_none());
    }

    #[test]
    fn time_only_passes_when_told() {
        let log = Rc::new(RefCell::new(vec![]));
        let l = log.clone();
        let mut app = TestApp::new(100.0, 100.0, move || {
            let (a, b) = (l.clone(), l.clone());
            after(Duration::from_millis(50), move || a.borrow_mut().push("once"));
            every(Duration::from_millis(30), move || b.borrow_mut().push("beat"));
            col()
        });
        std::thread::sleep(Duration::from_millis(60));
        app.update();
        assert!(log.borrow().is_empty());
        app.advance_ms(49);
        assert_eq!(*log.borrow(), ["beat"]);
        app.advance_ms(1);
        assert_eq!(*log.borrow(), ["beat", "once"]);
        app.advance_ms(50);
        assert_eq!(*log.borrow(), ["beat", "once", "beat", "beat"]);
        assert_eq!(app.time(), Duration::from_millis(100));
    }

    #[test]
    fn springs_run_on_the_same_clock() {
        let mut app = TestApp::new(400.0, 100.0, || {
            let on = signal(false);
            col().align(Align::Start).child(
                col().label("knob").size(20.0, 20.0).bg(rgb(0xFFFFFF)).spring(Spring::SMOOTH)
                    .offset(move || (if on.get() { 200.0 } else { 0.0 }, 0.0)).on_click(move || on.set(true)),
            )
        });
        let k = app.get("knob");
        app.click(k);
        assert_eq!(app.on_screen(k).x, 0.0);
        app.advance_ms(100);
        let half = app.on_screen(k).x;
        assert!(half > 20.0 && half < 180.0, "{half}");
        // The same place as in one big step.
        let (mut x, mut v) = (0.0, 0.0);
        Spring::SMOOTH.step(&mut x, &mut v, 200.0, 0.1);
        assert!((x - half).abs() < 1.0, "{x} {half}");
        assert!(app.settle() < Duration::from_secs(2));
        assert_eq!(app.on_screen(k).x, 200.0);
    }

    #[test]
    fn lists_scroll_and_build_rows_in_time() {
        let mut app = TestApp::new(300.0, 400.0, || col().child(list(10_000usize, 40.0, |i| row().child(text(format!("Row {i}"))).on_click(|| ())).grow()));
        app.get("Row 0");
        assert!(app.find("Row 500").is_none());
        app.move_to(100.0, 100.0);
        app.wheel(0.0, 20_000.0);
        app.settle();
        let r = app.get("Row 500");
        assert_eq!(app.on_screen(r).y, 0.0);
        assert_eq!(app.on_screen(r), r.bounds());
        app.click(r);
        app.key(Key::Home);
        app.settle();
        assert_eq!(app.on_screen(app.get("Row 0")).y, 0.0);
    }

    #[test]
    fn background_work_and_futures_report_back() {
        let (go, wait) = channel::<()>();
        let mut app = TestApp::new(100.0, 100.0, || {
            let (a, b) = (signal(String::from("waiting")), signal(0));
            background(move || { _ = wait.recv(); "done".to_string() }, move |s| a.set(s));
            spawn(async move { b.set(7) });
            col().children([text(move || a.get()), text(move || b.get().to_string())])
        });
        app.get("7");
        app.get("waiting");
        go.send(()).unwrap();
        app.wait_background();
        app.get("done");
    }

    #[test]
    fn a_covered_element_cannot_be_clicked() {
        let hit = std::panic::catch_unwind(|| {
            let mut app = TestApp::new(100.0, 100.0, || {
                col().children([text("under").on_click(|| ()), col().label("sheet").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).bg(rgb(0))])
            });
            app.click(app.get("under"));
        });
        let why = hit.unwrap_err().downcast::<String>().unwrap();
        assert!(why.contains("covered by \"sheet\""), "{why}");
    }

    #[test]
    fn layout_can_be_checked() {
        let app = TestApp::new(200.0, 100.0, || {
            row().label("bar").pad(10.0, 10.0).gap(10.0).align(Align::Start).children([col().label("a").size(50.0, 20.0), col().label("b").size(30.0, 20.0)])
        });
        let (a, b, bar) = (app.get("a"), app.get("b"), app.get("bar"));
        app.assert_rect(b, 70.0, 10.0, 30.0, 20.0);
        app.assert_apart(&[a, b]);
        app.assert_inside(a, bar);
        assert!(app.tree().contains("70,10 30x20"));
    }

    #[test]
    fn everything_is_dropped_with_the_app() {
        struct D(Rc<Cell<u32>>);
        impl Drop for D {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let n = Rc::new(Cell::new(0));
        let (a, b, c) = (D(n.clone()), D(n.clone()), D(n.clone()));
        let app = TestApp::new(100.0, 100.0, move || {
            every(Duration::from_secs(1), move || _ = &a);
            crate::reactive::effect(move || _ = &b);
            col().on_click(move || _ = &c)
        });
        drop(app);
        assert_eq!(n.get(), 3);
    }
}
