//! What is typed, and which window gets it.

use super::{Qh, State};
use crate::{input::*, platform::linux_keys::{Keymap, Raw}};
use std::{hash::{Hash, Hasher}, os::fd::{AsRawFd, OwnedFd}, time::Duration};
use wayland_client::{Connection, Dispatch, WEnum, protocol::wl_keyboard};

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(s: &mut Self, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &Qh) {
        use wl_keyboard::{Event as E, KeyState, KeymapFormat};
        match e {
            E::Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } => s.load_keys(fd, size),
            E::RepeatInfo { rate, delay } => {
                s.keys.repeat((rate > 0).then(|| Duration::from_secs_f64(1.0 / rate as f64)), Duration::from_millis(delay.max(0) as u64));
            }
            E::Enter { surface, serial, .. } => {
                s.keys_in = s.surface_window(&surface);
                s.serial = serial;
                s.refocus();
            }
            E::Leave { .. } => {
                s.keys.let_go();
                s.keys_in = None;
                s.refocus();
            }
            E::Key { key, state, serial, .. } => {
                let down = state == WEnum::Value(KeyState::Pressed);
                if down {
                    (s.serial, s.press_serial) = (serial, serial);
                }
                s.keys.take(Raw::Key(key, down, false));
                s.type_keys();
            }
            E::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                s.keys.take(Raw::Mods([mods_depressed, mods_latched, mods_locked, group]));
                s.type_keys();
            }
            _ => {}
        }
    }
}

impl State {
    fn load_keys(&mut self, fd: OwnedFd, size: u32) {
        // Everybody has the same open file, so it is read without moving its position.
        let mut b = vec![0; (size as usize).min(16 << 20)];
        let n = unsafe { libc::pread(fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len(), 0) };
        b.truncate(n.max(0) as usize);
        let mut h = rustc_hash::FxHasher::default();
        b.hash(&mut h);
        self.keys.load(h.finish(), move || Keymap::new(&b));
    }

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
        self.keys.let_go();
        if let Some(mods) = self.keys.mods() {
            self.push(to, Input::Mods(mods));
        }
    }
}
