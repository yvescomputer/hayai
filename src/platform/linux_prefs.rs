//! The desktop's preferences: from the settings portal, and on Omarchy from the current theme's colours.

use super::linux_dbus::{V, session};
use crate::{base::rgb, system::{Prefs, Theme}};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

const LOOK: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";

/// The theme is one small file, so it is there before the first frame. The portal may have to be started first,
/// so that part follows from another thread.
pub(crate) fn preferences(report: fn(Prefs)) -> Prefs {
    let dir = omarchy();
    let mut now = Prefs::default();
    put_theme(&mut now, dir.as_deref().and_then(read_theme));
    let first = now.clone();
    _ = std::thread::Builder::new().name("preferences".into()).stack_size(256 << 10).spawn(move || {
        let state = Arc::new(Mutex::new(State { portal: Prefs { theme: None, ..first.clone() }, theme: first.theme.clone(), told: first, report }));
        {
            let mut s = state.lock().unwrap();
            s.portal.corners = corners();
            s.tell();
        }
        let files = dir.map(|d| (Watch::new(&d), d));
        if let Err(e) = follow_portal(&state) {
            if std::env::var_os("HAYAI_TRACE").is_some() {
                eprintln!("hayai: preferences: {e}");
            }
        }
        if let Some((Some(mut w), dir)) = files {
            while w.wait() {
                // A theme change touches many files; look once they have settled.
                std::thread::sleep(Duration::from_millis(30));
                let theme = read_theme(&dir);
                let mut s = state.lock().unwrap();
                s.portal.corners = corners();
                if theme.is_some() {
                    s.theme = theme;
                    s.tell();
                }
            }
        }
    });
    now
}

struct State {
    portal: Prefs,
    theme: Option<Arc<Theme>>,
    told: Prefs,
    report: fn(Prefs),
}
impl State {
    fn tell(&mut self) {
        let mut p = self.portal.clone();
        put_theme(&mut p, self.theme.clone());
        if p != self.told {
            self.told = p.clone();
            (self.report)(p);
        }
    }
}

/// A theme says more than the settings do: they only know dark or light.
fn put_theme(p: &mut Prefs, t: Option<Arc<Theme>>) {
    if let Some(t) = &t {
        p.dark = t.dark;
        p.accent = t.get("accent").or(p.accent);
    }
    p.theme = t;
}

// ---- Settings portal ----

fn follow_portal(state: &Arc<Mutex<State>>) -> Result<(), String> {
    let bus = session()?;
    let s = state.clone();
    bus.listen(&format!("interface='{SETTINGS}',member='SettingChanged'"), move |m| {
        if let [space, key, value] = &m.body[..] {
            if m.interface == SETTINGS {
                let mut s = s.lock().unwrap();
                apply(&mut s.portal, space.str().unwrap_or_default(), key.str().unwrap_or_default(), value);
                s.tell();
            }
        }
        true
    })?;
    let all = bus.call(PORTAL, "/org/freedesktop/portal/desktop", SETTINGS, "ReadAll", vec![V::strings([LOOK, GNOME])])?;
    let mut s = state.lock().unwrap();
    // The general settings go last: they are what the user meant for all apps.
    for space in [GNOME, LOOK] {
        for e in all.first().and_then(|a| a.get(space)).map_or(&[][..], V::items) {
            if let V::Entry(e) = e {
                apply(&mut s.portal, space, e.0.str().unwrap_or_default(), &e.1);
            }
        }
    }
    s.tell();
    Ok(())
}

fn apply(p: &mut Prefs, space: &str, key: &str, v: &V) {
    let on = v.num().is_some_and(|n| n != 0.0);
    match (space, key) {
        (LOOK, "color-scheme") => p.dark = v.num() == Some(1.0),
        (LOOK, "contrast") => p.high_contrast = on,
        (LOOK, "reduced-motion") => p.reduced_motion = on,
        (LOOK, "accent-color") => {
            let c: Vec<f64> = v.items().iter().filter_map(V::num).collect();
            // Values outside of 0 to 1 mean that there is none.
            p.accent = match c[..] {
                [r, g, b] if c.iter().all(|v| (0.0..=1.0).contains(v)) => {
                    let [r, g, b] = [r, g, b].map(|v| (v * 255.0).round() as u32);
                    Some(rgb(r << 16 | g << 8 | b))
                }
                _ => None,
            };
        }
        (GNOME, "enable-animations") => p.reduced_motion = !on,
        (GNOME, "text-scaling-factor") => p.text_scale = v.num().map_or(1.0, |v| v.clamp(0.5, 4.0) as f32),
        _ => {}
    }
}

