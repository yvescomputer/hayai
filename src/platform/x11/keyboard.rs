//! What is typed, and which window gets it.

use super::*;
use crate::{input::Mods, platform::linux_keys::{Keymap, Raw}};
use std::ffi::c_void;
use x11rb::protocol::{xinput::{NotifyDetail, NotifyMode}, xkb::{self, ConnectionExt as _}};

/// The connection, for libxkbcommon on another thread. It takes care of taking turns.
struct Line(Conn);
impl Line {
    fn raw(&self) -> *mut c_void {
        self.0.get_raw_xcb_connection()
    }
}
unsafe impl Send for Line {}

impl State {
    pub(super) fn start_keyboard(&mut self) {
        // The server repeats what is held, at the user's rate.
        self.keys.repeat(None, Duration::ZERO);
        let on = self.c.xkb_use_extension(1, 0).ok().and_then(|r| r.reply().ok()).is_some_and(|r| r.supported);
        if on {
            use xkb::EventType as T;
            let what = T::NEW_KEYBOARD_NOTIFY | T::MAP_NOTIFY | T::STATE_NOTIFY;
            let parts = xkb::MapPart::KEY_TYPES | xkb::MapPart::KEY_SYMS | xkb::MapPart::MODIFIER_MAP | xkb::MapPart::EXPLICIT_COMPONENTS | xkb::MapPart::KEY_ACTIONS | xkb::MapPart::VIRTUAL_MODS | xkb::MapPart::VIRTUAL_MOD_MAP;
            _ = self.c.xkb_select_events(xkb::ID::USE_CORE_KBD.into(), T::default(), what, parts, parts, &Default::default());
        }
        self.load_keys();
    }

    /// The layout is another one now.
    pub(super) fn load_keys(&mut self) {
        self.maps += 1;
        // Several changes often come together: only the newest is worth reading.
        let line = Line(self.c.clone());
        let names = self.c.get_property(false, self.root, self.a._XKB_RULES_NAMES, AtomEnum::STRING, 0, 1024).ok().and_then(|r| r.reply().ok()).map_or(vec![], |r| r.value);
        self.keys.load(self.maps, move || Keymap::of_server(line.raw()).or_else(|| Keymap::named(&names)));
    }

    pub(super) fn mods(&mut self, e: &xkb::StateNotifyEvent) {
        self.time = e.time;
        if self.focus_told.is_some() {
            self.keys.take(Raw::Mods([e.base_mods.into(), e.latched_mods.into(), e.locked_mods.into(), u8::from(e.group) as u32]));
        }
    }

    pub(super) fn key(&mut self, e: &xinput::KeyPressEvent, down: bool) {
        self.time = e.time;
        if down {
            self.press_time = e.time;
        }
        if self.drags() {
            if down && e.detail == 9 {
                self.cancel_drag();
            }
            return;
        }
        if !self.ime_key(e, down) {
            self.typed(e, down);
        }
    }
    pub(super) fn typed(&mut self, e: &xinput::KeyPressEvent, down: bool) {
        self.keys.take(Raw::Mods([e.mods.base, e.mods.latched, e.mods.locked, e.group.effective as u32]));
        self.keys.take(Raw::Key(e.detail.saturating_sub(8), down, State::repeats(e)));
    }

    /// Hands what was typed to the window that has the keyboard.
    pub(super) fn type_keys(&mut self) {
        let mut out = vec![];
        self.keys.run(&mut out);
        let to = self.focus_told;
        out.into_iter().for_each(|i| self.push(to, i));
    }

    pub(super) fn focus(&mut self, e: &xinput::FocusInEvent, on: bool) {
        self.time = e.time;
        // Neither a grab, which is over soon, nor the pointer being there gives a window the keyboard.
        if e.mode == NotifyMode::GRAB || matches!(e.detail, NotifyDetail::POINTER | NotifyDetail::POINTER_ROOT | NotifyDetail::NONE) {
            return;
        }
        let Some(id) = self.id_of(e.event) else { return };
        self.set_active(id, on);
        if on {
            self.keys_in = Some(id);
        } else {
            self.keys_in = self.keys_in.filter(|k| *k != id);
        }
        self.refocus();
    }

    /// A menu has the keyboard while it is open, whatever window the desktop gave it to.
    pub(super) fn refocus(&mut self) {
        let menu = self.windows.iter().rev().find(|w| w.grabs()).map(|w| w.id);
        let to = menu.filter(|_| self.keys_in.is_some() || self.grabbed.is_some_and(|g| g.1)).or(self.keys_in);
        if to == self.focus_told {
            return;
        }
        self.type_keys();
        let old = std::mem::replace(&mut self.focus_told, to);
        self.push(old, Input::Mods(Mods::default()));
        self.push(old, Input::Focus(false));
        self.push(to, Input::Focus(true));
        self.keys.let_go();
        if let Some(mods) = self.keys.mods() {
            self.push(to, Input::Mods(mods));
        }
        self.update_ime();
    }
}
