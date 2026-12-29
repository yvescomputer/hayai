//! Keyboard shortcuts and commands. They belong to elements: a shortcut works while its element is on
//! screen and enabled, wherever focus is, and disappears with it.

use super::*;
use crate::{clock, input::*};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
struct Stroke {
    mods: Mods,
    key: Key,
}

pub(crate) struct Shortcut {
    strokes: Vec<Stroke>,
    name: Option<String>,
    run: Rc<dyn Fn()>,
}

/// Keys of a chord pressed so far.
#[derive(Default)]
pub(crate) struct Chord(Vec<Stroke>, Option<Instant>);

const MAC: bool = cfg!(target_os = "macos");

fn stroke(s: &str) -> Option<Stroke> {
    let mut mods = Mods::default();
    let (before, name) = match s.strip_suffix("++") {
        Some(b) => (b, "+"),
        None => s.rsplit_once('+').filter(|p| !p.1.is_empty()).unwrap_or(("", s)),
    };
    for m in before.split('+').filter(|m| !m.is_empty()) {
        match m {
            // The key people press for "copy" on this system.
            "ctrl" | "cmd" | "mod" => *(if MAC { &mut mods.meta } else { &mut mods.ctrl }) = true,
            "control" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" | "option" => mods.alt = true,
            "super" | "win" | "meta" => mods.meta = true,
            _ => return None,
        }
    }
    let mut one = name.chars();
    let key = match name {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "space" => Key::Space,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" => Key::Insert,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        _ => match (one.next(), one.as_str()) {
            (Some(c), "") => Key::Char(c),
            (Some('f'), n) => Key::F(n.parse().ok()?),
            _ => return None,
        },
    };
    Some(Stroke { mods, key })
}

/// "ctrl+k ctrl+s" to strokes. Empty when there is something wrong with it.
fn parse(keys: &str) -> Vec<Stroke> {
    let out: Option<Vec<_>> = keys.to_lowercase().split_whitespace().map(stroke).collect();
    out.unwrap_or_else(|| {
        eprintln!("hayai: no such shortcut: {keys:?}");
        vec![]
    })
}

/// The first keys of a shortcut, for the system's menu bar and for tests.
pub(crate) fn first_key(keys: &str) -> Option<(Mods, Key)> {
    if keys.is_empty() {
        return None;
    }
    parse(keys).first().map(|s| (s.mods, s.key))
}

impl Stroke {
    fn matches(&self, k: &KeyEvent) -> bool {
        if self.key == k.key && self.mods == k.mods {
            return true;
        }
        // "?" is wherever the layout has it, usually on Shift and another key.
        let Key::Char(c) = self.key else { return false };
        let typed = k.text.as_ref().is_some_and(|t| t.chars().eq([c]));
        typed && !c.is_alphanumeric() && Mods { shift: false, ..k.mods } == Mods { shift: false, ..self.mods }
    }
    /// Could also be somebody typing.
    fn types(&self) -> bool {
        let command = self.mods.ctrl || self.mods.alt || self.mods.meta;
        !command && !matches!(self.key, Key::F(_) | Key::Escape)
    }
    fn show(&self, out: &mut String) {
        let m = self.mods;
        let names = if MAC { ["⌃", "⌥", "⇧", "⌘"] } else { ["Ctrl+", "Alt+", "Shift+", "Super+"] };
        for (on, n) in [m.ctrl, m.alt, m.shift, m.meta].into_iter().zip(names) {
            if on {
                out.push_str(n);
            }
        }
        match self.key {
            Key::Char(c) => out.extend(c.to_uppercase()),
            Key::F(n) => out.push_str(&format!("F{n}")),
            Key::PageUp => out.push_str("Page Up"),
            Key::PageDown => out.push_str("Page Down"),
            Key::Escape => out.push_str("Esc"),
            Key::Left => out.push('←'),
            Key::Right => out.push('→'),
            Key::Up => out.push('↑'),
            Key::Down => out.push('↓'),
            k => out.push_str(&format!("{k:?}")),
        }
    }
}

impl Shortcut {
    pub fn shown(&self) -> String {
        let mut out = String::new();
        for s in &self.strokes {
            if !out.is_empty() {
                out.push(' ');
            }
            s.show(&mut out);
        }
        out
    }
}

