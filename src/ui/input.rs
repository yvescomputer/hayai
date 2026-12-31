//! Finds what the pointer is over, moves focus, and hands events to elements.
//! An event goes to the innermost element first and then outwards until something handles it.

use super::*;
use crate::{clock::now, input::*};
use std::time::{Duration, Instant};

/// Something the pointer did.
#[derive(Clone, PartialEq, Debug)]
pub struct PointerEvent {
    /// Relative to the element, in logical pixels.
    pub x: f32,
    /// And from its top.
    pub y: f32,
    /// In the window.
    pub wx: f32,
    /// And from the top of the window.
    pub wy: f32,
    /// The button that went down or up.
    pub button: PointerButton,
    /// 1 for a click, 2 for a double click, and so on.
    pub clicks: u8,
    /// Keys held at the moment.
    pub mods: Mods,
}

/// What an element can be told. See `El::on_event`.
#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    /// A button went down on it.
    Down(PointerEvent),
    /// While no button is held: only to elements under the pointer. While held: to whoever handled `Down`.
    Move(PointerEvent),
    /// The button was let go: sent to whoever handled `Down`.
    Up(PointerEvent),
    /// The press was taken away, for example by a drag. No `Up` follows.
    Cancel,
    /// A key, while it or something inside has the keyboard.
    Key(KeyEvent),
    /// From an input method, while it has the keyboard.
    Ime(Ime),
    /// Text from the clipboard.
    Paste(String),
    /// An encoded image, such as the bytes of a PNG file.
    PasteImage(std::sync::Arc<[u8]>),
    /// Files that were copied in a file manager.
    PasteFiles(Vec<std::path::PathBuf>),
    /// Something from the Edit menu, for elements that edit text without being a field: see `edit_focused`.
    Edit(super::edit::EditCommand),
    /// Something from another app is held over the element. Return true to take it.
    DragOver(Dragged),
    /// Sent to who took `DragOver` when the drag went elsewhere or ended.
    DragLeave,
    /// Files were let go on it.
    Drop(Vec<std::path::PathBuf>),
    /// Text was let go on it.
    DropText(String),
    /// Two fingers moving apart: relative change.
    Pinch(f32),
    /// From a screen reader or another assistive program. Only goes to the element itself.
    Assist(Assist),
    /// Sent to the root element when the user closes a window with `confirm_close`.
    CloseRequest,
}

/// What came from the clipboard. See `El::on_paste`.
#[derive(Clone, PartialEq, Debug)]
pub enum Pasted {
    /// Words.
    Text(String),
    /// An encoded image, such as the bytes of a PNG file.
    Image(std::sync::Arc<[u8]>),
    /// Files that were copied in a file manager.
    Files(Vec<std::path::PathBuf>),
}

/// Pointer state of one window.
#[derive(Default)]
pub(crate) struct Pointing {
    pub at: Option<(f32, f32)>,
    /// What is under the pointer, outermost first.
    pub path: Vec<NodeId>,
    /// Gets all pointer events until the button is released.
    pub held: Option<NodeId>,
    /// Pressed element with a click handler.
    pub pressed: Option<NodeId>,
    /// The same, pressed with Enter or Space.
    pub key_pressed: Option<NodeId>,
    pub mods: Mods,
    /// Who takes what is being dragged over the window.
    drag: Option<NodeId>,
    drag_told: Option<bool>,
    clicks: u8,
    last_down: Option<(Instant, f32, f32, PointerButton)>,
    /// The button that is down. It was the first: others that join it start nothing of their own.
    button: Option<PointerButton>,
    pub cursor: Cursor,
    /// A press that may become a gesture, and two fingers on a touchpad that are one.
    pub press: Option<gesture::Press>,
    pub swipe: Option<gesture::Press>,
}

