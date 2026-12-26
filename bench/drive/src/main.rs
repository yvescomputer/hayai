//! Plays the user: mouse, keyboard with any layout, and an input method, through the desktop's own protocols.
//! usage: drive <commands...>, or one command per line on stdin       (inside desk.sh)
//!
//!   at X Y          move there (pixels of the whole desktop, logical)
//!   down|up|click [left|right|middle]
//!   wheel N         wheel steps; parts of a step are fine
//!   finger DX DY, lift
//!   layout NAME     such as ch or "us,ru"; needs xkbcli
//!   mods N          bits: 1 shift, 4 control, 8 alt, 64 super, 128 alt gr
//!   group N         layout number
//!   key CODE...     press and release evdev codes
//!   press ctrl+k    the same by name, on a US layout: letters, digits, enter, down, esc and so on
//!   type TEXT       letters, digits and common signs
//!   hold CODE MS
//!   ime             become the input method; says when a text field comes or goes
//!   preedit TEXT, commit TEXT, delete BEFORE AFTER
//!   sleep MS
use std::{io::{BufRead, Write}, os::fd::{AsFd, FromRawFd, OwnedFd}, process::Command, time::Duration};
use wayland_client::{globals::{registry_queue_init, GlobalListContents}, protocol::*, *};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{zwp_input_method_manager_v2::ZwpInputMethodManagerV2 as Imm, zwp_input_method_v2::{self as im, ZwpInputMethodV2 as Im}},
    zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Vkm, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Vk},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Vpm, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Vp};

/// Signs that need Shift, and the key they are on.
const SHIFTED: [(char, char); 14] = [('!', '1'), ('@', '2'), ('#', '3'), ('*', '8'), ('(', '9'), (')', '0'), ('_', '-'), ('+', '='), (':', ';'), ('"', '\''), ('~', '`'), ('?', '/'), ('>', '.'), ('<', ',')];

#[derive(Default)]
struct S {
    done: u32,
}
fn now() -> u32 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    (t.tv_sec * 1000 + t.tv_nsec / 1_000_000) as u32
}

struct Drive {
    q: EventQueue<S>,
    s: S,
    ptr: Vp,
    keys: Option<Vk>,
    vkm: Vkm,
    imm: Option<Imm>,
    ime: Option<Im>,
    seat: wl_seat::WlSeat,
    size: (u32, u32),
    mods: (u32, u32),
}