/// How a shortcut is written on this system: "ctrl+shift+k" is "Ctrl+Shift+K", or "⇧⌘K" on a Mac.
pub fn shown_keys(keys: &str) -> String {
    let mut out = String::new();
    let mut buf = [0u8; 32];
    for part in keys.split_whitespace() {
        let lower = if part.is_ascii() && part.len() <= buf.len() {
            for (dst, &src) in buf.iter_mut().zip(part.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            std::str::from_utf8(&buf[..part.len()]).unwrap()
        } else {
            let mut s = String::new();
            for st in parse(keys) {
                if !s.is_empty() {
                    s.push(' ');
                }
                st.show(&mut s);
            }
            return s;
        };
        let Some(s) = stroke(lower) else {
            eprintln!("hayai: no such shortcut: {keys:?}");
            return String::new();
        };
        if !out.is_empty() {
            out.push(' ');
        }
        s.show(&mut out);
    }
    out
}

/// Something the app can do, for command palettes and cheat sheets.
#[derive(Clone)]
pub struct Command {
    /// What to call it in a list.
    pub name: String,
    /// As shown to people. Empty when there is no shortcut.
    pub keys: String,
    /// The element it belongs to.
    pub el: El,
    run: Rc<dyn Fn()>,
}
impl Command {
    /// One that belongs to no element, for lists such as `kit::open_palette_with`. `about` stands where the keys are otherwise.
    pub fn new(name: impl Into<String>, about: impl Into<String>, f: impl Fn() + 'static) -> Command {
        Command { name: name.into(), keys: about.into(), el: El(NONE), run: Rc::new(f) }
    }
    /// Does it.
    pub fn run(&self) {
        (self.run)()
    }
}

/// What can be done in a window right now: every `command` and `shortcut` of elements that are shown
/// and enabled, in the order they appear.
pub fn commands(win: WindowId) -> Vec<Command> {
    ui(|u| {
        if u.shortcuts.is_empty() {
            return vec![];
        }
        let Some(root) = u.win(win).map(|w| w.root) else { return vec![] };
        let mut out = vec![];
        for id in u.under(root) {
            let Some(shortcuts) = u.n(id).ext.as_ref().map(|e| &e.keys.shortcuts).filter(|s| !s.is_empty()) else { continue };
            for s in shortcuts {
                let name = s.name.clone().unwrap_or_else(|| if id == root { String::new() } else { u.spoken(id) });
                out.push(Command { name, keys: s.shown(), el: El(id), run: s.run.clone() });
            }
        }
        out
    })
}

impl El {
    /// Runs `f` when these keys are pressed while the element is on screen: "ctrl+k", "ctrl+shift+p",
    /// "f2", "?", or a chord such as "ctrl+k ctrl+s". "ctrl" is Command on a Mac; "control" is always Control.
    /// Focused elements get keys first. While a text field has focus, shortcuts that would type something wait.
    pub fn shortcut(self, keys: &str, f: impl Fn() + 'static) -> El {
        self.add_shortcut(None, keys, Rc::new(f))
    }
    /// A named thing the app can do, listed by `commands`. `keys` may be empty.
    pub fn command(self, name: &str, keys: &str, f: impl Fn() + 'static) -> El {
        self.add_shortcut(Some(name.into()), keys, Rc::new(f))
    }
    fn add_shortcut(self, name: Option<String>, keys: &str, run: Rc<dyn Fn()>) -> El {
        let strokes = parse(keys);
        ui(|u| {
            u.nodes[self.0 as usize].ext().keys.shortcuts.push(Shortcut { strokes, name, run });
            if !u.shortcuts.contains(&self.0) {
                u.shortcuts.push(self.0);
            }
            u.mark_meaning(self.0);
        });
        self
    }
}

/// Whether a chord has been started, so the next key belongs to it and not to whoever has focus.
pub(crate) fn in_chord(win: WindowId) -> bool {
    ui(|u| u.win(win).is_some_and(|w| {
        let on = w.chord.1.is_some_and(|t| clock::now() - t < Duration::from_secs(2));
        if !on {
            w.chord = Chord::default();
        }
        on
    }))
}

/// Runs the shortcut for a key, or remembers the key as the start of a chord. Returns whether it was used.
pub(crate) fn run_shortcut(win: WindowId, k: &KeyEvent) -> bool {
    if matches!(k.key, Key::Other(_)) && k.text.is_none() {
        return false; // most likely Shift or Control by itself
    }
    let (used, run) = ui(|u| {
        let Some(w) = u.win(win) else { return (false, None) };
        let chord = w.chord.1.is_some_and(|t| clock::now() - t < Duration::from_secs(2));
        if !chord {
            w.chord = Chord::default();
        }
        if u.shortcuts.is_empty() && !chord {
            return (false, None);
        }
        let w = u.win(win).unwrap();
        let (root, focus) = (w.root, w.focus);
        let typed = std::mem::take(&mut w.chord).0;
        let typing = focus != NONE && !chord && u.is_text_field(focus);
        let modal = u.modal(win);
        let (mut longer, mut best) = (None, None);
        // Inner elements win over what is around them, and otherwise later ones over earlier ones.
        for i in (0..u.shortcuts.len()).rev() {
            let id = u.shortcuts[i];
            for s in &u.n(id).ext.as_ref().unwrap().keys.shortcuts {
                let n = typed.len();
                if s.strokes.len() <= n || s.strokes[..n] != typed[..] || !s.strokes[n].matches(k) || typing && s.strokes[0].types() {
                    continue;
                }
                if !u.usable(id, root) || modal.is_some_and(|m| !u.inside(id, m)) {
                    continue;
                }
                if s.strokes.len() > n + 1 {
                    longer.get_or_insert(s.strokes[..=n].to_vec());
                } else if (!k.repeat || !chord) && best.as_ref().is_none_or(|(b, _)| *b != id && u.inside(id, *b)) {
                    best = Some((id, s.run.clone()));
                }
            }
        }
        if let Some((_, run)) = best {
            return (true, Some(run));
        }
        let used = longer.is_some() || chord;
        if let Some(l) = longer {
            u.win(win).unwrap().chord = Chord(l, Some(clock::now()));
        }
        (used, None)
    });
    if let Some(f) = run {
        f()
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_are_read_and_shown() {
        let ctrl = Mods { ctrl: !MAC, meta: MAC, ..Default::default() };
        assert_eq!(parse("Ctrl+K"), [Stroke { mods: ctrl, key: Key::Char('k') }]);
        assert_eq!(parse("ctrl++"), [Stroke { mods: ctrl, key: Key::Char('+') }]);
        assert_eq!(parse("f11"), [Stroke { mods: Mods::default(), key: Key::F(11) }]);
        assert_eq!(parse("ctrl+k ctrl+s").len(), 2);
        assert!(parse("hyper+k").is_empty() && parse("ctrl+foo").is_empty() && parse("").is_empty());
        if !MAC {
            assert_eq!(shown_keys("ctrl+k shift+pageup"), "Ctrl+K Shift+Page Up");
        }
    }
}