impl Pointing {
    /// Another button is already doing something.
    fn joins(&self, b: PointerButton) -> bool {
        self.button.is_some_and(|f| f != b) && (self.held.is_some() || self.pressed.is_some() || self.press.is_some())
    }
    pub fn forget(&mut self, gone: impl Fn(NodeId) -> bool) {
        self.path.retain(|p| !gone(*p));
        for e in [&mut self.held, &mut self.pressed, &mut self.key_pressed, &mut self.drag] {
            *e = e.filter(|e| !gone(*e));
        }
        self.press.iter_mut().chain(&mut self.swipe).for_each(|p| p.forget(&gone));
    }
}

impl Ui {
    /// Whether something around a field takes more than text from the clipboard.
    pub fn pastes(&self, mut id: NodeId) -> bool {
        while id != NONE {
            if self.n(id).ext.as_ref().is_some_and(|e| e.pastes) {
                return true;
            }
            id = self.n(id).parent;
        }
        false
    }
}

/// Whether the pointer turns into a hand only over links and stays an arrow over buttons, as is usual on a Mac.
/// It is for the whole app; `cursor(Cursor::Hand)` on a button then has no effect.
pub fn hands_only_on_links(on: bool) {
    ui(|u| u.hands_on_links = on);
}

impl El {
    /// Runs when it is clicked, or Enter or Space is pressed while it has the keyboard.
    pub fn on_click(self, f: impl Fn() + 'static) -> El {
        self.ext(|e| e.on_click = Some(Rc::new(f)))
    }
    /// Told when the pointer comes and goes.
    pub fn on_hover(self, f: impl Fn(bool) + 'static) -> El {
        self.ext(|e| e.on_hover.push(Rc::new(f)))
    }
    /// Handles events. Return true to stop them here; after `Down` the element then also gets every
    /// `Move` and the `Up`, wherever the pointer goes.
    pub fn on_event(self, f: impl Fn(&Event) -> bool + 'static) -> El {
        self.ext(|e| e.on_event.push(Rc::new(f)))
    }
    /// Handles a key while this element or something in it has focus. On a window's root element: always.
    /// Enter and Space on a button in it press the button instead.
    pub fn on_key(self, f: impl Fn(&KeyEvent) -> bool + 'static) -> El {
        self.on_event(move |e| matches!(e, Event::Key(k) if f(k)))
    }
    /// Takes files and text dragged here from other apps. The signal is true while they are held over the element.
    pub fn on_drop(self, f: impl Fn(DragData) + 'static) -> Signal<bool> {
        let over = signal(false);
        self.on_event(move |e| {
            let data = match e {
                Event::DragOver(_) => {
                    over.set(true);
                    return true;
                }
                Event::DragLeave => {
                    over.set(false);
                    return true;
                }
                Event::Drop(files) => DragData { files: files.clone(), text: None },
                Event::DropText(t) => DragData { files: vec![], text: Some(t.clone()) },
                _ => return false,
            };
            f(data);
            true
        });
        over
    }
    /// Sees first what is pasted into this element or a text field in it, also pictures and files, which a field does not take by
    /// itself. Return true to keep it from the field.
    pub fn on_paste(self, f: impl Fn(Pasted) -> bool + 'static) -> El {
        self.ext(|e| e.pastes = true).on_event(move |e| match e {
            Event::Paste(t) => f(Pasted::Text(t.clone())),
            Event::PasteImage(i) => f(Pasted::Image(i.clone())),
            Event::PasteFiles(p) => f(Pasted::Files(p.clone())),
            _ => false,
        })
    }
    /// Told when it gets and loses the keyboard.
    pub fn on_focus(self, f: impl Fn(bool) + 'static) -> El {
        self.ext(|e| e.on_focus.push(Rc::new(f)))
    }
    /// Can be focused with a click or Tab. Everything with `on_click` can be already.
    pub fn focusable(self) -> El {
        self.ext(|e| e.focusable = true)
    }
    /// Gives it the keyboard, or as soon as it appears when it is in no window yet.
    pub fn focus(self) -> El {
        set_focus(self.0);
        self
    }
    /// The pointer does not notice the element or anything in it.
    pub fn click_through(self) -> El {
        self.ext(|e| e.click_through = true)
    }
    /// How the pointer looks on it.
    pub fn cursor(self, c: Cursor) -> El {
        self.ext(|e| e.cursor = Some(c))
    }
    /// True while the pointer is over the element.
    pub fn hovered(self) -> Signal<bool> {
        let s = signal(false);
        self.on_hover(move |h| s.set(h));
        s
    }
    /// True while the element is pressed.
    pub fn pressed(self) -> Signal<bool> {
        let s = signal(false);
        self.ext(|e| e.on_press.push(Rc::new(move |h| s.set(h))));
        s
    }
    /// Whether it has the keyboard right now.
    pub fn is_focused(self) -> bool {
        ui(|u| u.windows.iter().any(|w| w.focus == self.0))
    }
    /// Whether it has the keyboard, as a signal.
    pub fn focused(self) -> Signal<bool> {
        let s = signal(false);
        self.on_focus(move |h| s.set(h));
        s
    }
    /// Whether the keyboard is on this element or on something in it, and came with Tab or the arrows rather than with a
    /// click. For what otherwise only appears under the pointer.
    pub fn focused_by_key(self) -> Signal<bool> {
        let s = signal(false);
        self.ext(|e| e.key_inside = Some(s));
        s
    }
}

