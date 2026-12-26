//! Turns raw key codes into `Key`s and text, with the desktop's layouts, dead keys and compose sequences.
//! libxkbcommon does the work. It is loaded, and layouts are read, on a helper thread: that takes a few
//! milliseconds, and nobody types before the first frame. Keys pressed meanwhile wait and are not lost.

use super::{Qh, State};
use crate::{app::Wake, input::*};
use std::{
    collections::VecDeque,
    ffi::{CString, c_char, c_int, c_void},
    hash::{Hash, Hasher},
    os::fd::{AsRawFd, OwnedFd},
    sync::{OnceLock, mpsc::{Receiver, Sender, channel}},
    time::{Duration, Instant},
};
use wayland_client::{Connection, Dispatch, WEnum, protocol::wl_keyboard};

type P = *mut c_void;

macro_rules! library {
    ($name:ident: $($f:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct $name { $($f: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
        impl $name {
            fn load(lib: P) -> Option<Self> {
                Some($name { $($f: {
                    let f = unsafe { libc::dlsym(lib, concat!("xkb_", stringify!($f), "\0").as_ptr().cast()) };
                    if f.is_null() {
                        return None;
                    }
                    unsafe { std::mem::transmute::<P, unsafe extern "C" fn($($a),*) $(-> $r)?>(f) }
                },)* })
            }
        }
    };
}
library!(Xkb:
    context_new(c_int) -> P;
    context_unref(P);
    keymap_new_from_buffer(P, *const c_char, usize, c_int, c_int) -> P;
    keymap_unref(P);
    keymap_key_get_syms_by_level(P, u32, u32, u32, *mut *const u32) -> c_int;
    keymap_num_layouts(P) -> u32;
    keymap_key_repeats(P, u32) -> c_int;
    state_new(P) -> P;
    state_unref(P);
    state_update_mask(P, u32, u32, u32, u32, u32, u32) -> c_int;
    state_key_get_one_sym(P, u32) -> u32;
    state_key_get_utf8(P, u32, *mut c_char, usize) -> c_int;
    state_key_get_layout(P, u32) -> u32;
    state_mod_name_is_active(P, *const c_char, c_int) -> c_int;
    keysym_to_utf32(u32) -> u32;
    compose_table_new_from_locale(P, *const c_char, c_int) -> P;
    compose_state_new(P, c_int) -> P;
    compose_state_feed(P, u32) -> c_int;
    compose_state_get_status(P) -> c_int;
    compose_state_get_utf8(P, *mut c_char, usize) -> c_int;
    compose_state_reset(P);
);

struct Lib {
    x: Xkb,
    /// Null when the language has no compose table.
    compose: P,
}
// libxkbcommon's objects may move between threads, as long as only one at a time uses them and what they belong to.
// That is why every keymap gets a context of its own. The compose state is only touched where keys are read.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let so = libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        let x = Xkb::load((!so.is_null()).then_some(so)?)?;
        let context = (x.context_new)(0);
        if context.is_null() {
            return None;
        }
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty());
        let locale = CString::new(locale.unwrap_or_default()).ok()?;
        let table = |l: &std::ffi::CStr| (x.compose_table_new_from_locale)(context, l.as_ptr(), 0);
        let mut found = table(&locale);
        if found.is_null() {
            found = table(c"en_US.UTF-8");
        }
        let compose = if found.is_null() { found } else { (x.compose_state_new)(found, 0) };
        Some(Lib { x, compose })
    }).as_ref()
}

pub(super) struct Keymap {
    lib: &'static Lib,
    map: P,
    state: P,
    /// Which of its layouts have Latin letters, unlike Greek or Russian.
    latin: Vec<bool>,
}
unsafe impl Send for Keymap {}
impl Drop for Keymap {
    fn drop(&mut self) {
        unsafe {
            (self.lib.x.state_unref)(self.state);
            (self.lib.x.keymap_unref)(self.map);
        }
    }
}

fn text(get: impl Fn(*mut c_char, usize) -> c_int) -> String {
    let mut b = [0u8; 64];
    let n = get(b.as_mut_ptr().cast(), b.len()).clamp(0, 63) as usize;
    String::from_utf8_lossy(&b[..n]).into_owned()
}