impl Drive {
    fn sync(&mut self) {
        self.q.roundtrip(&mut self.s).unwrap();
    }
    fn layout(&mut self, name: &str) {
        let out = Command::new("xkbcli").args(["compile-keymap", "--layout", name]).output().expect("xkbcli");
        let text = [out.stdout, vec![0]].concat();
        let h = self.q.handle();
        let new = self.keys.is_none();
        let k = self.keys.get_or_insert_with(|| self.vkm.create_virtual_keyboard(&self.seat, &h, ()));
        let fd = unsafe { OwnedFd::from_raw_fd(libc::memfd_create(c"keymap".as_ptr(), 0)) };
        let mut f = std::fs::File::from(fd);
        f.write_all(&text).unwrap();
        k.keymap(1, f.as_fd(), text.len() as u32);
        self.sync();
        if new {
            // Apps have to notice first that there is a keyboard.
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn key(&mut self, code: u32, down: bool) {
        if self.keys.is_none() {
            self.layout("us");
        }
        self.keys.as_ref().unwrap().key(now(), code, down as u32);
        self.sync();
    }
    /// A key by name while others are held.
    fn stroke(&mut self, name: &str, mods: u32) {
        let row = |r: &[&str]| r.iter().find_map(|r| { let (from, keys) = r.split_once(' ')?; Some(from.parse::<u32>().ok()? + keys.find(name).filter(|_| name.len() == 1)? as u32) });
        let code = row(&["2 1234567890-=", "16 qwertyuiop[]", "30 asdfghjkl;'`", "44 zxcvbnm,./"]).or_else(|| Some(match name {
            "esc" => 1, "backspace" => 14, "tab" => 15, "enter" => 28, " " | "space" => 57, "\\" => 43, "home" => 102, "up" => 103, "pageup" => 104, "left" => 105, "right" => 106, "end" => 107,
            "down" => 108, "pagedown" => 109, "delete" => 111, "f9" => 67, _ => return None,
        })).unwrap_or_else(|| panic!("{name}: no such key"));
        if self.keys.is_none() {
            self.layout("us");
        }
        self.keys.as_ref().unwrap().modifiers(self.mods.0 | mods, 0, 0, self.mods.1);
        self.key(code, true);
        self.key(code, false);
        self.keys.as_ref().unwrap().modifiers(self.mods.0, 0, 0, self.mods.1);
        self.sync();
        std::thread::sleep(Duration::from_millis(8));
    }
    fn button(&mut self, name: Option<&str>, down: bool) {
        let b = match name { Some("right") => 0x111, Some("middle") => 0x112, _ => 0x110 };
        self.ptr.button(now(), b, if down { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released });
        self.ptr.frame();
        self.sync();
    }
    fn run(&mut self, line: &str) {
        let mut w = line.split_whitespace();
        let Some(cmd) = w.next() else { return };
        let rest = line[line.find(cmd).unwrap() + cmd.len()..].trim().to_string();
        let a: Vec<&str> = w.collect();
        let n = |i: usize| a.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or_else(|| panic!("{line}: number missing"));
        match cmd {
            "at" => {
                self.ptr.motion_absolute(now(), (n(0) * 16.0) as u32, (n(1) * 16.0) as u32, self.size.0 * 16, self.size.1 * 16);
                self.ptr.frame();
            }
            "down" => self.button(a.first().copied(), true),
            "up" => self.button(a.first().copied(), false),
            "click" => {
                self.button(a.first().copied(), true);
                std::thread::sleep(Duration::from_millis(15));
                self.button(a.first().copied(), false);
            }
            "wheel" => {
                self.ptr.axis_source(wl_pointer::AxisSource::Wheel);
                self.ptr.axis_discrete(now(), wl_pointer::Axis::VerticalScroll, n(0) * 15.0, n(0) as i32);
                self.ptr.frame();
            }
            "finger" => {
                self.ptr.axis_source(wl_pointer::AxisSource::Finger);
                self.ptr.axis(now(), wl_pointer::Axis::HorizontalScroll, n(0));
                self.ptr.axis(now(), wl_pointer::Axis::VerticalScroll, n(1));
                self.ptr.frame();
            }
            "lift" => {
                self.ptr.axis_source(wl_pointer::AxisSource::Finger);
                self.ptr.axis_stop(now(), wl_pointer::Axis::VerticalScroll);
                self.ptr.frame();
            }
            "layout" => self.layout(&rest),
            "mods" | "group" => {
                if self.keys.is_none() {
                    self.layout("us");
                }
                if cmd == "mods" { self.mods.0 = n(0) as u32 } else { self.mods.1 = n(0) as u32 }
                self.keys.as_ref().unwrap().modifiers(self.mods.0, 0, 0, self.mods.1);
            }
            "key" => for i in 0..a.len() {
                self.key(n(i) as u32, true);
                self.key(n(i) as u32, false);
            },
            "press" => for keys in &a {
                let (mods, name) = keys.rsplit_once('+').filter(|k| !k.1.is_empty()).unwrap_or(("", keys));
                let m = mods.split('+').map(|m| match m { "shift" => 1, "ctrl" => 4, "alt" => 8, "super" => 64, _ => 0 }).sum();
                self.stroke(name, m);
            },
            "type" => for c in rest.chars() {
                match SHIFTED.iter().find(|s| s.0 == c) {
                    Some(s) => self.stroke(&s.1.to_string(), 1),
                    None => self.stroke(&c.to_lowercase().to_string(), c.is_uppercase() as u32),
                }
            },
            "hold" => {
                self.key(n(0) as u32, true);
                std::thread::sleep(Duration::from_millis(n(1) as u64));
                self.key(n(0) as u32, false);
            }
            "ime" => {
                let h = self.q.handle();
                self.ime = self.imm.as_ref().map(|m| m.get_input_method(&self.seat, &h, ()));
                self.sync();
            }
            "preedit" | "commit" | "delete" => {
                self.sync();
                let i = self.ime.as_ref().expect("ime first");
                match cmd {
                    "preedit" => i.set_preedit_string(rest.clone(), rest.len() as i32, rest.len() as i32),
                    "commit" => i.commit_string(rest),
                    _ => i.delete_surrounding_text(n(0) as u32, n(1) as u32),
                }
                i.commit(self.s.done);
            }
            "sleep" => {
                let end = now() + n(0) as u32;
                while now() < end {
                    self.sync();
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            _ => panic!("{line}: no such command"),
        }
        self.sync();
    }
}

fn main() {
    let c = Connection::connect_to_env().unwrap();
    let (g, q) = registry_queue_init::<S>(&c).unwrap();
    let h = q.handle();
    let seat: wl_seat::WlSeat = g.bind(&h, 1..=5, ()).unwrap();
    let ptr = g.bind::<Vpm, _, _>(&h, 1..=2, ()).unwrap().create_virtual_pointer(Some(&seat), &h, ());
    let size = std::env::var("DRIVE_SIZE").unwrap_or("2560x1440".into());
    let (w, ht) = size.split_once('x').unwrap();
    let mut d = Drive {
        vkm: g.bind(&h, 1..=1, ()).unwrap(), imm: g.bind(&h, 1..=1, ()).ok(), ime: None, q, s: S::default(), ptr, keys: None, seat,
        size: (w.parse().unwrap(), ht.parse().unwrap()), mods: (0, 0),
    };
    d.sync();
    // Apps have to notice first that there is a mouse.
    std::thread::sleep(Duration::from_millis(50));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        std::io::stdin().lock().lines().for_each(|l| d.run(&l.unwrap()));
    } else {
        args.iter().for_each(|l| d.run(l));
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
impl Dispatch<Im, ()> for S {
    fn event(s: &mut S, _: &Im, e: im::Event, _: &(), _: &Connection, _: &QueueHandle<S>) {
        match e {
            im::Event::Activate => println!("ime: on"),
            im::Event::Deactivate => println!("ime: off"),
            im::Event::SurroundingText { text, cursor, .. } => println!("ime: around {text:?} {cursor}"),
            im::Event::Done => s.done += 1,
            _ => {}
        }
    }
}
delegate_noop!(S: ignore wl_seat::WlSeat);
delegate_noop!(S: ignore Vkm);
delegate_noop!(S: ignore Vk);
delegate_noop!(S: ignore Imm);
delegate_noop!(S: ignore Vpm);
delegate_noop!(S: ignore Vp);