pub(crate) type Calls = Vec<(Rc<dyn Fn(bool)>, bool)>;
pub(crate) fn call(c: Calls) {
    c.into_iter().for_each(|(f, v)| f(v))
}

/// Another renderer took over, which has nothing yet.
pub(crate) fn send_again() {
    super::res::next_round();
    ui(|u| {
        u.text.forget_glyphs();
        u.nodes.iter_mut().filter_map(|n| n.ext.as_mut()).flat_map(|e| &mut e.chunks).for_each(|c| c.1 = 0);
        u.repaint_all();
    });
}

pub(crate) fn scrolled(layer: LayerId, at: [f64; 2], zoom: f32) {
    let mut win = None;
    let mut told = None;
    let calls = ui(|u| {
        let Some(i) = u.node_of(layer) else { return vec![] };
        let zooms = u.zooms(i);
        let e = u.nodes[i as usize].ext();
        told = e.scrolled;
        (e.exact, e.scroll_at) = (at, at.map(|v| v as f32));
        if let Some(t) = &mut e.stick {
            // It arrived, or somebody scrolled back up.
            let last = std::mem::replace(&mut t.told, at[1]);
            t.heading = t.heading.filter(|h| at[1] < h.0 - 2.0 && at[1] > last - 0.5);
        }
        let rescaled = zooms && std::mem::replace(&mut e.zoom, zoom) != zoom;
        let edits = e.edit.is_some();
        if let Some(t) = &mut u.a11y {
            t.scrolled(i);
        }
        if edits {
            edit::touch(u, i);
        }
        if rescaled {
            u.sharpen_later(i, zoom);
        }
        win = u.window_of(i).map(|w| w.id);
        win.map_or(vec![], |w| u.rehover(w))
    });
    if let Some(s) = told {
        s.set((at[0] as f32, at[1] as f32));
    }
    call(calls);
    if let Some(w) = win {
        gesture::scrolled_under(w);
    }
    edit::scrolled(layer);
}

/// Moves focus to `id` (NONE clears it in the window it was in).
pub(crate) fn set_focus(id: NodeId) {
    let calls = ui(|u| {
        let Some(w) = u.window_of(id).map(|w| w.id) else {
            if id != NONE && !u.nodes.is_gone(id) {
                u.focus_later(id);
            }
            return vec![];
        };
        u.focus(w, id)
    });
    call(calls);
}