impl Keymap {
    fn new(source: &[u8]) -> Option<Keymap> {
        let lib = lib()?;
        let len = source.iter().position(|b| *b == 0).unwrap_or(source.len());
        unsafe {
            // 1: without looking for files, which only names of layouts need.
            let context = (lib.x.context_new)(1);
            if context.is_null() {
                return None;
            }
            let map = (lib.x.keymap_new_from_buffer)(context, source.as_ptr().cast(), len, 1, 0);
            // The keymap holds on to it.
            (lib.x.context_unref)(context);
            if map.is_null() {
                return None;
            }
            let mut k = Keymap { lib, map, state: (lib.x.state_new)(map), latin: vec![] };
            // The keys of A, S and D say enough about a layout.
            k.latin = (0..(lib.x.keymap_num_layouts)(map)).map(|l| [30, 31, 32].iter().any(|c| k.plain(*c, l).is_some_and(|c| c.is_ascii()))).collect();
            Some(k)
        }
    }
    fn base(&self, code: u32, layout: u32) -> u32 {
        let mut syms = std::ptr::null();
        let n = unsafe { (self.lib.x.keymap_key_get_syms_by_level)(self.map, code + 8, layout, 0, &mut syms) };
        if n > 0 { unsafe { *syms } } else { 0 }
    }
    fn plain(&self, code: u32, layout: u32) -> Option<char> {
        self.char(self.base(code, layout))
    }
    fn char(&self, sym: u32) -> Option<char> {
        // Dead keys stand for the accent they type.
        const DEAD: &str = "`´^~¯˘˙¨˚˝ˇ¸˛";
        if (0xFE50..=0xFE5C).contains(&sym) {
            return DEAD.chars().nth((sym - 0xFE50) as usize);
        }
        char::from_u32(unsafe { (self.lib.x.keysym_to_utf32)(sym) }).filter(|c| !c.is_control())
    }
    pub fn mods(&self) -> Mods {
        let on = |name: &std::ffi::CStr| unsafe { (self.lib.x.state_mod_name_is_active)(self.state, name.as_ptr(), 8) > 0 };
        Mods { shift: on(c"Shift"), ctrl: on(c"Control"), alt: on(c"Mod1"), meta: on(c"Mod4") }
    }
    fn update(&self, depressed: u32, latched: u32, locked: u32, group: u32) {
        unsafe { (self.lib.x.state_update_mask)(self.state, depressed, latched, locked, 0, 0, group) };
    }

    fn event(&self, code: u32, down: bool) -> KeyEvent {
        let x = &self.lib.x;
        let mods = self.mods();
        let (sym, layout) = unsafe { ((x.state_key_get_one_sym)(self.state, code + 8), (x.state_key_get_layout)(self.state, code + 8)) };
        // The number pad means different things with and without Num Lock; other keys are named by what they are.
        let named = if (0xFF80..=0xFFBD).contains(&sym) { sym } else { self.base(code, layout) };
        let mut key = key_of(named).or_else(|| self.char(named).map(|c| Key::Char(c.to_lowercase().next().unwrap_or(c)))).unwrap_or(Key::Other(code));
        if let Key::Char(c) = key {
            // Ctrl+C has to work on a Russian keyboard as well.
            if !c.is_ascii() && (mods.ctrl || mods.alt || mods.meta) && !self.latin.get(layout as usize).copied().unwrap_or(true) {
                let other = self.latin.iter().position(|l| *l).and_then(|l| self.plain(code, l as u32));
                key = other.or_else(|| american(code)).map_or(key, Key::Char);
            }
        }
        let mut typed = None;
        if down {
            typed = Some(text(|b, n| unsafe { (x.state_key_get_utf8)(self.state, code + 8, b, n) }));
            if !self.lib.compose.is_null() {
                let c = self.lib.compose;
                // Fed: 1 means it was not a modifier or similar.
                if unsafe { (x.compose_state_feed)(c, sym) } == 1 {
                    match unsafe { (x.compose_state_get_status)(c) } {
                        2 => {
                            typed = Some(text(|b, n| unsafe { (x.compose_state_get_utf8)(c, b, n) }));
                            unsafe { (x.compose_state_reset)(c) };
                        }
                        1 => typed = None,
                        3 => {
                            typed = None;
                            unsafe { (x.compose_state_reset)(c) };
                        }
                        _ => {}
                    }
                }
            }
        }
        let shortcut = mods.ctrl || mods.alt || mods.meta;
        let text = typed.filter(|t| !shortcut && !t.is_empty() && !t.chars().any(char::is_control));
        KeyEvent { key, text, mods, down, repeat: false }
    }
}