// ---- Omarchy ----

fn omarchy() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME")?).join(".local/state/omarchy/current");
    dir.is_dir().then_some(dir)
}

/// How round Hyprland makes windows, which Omarchy's own surfaces follow.
fn corners() -> Option<f32> {
    use std::io::{Read, Write};
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?);
    let mut s = std::os::unix::net::UnixStream::connect(dir.join(".socket.sock")).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    s.write_all(b"getoption decoration:rounding").ok()?;
    let mut answer = String::new();
    s.read_to_string(&mut answer).ok()?;
    answer.lines().find_map(|l| l.strip_prefix("int:"))?.trim().parse().ok()
}

fn read_theme(dir: &std::path::Path) -> Option<Arc<Theme>> {
    let mut t = Theme::read(&std::fs::read_to_string(dir.join("theme/colors.toml")).ok()?)?;
    // The shell's sizes and surfaces, and after them the user's own.
    for file in [Some(dir.join("theme/shell.toml")), own().map(|d| d.join("shell.toml"))].into_iter().flatten() {
        if let Ok(s) = std::fs::read_to_string(file) {
            t = t.with_shell(&s);
        }
    }
    Some(Arc::new(t))
}

/// The user's settings for Omarchy.
fn own() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/omarchy"))
}

/// Sleeps until files change in the folder or in the theme inside it. The theme's folder is replaced as a whole
/// when the theme changes, so both have to be watched. The user's own file is watched with them.
struct Watch {
    fd: i32,
    dir: PathBuf,
}
impl Watch {
    fn new(dir: &std::path::Path) -> Option<Watch> {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        let w = Watch { fd, dir: dir.into() };
        (fd >= 0 && w.add()).then_some(w)
    }
    fn add(&self) -> bool {
        let add = |p: PathBuf| {
            let p = std::ffi::CString::new(p.into_os_string().into_encoded_bytes()).unwrap();
            unsafe { libc::inotify_add_watch(self.fd, p.as_ptr(), libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE) >= 0 }
        };
        add(self.dir.join("theme"));
        own().map(add);
        add(self.dir.clone())
    }
    fn wait(&mut self) -> bool {
        let mut b = [0u8; 4096];
        let n = unsafe { libc::read(self.fd, b.as_mut_ptr().cast(), b.len()) };
        n > 0 && self.add()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_read() {
        let t = Theme::read("# Name\nmode = \"light\"\naccent = \"#c4a1ff\" # comment\nborder = \"rgba(b895ffee)\"\nbackground = \"#19142a\"\n").unwrap();
        assert_eq!((t.dark, t.get("accent"), t.get("border")), (false, Some(rgb(0xC4A1FF)), None));
        assert!(Theme::read("background = \"#101010\"").unwrap().dark);
        assert!(!Theme::read("background = \"#F0F0F0\"").unwrap().dark);
        assert!(Theme::read("nothing here").is_none());
    }

    #[test]
    fn settings_of_the_shell_are_read() {
        let t = Theme::read("background = \"#101010\"").unwrap();
        let t = t.with_shell("[a]\nx = 1 # one\n# y = 2\nline = \"rgba(b895ffee) 45deg\" # two\nround = \"a.round\"\n[b]\nx = 'a.line'\nnone = \"\"\n").with_shell("[a]\nx = 3\n");
        let v = |k| t.setting(k);
        assert_eq!((v("a.x"), v("a.y"), v("b.x"), v("a.round")), (Some("3"), None, Some("rgba(b895ffee) 45deg"), Some("a.round")));
        assert_eq!((v("b.none"), v("x")), (None, None));
    }

    #[test]
    fn settings_are_understood() {
        let mut p = Prefs::default();
        apply(&mut p, GNOME, "enable-animations", &V::Bool(false));
        apply(&mut p, GNOME, "text-scaling-factor", &V::F64(1.25));
        apply(&mut p, LOOK, "color-scheme", &V::Var(Box::new(V::U32(2))));
        apply(&mut p, LOOK, "accent-color", &V::Struct(vec![V::F64(1.0), V::F64(0.0), V::F64(0.5)]));
        assert_eq!((p.reduced_motion, p.text_scale, p.dark, p.accent), (true, 1.25, false, Some(rgb(0xFF0080))));
        apply(&mut p, LOOK, "accent-color", &V::Struct(vec![V::F64(-1.0), V::F64(-1.0), V::F64(-1.0)]));
        assert_eq!(p.accent, None);
    }
}