/// Calls the widget and handlers of one element.
pub(crate) fn deliver(id: NodeId, ev: &Event) -> bool {
    let (widget, handlers) = ui(|u| match u.nodes.get(id as usize).filter(|n| n.live).and_then(|n| n.ext.as_ref()) {
        Some(e) => (e.widget.clone(), e.on_event.clone()),
        None => (None, vec![]),
    });
    if handlers.iter().any(|h| h(ev)) {
        return true;
    }
    widget.is_some_and(|w| w.borrow_mut().event(El(id), ev))
}

/// Sends an event from the innermost element outwards. Returns who handled it.
fn bubble(path: &[NodeId], mut ev: impl FnMut(NodeId) -> Event) -> Option<NodeId> {
    path.iter().rev().copied().find(|&id| {
        let has = ui(|u| u.nodes[id as usize].ext.as_ref().is_some_and(|e| e.widget.is_some() || !e.on_event.is_empty()));
        has && deliver(id, &ev(id))
    })
}

/// Hands what a menu asks for to who has the keyboard.
pub(super) fn edit(win: WindowId, c: super::edit::EditCommand) -> bool {
    bubble(&focus_path(win), |_| Event::Edit(c)).is_some()
}

/// Places and ways as the app counts them.
fn zoomed(input: Input) -> Input {
    let z = ui(|u| u.zoom);
    match input {
        Input::Pointer(Some((x, y))) => Input::Pointer(Some((x / z, y / z))),
        Input::Wheel { dx, dy } => Input::Wheel { dx: dx / z, dy: dy / z },
        Input::Finger { dx, dy } => Input::Finger { dx: dx / z, dy: dy / z },
        i => i,
    }
}