fn key_of(sym: u32) -> Option<Key> {
    Some(match sym {
        0xFF0D | 0xFF8D => Key::Enter,
        0xFF09 | 0xFE20 | 0xFF89 => Key::Tab,
        0x20 | 0xFF80 => Key::Space,
        0xFF1B => Key::Escape,
        0xFF08 => Key::Backspace,
        0xFFFF | 0xFF9F => Key::Delete,
        0xFF63 | 0xFF9E => Key::Insert,
        0xFF51 | 0xFF96 => Key::Left,
        0xFF52 | 0xFF97 => Key::Up,
        0xFF53 | 0xFF98 => Key::Right,
        0xFF54 | 0xFF99 => Key::Down,
        0xFF50 | 0xFF95 => Key::Home,
        0xFF57 | 0xFF9C => Key::End,
        0xFF55 | 0xFF9A => Key::PageUp,
        0xFF56 | 0xFF9B => Key::PageDown,
        0xFFBE..=0xFFE0 => Key::F((sym - 0xFFBD) as u8),
        _ => return None,
    })
}

/// The letter at a position of an American keyboard.
fn american(code: u32) -> Option<char> {
    let (start, row) = match code {
        2..=13 => (2, "1234567890-="),
        16..=27 => (16, "qwertyuiop[]"),
        30..=41 => (30, "asdfghjkl;'`"),
        43..=53 => (43, "\\zxcvbnm,./"),
        _ => return None,
    };
    row.chars().nth((code - start) as usize)
}

/// Keys that are in the same place everywhere, for when there is no layout to go by.
fn fixed(code: u32) -> Key {
    match code {
        1 => Key::Escape, 14 => Key::Backspace, 15 => Key::Tab, 28 => Key::Enter, 57 => Key::Space,
        102 => Key::Home, 103 => Key::Up, 104 => Key::PageUp, 105 => Key::Left, 106 => Key::Right,
        107 => Key::End, 108 => Key::Down, 109 => Key::PageDown, 110 => Key::Insert, 111 => Key::Delete,
        59..=68 => Key::F((code - 58) as u8), 87 | 88 => Key::F((code - 76) as u8),
        c => american(c).map_or(Key::Other(c), Key::Char),
    }
}

enum Raw {
    Map(u64),
    Key(u32, bool),
    /// Depressed, latched, locked, layout.
    Mods([u32; 4]),
}

type Ready = (u64, Option<Keymap>);
/// So many layouts are kept.
const MOST: usize = 6;

pub(super) struct Keys {
    /// Layouts read so far, by the hash of their text. Desktops switch between them when there are several keyboards.
    maps: Vec<Ready>,
    now: u64,
    done: (Sender<Ready>, Receiver<Ready>),
    wake: Wake,
    waiting: VecDeque<Raw>,
    delay: Duration,
    /// None: keys do not repeat.
    rate: Option<Duration>,
    held: Option<(u32, KeyEvent, Instant)>,
}

impl Keys {
    pub fn new(wake: Wake) -> Keys {
        Keys {
            maps: vec![], now: 0, done: channel(), wake, waiting: VecDeque::new(), delay: Duration::from_millis(400),
            rate: Some(Duration::from_millis(33)), held: None,
        }
    }
    fn map(&self) -> Option<&Keymap> {
        self.maps.iter().find(|m| m.0 == self.now)?.1.as_ref()
    }
    /// When the next repeated key is due.
    pub fn due(&self) -> Option<Instant> {
        self.held.as_ref().map(|h| h.2)
    }

    fn load(&mut self, fd: OwnedFd, size: u32) {
        // Everybody has the same open file, so it is read without moving its position.
        let mut b = vec![0; (size as usize).min(16 << 20)];
        let n = unsafe { libc::pread(fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len(), 0) };
        b.truncate(n.max(0) as usize);
        let mut h = rustc_hash::FxHasher::default();
        b.hash(&mut h);
        let id = h.finish();
        if self.switch(id) {
            let (tx, wake) = (self.done.0.clone(), self.wake.clone());
            _ = std::thread::Builder::new().name("keymap".into()).spawn(move || {
                let map = Keymap::new(&b);
                if map.is_none() {
                    eprintln!("hayai: no keyboard layout, so no typing: libxkbcommon is missing or cannot read it");
                }
                _ = tx.send((id, map));
                wake.wake();
            });
        }
    }
    /// Uses this layout from here on. Returns whether it has to be read first.
    fn switch(&mut self, id: u64) -> bool {
        let new = !self.maps.iter().any(|m| m.0 == id) && !self.waits_for(id);
        self.waiting.push_back(Raw::Map(id));
        new
    }
    fn waits_for(&self, id: u64) -> bool {
        self.waiting.iter().any(|w| matches!(w, Raw::Map(m) if *m == id))
    }