pub(crate) fn handle_input(win: WindowId, input: Input) {
    let input = zoomed(input);
    if crate::dev::input(win, &input) {
        return;
    }
    let Some((mods, at)) = ui(|u| {
        u.active = Some(win);
        u.win(win).map(|w| (w.input.mods, w.input.at))
    }) else { return };
    let pointer = |id: NodeId, button, clicks| {
        let (wx, wy) = at.unwrap_or((0.0, 0.0));
        let (x, y) = ui(|u| u.from_window(id, wx, wy));
        PointerEvent { x, y, wx, wy, button, clicks, mods }
    };
    match input {
        Input::Pointer(p) => {
            let (held, calls) = ui(|u| {
                let w = u.win(win).unwrap();
                w.input.at = p.or(w.input.at.filter(|_| w.input.held.is_some()));
                (w.input.held, if w.input.held.is_some() { vec![] } else { u.rehover(win) })
            });
            call(calls);
            let Some((wx, wy)) = p else { return };
            if gesture::moved(win, mods) {
                return;
            }
            let ev = |id| {
                let (x, y) = ui(|u| u.from_window(id, wx, wy));
                Event::Move(PointerEvent { x, y, wx, wy, button: PointerButton::Left, clicks: 0, mods })
            };
            match held {
                Some(id) => _ = deliver(id, &ev(id)),
                None => {
                    let path = ui(|u| {
                        let p = &u.windows.iter().find(|w| w.id == win).unwrap().input.path;
                        let any = p.iter().any(|&id| u.nodes[id as usize].ext.as_ref().is_some_and(|e| e.widget.is_some() || !e.on_event.is_empty()));
                        any.then(|| p.clone())
                    });
                    if let Some(path) = path {
                        _ = bubble(&path, ev);
                    }
                }
            }
        }
        Input::Button { button, down } if ui(|u| u.win(win).unwrap().input.joins(button)) => {
            if let Some(id) = ui(|u| u.win(win).unwrap().input.held) {
                let p = pointer(id, button, 1);
                deliver(id, &if down { Event::Down(p) } else { Event::Up(p) });
            }
        }
        Input::Button { button, down: true } => {
            if pressed_outside(win, &hover_path(win), at.unwrap_or_default()) {
                return;
            }
            let (path, clicks, focus, calls) = ui(|u| {
                let w = u.win(win).unwrap();
                let i = &mut w.input;
                let (x, y) = i.at.unwrap_or((0.0, 0.0));
                let again = i.last_down.is_some_and(|(t, px, py, b)| b == button && now().duration_since(t) < Duration::from_millis(400) && (px - x).hypot(py - y) < 5.0);
                i.clicks = if again { i.clicks.saturating_add(1) } else { 1 };
                (i.last_down, i.button) = (Some((now(), x, y, button)), Some(button));
                let (path, clicks) = (i.path.clone(), i.clicks);
                let find = |f: &dyn Fn(&Ext) -> bool| path.iter().rev().copied().find(|&n| u.nodes[n as usize].ext.as_ref().is_some_and(|e| f(e)));
                let focus = find(&|e| e.takes_focus() || e.keeps_focus());
                let focus = focus.filter(|f| !u.n(*f).ext.as_ref().unwrap().keeps_focus()).or(focus.map(|_| u.win_focus(win)));
                let pressed = find(&|e| e.on_click.is_some() && !e.semantics.disabled).filter(|_| button == PointerButton::Left);
                let calls: Calls = pressed.map_or(vec![], |p| u.press_calls(p, true));
                let w = u.win(win).unwrap();
                (w.input.pressed, w.by_key) = (pressed, false);
                (path, clicks, focus, calls)
            });
            call(calls);
            call(ui(|u| u.focus(win, focus.unwrap_or(NONE))));
            let held = bubble(&path, |id| Event::Down(pointer(id, button, clicks)));
            // Something inside that takes the press leaves no click for what is around it.
            let calls = ui(|u| {
                // Its handler may have taken it away.
                let held = held.filter(|h| u.n(*h).live);
                let Some(w) = u.win(win) else { return vec![] };
                w.input.held = held;
                let Some(p) = w.input.pressed.filter(|p| held.is_some_and(|h| h != *p)) else { return vec![] };
                if !u.inside(held.unwrap(), p) {
                    return vec![];
                }
                u.win(win).unwrap().input.pressed = None;
                u.press_calls(p, false)
            });
            call(calls);
            gesture::pressed(win, &path, held, button, |id| pointer(id, button, clicks));
        }
        // The press was taken away, or did nothing but close a menu.
        Input::Button { down: false, .. } if ui(|u| u.win(win).unwrap().input.button.take().is_none()) => call(ui(|u| u.rehover(win))),
        Input::Button { button, down: false } => {
            if button == PointerButton::Left && gesture::finish(win, Phase::End) {
                return call(ui(|u| u.rehover(win)));
            }
            let (held, pressed, clicks) = ui(|u| {
                let i = &mut u.win(win).unwrap().input;
                (i.held.take(), i.pressed.take(), i.clicks)
            });
            if let Some(id) = held {
                deliver(id, &Event::Up(pointer(id, button, clicks)));
            }
            if let Some(id) = pressed {
                let (calls, click) = ui(|u| {
                    let over = u.win(win).is_some_and(|w| w.input.path.contains(&id));
                    let click = u.n(id).ext.as_ref().and_then(|e| e.on_click.clone()).filter(|_| over);
                    (u.press_calls(id, false), click)
                });
                call(calls);
                if let Some(f) = click {
                    f()
                }
            }
            if button == PointerButton::Left && clicks == 2 {
                gesture::double_clicked(&hover_path(win), |id| pointer(id, button, clicks));
            }
            call(ui(|u| u.rehover(win)));
        }
        Input::PointerCancel => {
            gesture::finish(win, Phase::Cancel);
            let (held, calls) = ui(|u| {
                let i = &mut u.win(win).unwrap().input;
                i.button = None;
                let (held, pressed) = (i.held.take(), i.pressed.take());
                (held, pressed.map_or(vec![], |p| u.press_calls(p, false)))
            });
            if let Some(id) = held {
                deliver(id, &Event::Cancel);
            }
            call(calls);
            call(ui(|u| u.rehover(win)));
        }
        Input::Key(k) => key(win, k),
        Input::Mods(m) => ui(|u| u.win(win).unwrap().input.mods = m),
        Input::Ime(i) => _ = bubble(&focus_path(win), |_| Event::Ime(i.clone())),
        Input::Paste(t) => _ = bubble(&focus_path(win), |_| Event::Paste(t.clone())),
        Input::PasteImage(i) => _ = bubble(&focus_path(win), |_| Event::PasteImage(i.clone())),
        Input::PasteFiles(f) => _ = bubble(&focus_path(win), |_| Event::PasteFiles(f.clone())),
        Input::DragOver(d) => drag_over(win, d),
        Input::Drop(f) => drop_here(win, Event::Drop(f)),
        Input::DropText(t) => drop_here(win, Event::DropText(t)),
        Input::State(s) => crate::app::window_changed(win, s),
        Input::Pinch(z) => _ = bubble(&hover_path(win), |_| Event::Pinch(z)),
        Input::Focus(on) => {
            let calls = ui(|u| {
                let w = u.win(win).unwrap();
                w.focused = on;
                let f = w.focus;
                u.focus_calls(f, on)
            });
            call(calls);
        }
        Input::CloseRequest => {
            let root = ui(|u| u.win(win).unwrap().content);
            if !deliver(root, &Event::CloseRequest) {
                crate::app::close_window(win);
            }
        }
        // The driver scrolls by itself. This is what it had no use for.
        Input::Wheel { dx, dy } => gesture::wheeled(win, Some((dx, dy)), false),
        Input::Finger { dx, dy } => gesture::wheeled(win, Some((dx, dy)), true),
        Input::FingerEnd => gesture::wheeled(win, None, true),
    }
}

fn drag_over(win: WindowId, what: Option<Dragged>) {
    let taker = what.and_then(|d| bubble(&hover_path(win), |_| Event::DragOver(d)));
    let old = ui(|u| {
        let old = u.win(win).and_then(|w| std::mem::replace(&mut w.input.drag, taker));
        let takes = what.map(|_| taker.is_some());
        let told = u.win(win).map_or(takes, |w| std::mem::replace(&mut w.input.drag_told, takes));
        if let Some(t) = takes.filter(|_| told != takes) {
            u.requests.push(Request::AcceptDrag(win, t));
        }
        old
    });
    if let Some(o) = old.filter(|_| old != taker) {
        deliver(o, &Event::DragLeave);
    }
}

fn drop_here(win: WindowId, ev: Event) {
    let taker = ui(|u| {
        let i = &mut u.win(win)?.input;
        i.drag_told = None;
        i.drag.take()
    });
    if let Some(id) = taker {
        deliver(id, &Event::DragLeave);
    }
    bubble(&hover_path(win), |_| ev.clone());
}

/// What moved under a resting pointer is hovered now.
pub(crate) fn settle_hover() {
    let calls = ui(|u| {
        if !std::mem::take(&mut u.moved) {
            return vec![];
        }
        let ids: Vec<WindowId> = u.windows.iter().filter(|w| w.input.at.is_some()).map(|w| w.id).collect();
        ids.into_iter().flat_map(|w| u.rehover(w)).collect()
    });
    call(calls);
}

fn hover_path(win: WindowId) -> Vec<NodeId> {
    ui(|u| u.win(win).map(|w| w.input.path.clone()).unwrap_or_default())
}
/// From the window's root to the focused element.
fn focus_path(win: WindowId) -> Vec<NodeId> {
    ui(|u| {
        let Some(w) = u.win(win) else { return vec![] };
        let mut id = if w.focus == NONE { w.content } else { w.focus };
        let mut path = vec![];
        while id != NONE {
            path.push(id);
            id = u.n(id).parent;
        }
        path.reverse();
        path
    })
}