    /// Works through what came in, as far as the layouts are ready, and repeats keys that are held.
    pub fn run(&mut self, out: &mut Vec<Input>) {
        while let Ok(m) = self.done.1.try_recv() {
            // The oldest one makes room, unless it is in use or about to be.
            if let Some(i) = self.maps.iter().position(|m| m.0 != self.now && !self.waits_for(m.0)).filter(|_| self.maps.len() >= MOST) {
                self.maps.remove(i);
            }
            self.maps.push(m);
        }
        while let Some(w) = self.waiting.front() {
            if matches!(w, Raw::Map(id) if self.maps.iter().all(|m| m.0 != *id)) {
                break;
            }
            match self.waiting.pop_front().unwrap() {
                Raw::Map(id) => (self.now, self.held) = (id, None),
                Raw::Mods([d, la, lo, group]) => {
                    if let Some(m) = self.map() {
                        m.update(d, la, lo, group);
                        out.push(Input::Mods(m.mods()));
                    }
                }
                Raw::Key(code, down) => self.key(code, down, out),
            }
        }
        let now = Instant::now();
        if let (Some((_, k, at)), Some(rate)) = (&mut self.held, self.rate) {
            // After a long pause one repetition is enough.
            if *at <= now {
                out.push(Input::Key(k.clone()));
                *at = (*at + rate).max(now);
            }
        }
    }

    fn key(&mut self, code: u32, down: bool, out: &mut Vec<Input>) {
        let e = match self.map() {
            Some(m) => m.event(code, down),
            None => KeyEvent { key: fixed(code), text: None, mods: Mods::default(), down, repeat: false },
        };
        // The newest key repeats. Shift and the like do not, and do not end it either.
        let repeats = self.map().is_none_or(|m| unsafe { (m.lib.x.keymap_key_repeats)(m.map, code + 8) != 0 });
        if down && repeats {
            self.held = self.rate.map(|_| (code, KeyEvent { repeat: true, ..e.clone() }, Instant::now() + self.delay));
        } else if self.held.as_ref().is_some_and(|h| h.0 == code) {
            self.held = None;
        }
        out.push(Input::Key(e));
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(s: &mut Self, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &Qh) {
        use wl_keyboard::{Event as E, KeyState, KeymapFormat};
        match e {
            E::Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } => s.keys.load(fd, size),
            E::RepeatInfo { rate, delay } => {
                s.keys.rate = (rate > 0).then(|| Duration::from_secs_f64(1.0 / rate as f64));
                // Or the loop would wake up for a key that is always due and never comes.
                s.keys.held = s.keys.held.take().filter(|_| rate > 0);
                s.keys.delay = Duration::from_millis(delay.max(0) as u64);
            }
            E::Enter { surface, serial, .. } => {
                s.keys_in = s.surface_window(&surface);
                s.serial = serial;
                s.refocus();
            }
            E::Leave { .. } => {
                s.keys.held = None;
                s.keys_in = None;
                s.refocus();
            }
            E::Key { key, state, serial, .. } => {
                let down = state == WEnum::Value(KeyState::Pressed);
                if down {
                    (s.serial, s.press_serial) = (serial, serial);
                }
                s.keys.waiting.push_back(Raw::Key(key, down));
                s.type_keys();
            }
            E::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                s.keys.waiting.push_back(Raw::Mods([mods_depressed, mods_latched, mods_locked, group]));
                s.type_keys();
            }
            _ => {}
        }
    }
}

impl State {
    /// Hands what was typed to the window that has the keyboard.
    pub(super) fn type_keys(&mut self) {
        let mut out = vec![];
        self.keys.run(&mut out);
        let to = self.focus_told;
        out.into_iter().for_each(|i| self.push(to, i));
    }