fn key(win: WindowId, k: KeyEvent) {
    if k.key == Key::Escape && k.down && gesture::running(win) && gesture::finish(win, Phase::Cancel) {
        return call(ui(|u| u.rehover(win)));
    }
    // Whatever was pressed with a key lets go again.
    if let Some(id) = ui(|u| u.win(win)?.input.key_pressed.take_if(|_| !k.repeat)) {
        call(ui(|u| u.press_calls(id, false)));
    }
    ui(|u| if let Some(w) = u.win(win) { w.by_key = true });
    if k.down && in_chord(win) && run_shortcut(win, &k) {
        return;
    }
    let path = focus_path(win);
    let closes = |k: &KeyEvent| k.key == Key::Escape && escaped(win);
    // What has focus comes first, also with what Enter and Space do to it: a dialog that acts on Enter must not
    // do so when its Cancel button has focus.
    let (around, own) = path.split_at(path.len().saturating_sub(1));
    if bubble(own, |_| Event::Key(k.clone())).is_some() {
        return;
    }
    let presses = matches!(k.key, Key::Enter | Key::Space) && k.down && k.mods == Mods::default() && ui(|u| own.iter().any(|id| u.clickable(*id)));
    if !presses && bubble(around, |_| Event::Key(k.clone())).is_some() || !k.down || closes(&k) || !presses && (run_shortcut(win, &k) || navigate(win, &k)) {
        return;
    }
    let plain = k.mods == Mods::default();
    match k.key {
        Key::Escape if plain && ui(|u| u.win(win).is_some_and(|w| w.popup.is_some())) => crate::app::close_window(win),
        _ if presses => {
            if k.repeat {
                return;
            }
            let id = *path.last().unwrap();
            let (calls, f) = ui(|u| {
                let w = u.win(win).unwrap();
                (w.input.key_pressed, w.ring) = (Some(id), true);
                (u.press_calls(id, true), u.n(id).ext.as_ref().and_then(|e| e.on_click.clone()))
            });
            call(calls);
            if let Some(f) = f {
                f()
            }
        }
        Key::Left | Key::Right if plain => ui(|u| {
            // Scrolls the innermost area that goes sideways.
            let Some(id) = path.iter().rev().copied().find(|n| u.scrolls(*n)[0]) else { return };
            let x = u.n(id).ext.as_ref().unwrap().exact[0];
            u.scroll_to.push((id, [Some(x + if k.key == Key::Left { -80.0 } else { 80.0 }), None], Some(ScrollAim::Position)));
        }),
        Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::Up | Key::Down | Key::Space if plain || k.key == Key::Space && k.mods == (Mods { shift: true, ..Mods::default() }) => {
            // Scrolls what has focus, or else what the pointer is over, or else the biggest area.
            let hover = hover_path(win);
            let target = ui(|u| {
                let tall = |n: &NodeId| u.scrolls(*n)[1];
                path.iter().rev().chain(hover.iter().rev()).copied().find(|n| tall(n)).or_else(|| {
                    let mut best = None;
                    let mut todo = vec![path[0]];
                    while let Some(i) = todo.pop() {
                        let n = u.n(i);
                        let area = n.rect.w * n.rect.h;
                        if !n.st.away() && tall(&i) && best.is_none_or(|(_, a)| area > a) {
                            best = Some((i, area));
                        }
                        todo.extend(&n.children);
                    }
                    best.map(|b| b.0)
                })
            });
            let Some(id) = target else { return };
            ui(|u| {
                let n = u.n(id);
                let (e, page) = (n.ext.as_ref().unwrap(), n.rect.h as f64 * 0.9);
                let y = e.exact[1];
                let to = match k.key {
                    Key::PageUp => y - page,
                    Key::Space if k.mods.shift => y - page,
                    Key::PageDown | Key::Space => y + page,
                    Key::Up => y - 80.0,
                    Key::Down => y + 80.0,
                    Key::Home => 0.0,
                    _ => u.scroll_size(id).1,
                };
                let step = e.stick.is_some() && !matches!(k.key, Key::Home | Key::End);
                u.scroll_to.push((id, [None, Some(to)], Some(if step { ScrollAim::Step } else { ScrollAim::Position })));
            });
        }
        _ => {}
    }
}

impl Ui {
    fn win_focus(&self, win: WindowId) -> NodeId {
        self.windows.iter().find(|w| w.id == win).map_or(NONE, |w| w.focus)
    }
    fn clickable(&self, id: NodeId) -> bool {
        self.n(id).ext.as_ref().is_some_and(|e| e.on_click.is_some() && e.takes_focus())
    }
    pub fn press_calls(&self, id: NodeId, on: bool) -> Calls {
        self.n(id).ext.as_ref().map_or(vec![], |e| e.on_press.iter().map(|f| (f.clone(), on)).collect())
    }

    /// Returns the hover callbacks to run once the tree is no longer borrowed.
    pub fn rehover(&mut self, win: WindowId) -> Calls {
        let Some(w) = self.windows.iter().find(|w| w.id == win) else { return vec![] };
        if w.input.held.is_some() {
            return vec![];
        }
        let found = w.input.at.and_then(|(x, y)| Some(w.over).filter(|o| *o != NONE).and_then(|o| self.hit(o, x, y)).or_else(|| self.hit(w.root, x, y)));
        let same = {
            let old = &self.windows.iter().find(|w| w.id == win).unwrap().input.path;
            match found {
                None => old.is_empty(),
                Some(mut id) => {
                    let mut k = old.len();
                    while id != NONE && k > 0 && old[k - 1] == id {
                        k -= 1;
                        id = self.n(id).parent;
                    }
                    id == NONE && k == 0
                }
            }
        };
        if same {
            return vec![];
        }
        let path = found.map_or(vec![], |id| self.path_to(id));
        let mut calls = vec![];
        let i = &mut self.win(win).unwrap().input;
        let old = std::mem::replace(&mut i.path, path.clone());
        for (ids, on, other) in [(&old, false, &path), (&path, true, &old)] {
            for &id in ids.iter().filter(|i| !other.contains(i)) {
                let n = &mut self.nodes[id as usize];
                n.hovered = on;
                if let Some(e) = &n.ext {
                    calls.extend(e.on_hover.iter().map(|f| (f.clone(), on)));
                    if e.hover_fill.is_some() {
                        self.mark_paint(id);
                    }
                }
            }
        }
        self.refresh_cursor(win);
        calls
    }
    /// Shows the cursor of what is under the pointer.
    pub fn refresh_cursor(&mut self, win: WindowId) {
        let Some(w) = self.windows.iter().find(|w| w.id == win) else { return };
        let cursor = w.input.path.iter().rev().find_map(|&i| {
            let e = self.n(i).ext.as_ref()?;
            let c = e.cursor.or(e.on_click.as_ref().map(|_| Cursor::Hand))?;
            if c == Cursor::Hand && self.hands_on_links {
                let link = e.over_link || e.semantics.role == Role::Link || (e.edit.is_none() && e.widget.is_some() && self.meaning(i).role == Role::Link);
                return Some(if link { Cursor::Hand } else { Cursor::Arrow });
            }
            Some(c)
        }).unwrap_or_default();
        self.show_cursor(win, cursor);
    }
    /// Tells the platform when the cursor changes.
    pub fn show_cursor(&mut self, win: WindowId, c: Cursor) {
        let Some(w) = self.win(win) else { return };
        if std::mem::replace(&mut w.input.cursor, c) != c {
            self.requests.push(Request::Cursor(win, c));
        }
    }

    pub fn focus_calls(&mut self, id: NodeId, on: bool) -> Calls {
        if id == NONE {
            return vec![];
        }
        let calls = self.nodes[id as usize].ext().on_focus.iter().map(|f| (f.clone(), on)).collect();
        self.mark_paint(id);
        calls
    }
}