    /// A menu has the keyboard while it is open, whatever window the desktop gave it to.
    pub(super) fn refocus(&mut self) {
        let menu = self.windows.iter().rev().find(|w| w.grabs()).map(|w| w.id);
        let to = menu.filter(|_| self.keys_in.is_some()).or(self.keys_in);
        if to == self.focus_told {
            return;
        }
        let old = std::mem::replace(&mut self.focus_told, to);
        self.push(old, Input::Mods(Mods::default()));
        self.push(old, Input::Focus(false));
        self.push(to, Input::Focus(true));
        self.keys.held = None;
        if let Some(m) = self.keys.map() {
            let mods = m.mods();
            self.push(to, Input::Mods(mods));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of a layout, made by libxkbcommon from its name.
    fn layout(names: &str) -> Vec<u8> {
        let so = unsafe { libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_NOW) };
        unsafe {
            let new: unsafe extern "C" fn(P, *const [*const c_char; 5], c_int) -> P = std::mem::transmute(libc::dlsym(so, c"xkb_keymap_new_from_names".as_ptr()));
            let get: unsafe extern "C" fn(P, c_int) -> *mut c_char = std::mem::transmute(libc::dlsym(so, c"xkb_keymap_get_as_string".as_ptr()));
            let (rules, model, names) = (c"evdev", c"pc105", CString::new(names).unwrap());
            let none = c"".as_ptr();
            let map = new((lib().unwrap().x.context_new)(0), &[rules.as_ptr(), model.as_ptr(), names.as_ptr(), none, none], 0);
            std::ffi::CStr::from_ptr(get(map, 1)).to_bytes().to_vec()
        }
    }
    fn press(k: &Keymap, code: u32) -> (Key, Option<String>) {
        let e = k.event(code, true);
        k.event(code, false);
        (e.key, e.text)
    }
    fn typed(c: char, t: &str) -> (Key, Option<String>) {
        (Key::Char(c), Some(t.into()))
    }
    const SHIFT: u32 = 1;
    const CTRL: u32 = 4;
    const NUM: u32 = 16;
    const ALTGR: u32 = 128;

    #[test]
    fn switching_layouts_never_gets_stuck() {
        let mut roll = crate::testing::dice();
        let (mut k, mut reading) = (Keys::new(Wake::new(|| ())), vec![]);
        for _ in 0..crate::testing::rounds(20_000) {
            if roll(3) > 0 {
                let id = 1 + roll(12) as u64;
                if k.switch(id) {
                    reading.push(id);
                }
            } else if !reading.is_empty() {
                // They are read at the same time and become ready in any order.
                let id = reading.swap_remove(roll(reading.len()));
                k.done.0.send((id, None)).unwrap();
            }
            k.run(&mut vec![]);
            if reading.is_empty() {
                assert!(k.waiting.is_empty(), "waits for a layout nobody reads");
            }
            assert!(k.now == 0 || k.maps.iter().any(|m| m.0 == k.now));
        }
        assert!(k.maps.len() <= 13);
    }

    // One test, because the compose state is shared, as in the app, where there is one keyboard.
    #[test]
    fn layouts() {
        let k = Keymap::new(&layout("ch")).unwrap();
        assert_eq!(press(&k, 21), typed('z', "z"));
        k.update(SHIFT, 0, 0, 0);
        assert_eq!(press(&k, 21), typed('z', "Z"));
        assert_eq!(press(&k, 3), typed('2', "\""));
        k.update(ALTGR, 0, 0, 0);
        assert_eq!(press(&k, 3), typed('2', "@"));
        assert_eq!(k.mods(), Mods::default());
        k.update(CTRL, 0, 0, 0);
        assert_eq!(press(&k, 46), (Key::Char('c'), None));
        assert!(k.mods().ctrl);
        // ^ is a dead key: it types nothing by itself, and changes the next letter.
        k.update(0, 0, 0, 0);
        assert_eq!(press(&k, 13), (Key::Char('^'), None));
        assert_eq!(press(&k, 18), typed('e', "ê"));
        assert_eq!(press(&k, 18), typed('e', "e"));
        // The number pad.
        assert_eq!(press(&k, 72), (Key::Up, None));
        k.update(0, 0, NUM, 0);
        assert_eq!(press(&k, 72), typed('8', "8"));
        assert_eq!(press(&k, 28), (Key::Enter, None));
        assert_eq!(press(&k, 57), (Key::Space, Some(" ".into())));

        let k = Keymap::new(&layout("ru")).unwrap();
        assert_eq!(press(&k, 46), typed('с', "с"));
        k.update(CTRL, 0, 0, 0);
        assert_eq!(press(&k, 46), (Key::Char('c'), None));

        let k = Keymap::new(&layout("de,us")).unwrap();
        assert_eq!(press(&k, 39), typed('ö', "ö"));
        k.update(CTRL, 0, 0, 0);
        assert_eq!(press(&k, 39), (Key::Char('ö'), None));
        k.update(0, 0, 0, 1);
        assert_eq!(press(&k, 39), typed(';', ";"));
        assert!(Keymap::new(b"nonsense").is_none());
    }
}
