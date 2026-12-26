//! The screens there are, how often they show something new, and how large things should be on them.

use super::*;
use crate::app::{self, ScreenId};
use x11rb::protocol::randr::{self, ConnectionExt as _};

pub(super) struct Screen {
    pub id: ScreenId,
    name: String,
    /// x, y, width and height in pixels.
    pub area: [i32; 4],
    period: Duration,
}

#[derive(Default)]
pub(super) struct Screens {
    pub all: Vec<Screen>,
    /// The window that has the desktop's settings, or 0.
    pub settings: Window,
    /// The user's cursor theme and size.
    pub cursor: (Option<String>, Option<f64>),
    /// Windows may be on another one now, or it may be another rate.
    moved: bool,
}

impl Screens {
    pub fn largest(&self) -> (u32, u32) {
        self.all.iter().fold((0, 0), |a, s| (a.0.max(s.area[2] as u32), a.1.max(s.area[3] as u32)))
    }
    pub fn fastest(&self) -> Duration {
        self.all.iter().map(|s| s.period).min().unwrap_or(Duration::from_micros(16_667))
    }
    /// The one with this point on it, or the closest.
    pub fn at(&self, (x, y): (i32, i32)) -> Option<&Screen> {
        let off = |v: i32, from: i32, len: i32| (from - v).max(v - (from + len - 1)).max(0) as i64;
        self.all.iter().min_by_key(|s| off(x, s.area[0], s.area[2]).pow(2) + off(y, s.area[1], s.area[3]).pow(2))
    }
    pub fn moved(&mut self) {
        self.moved = true;
    }
}

fn period(m: &randr::ModeInfo) -> Option<Duration> {
    let lines = m.vtotal as f64 * if m.mode_flags.contains(randr::ModeFlag::DOUBLE_SCAN) { 2.0 } else { 1.0 } / if m.mode_flags.contains(randr::ModeFlag::INTERLACE) { 2.0 } else { 1.0 };
    let hz = m.dot_clock as f64 / (m.htotal as f64 * lines);
    (20.0..2000.0).contains(&hz).then(|| Duration::from_secs_f64(1.0 / hz))
}

impl State {
    pub(super) fn screens_changed(&mut self) {
        if self.screens.all.is_empty() {
            use randr::NotifyMask as N;
            _ = self.c.randr_select_input(self.root, N::SCREEN_CHANGE | N::CRTC_CHANGE | N::OUTPUT_CHANGE | N::RESOURCE_CHANGE);
        }
        let mut all = self.monitors().unwrap_or_default();
        if all.is_empty() {
            let s = &self.c.setup().roots[self.screen];
            all.push(Screen { id: ScreenId(0), name: "screen".into(), area: [0, 0, s.width_in_pixels as i32, s.height_in_pixels as i32], period: Duration::from_micros(16_667) });
        }
        self.screens.all = all;
        self.screens.moved = true;
        // Panels of screens that are gone go with them, the others find their new place.
        self.place_panels();
        self.tell_screens();
    }

    fn monitors(&self) -> Option<Vec<Screen>> {
        _ = self.c.randr_query_version(1, 5).ok()?.reply().ok()?;
        let (monitors, all) = (self.c.randr_get_monitors(self.root, true).ok()?, self.c.randr_get_screen_resources_current(self.root).ok()?);
        let (monitors, all) = (monitors.reply().ok()?.monitors, all.reply().ok()?);
        Some(monitors.into_iter().filter(|m| m.width > 0 && m.height > 0).map(|m| {
            let mode = || {
                let output = self.c.randr_get_output_info(*m.outputs.first()?, all.config_timestamp).ok()?.reply().ok()?;
                let mode = self.c.randr_get_crtc_info(output.crtc, all.config_timestamp).ok()?.reply().ok()?.mode;
                period(all.modes.iter().find(|i| i.id == mode)?)
            };
            let name = self.c.get_atom_name(m.name).ok().and_then(|n| n.reply().ok()).map_or(String::new(), |n| String::from_utf8_lossy(&n.name).into_owned());
            Screen { id: ScreenId(m.name), name, area: [m.x as i32, m.y as i32, m.width as i32, m.height as i32], period: mode().unwrap_or(Duration::from_micros(16_667)) }
        }).collect())
    }

    pub(super) fn tell_screens(&self) {
        let s = self.scale;
        let list = self.screens.all.iter().map(|m| app::Screen { id: m.id, name: m.name.clone(), area: m.area.map(|v| (v as f64 / s) as f32), scale: s as f32 }).collect();
        _ = self.app.send(AppEvent::Screens(list));
    }

    /// Tells the driver how often each window can show something new.
    pub(super) fn follow_screens(&mut self, driver: &mut Driver) {
        if !std::mem::take(&mut self.screens.moved) {
            return;
        }
        for w in &mut self.windows {
            let middle = (w.at.0 + w.size.0 / 2, w.at.1 + w.size.1 / 2);
            if let Some(s) = self.screens.at(middle).filter(|s| w.period != s.period) {
                w.period = s.period;
                driver.set_period(w.id, s.period);
            }
        }
    }

    // ---- Settings ----

    /// Finds the program that hands out the desktop's settings.
    pub(super) fn watch_settings(&mut self) {
        let owner = || self.c.get_selection_owner(self.c.intern_atom(false, format!("_XSETTINGS_S{}", self.screen).as_bytes()).ok()?.reply().ok()?.atom).ok()?.reply().ok();
        self.screens.settings = owner().map_or(0, |o| o.owner);
        if self.screens.settings != 0 {
            let aux = xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY);
            _ = self.c.change_window_attributes(self.screens.settings, &aux);
        }
        self.rescale();
    }

    pub(super) fn rescale(&mut self) {
        let read = |w: Window, p: Atom| Some(self.c.get_property(false, w, p, AtomEnum::ANY, 0, 1 << 20).ok()?.reply().ok()?.value);
        let resources = read(self.root, AtomEnum::RESOURCE_MANAGER.into()).unwrap_or_default();
        let resources = String::from_utf8_lossy(&resources);
        let resource = |name: &str| resources.lines().rev().find_map(|l| Some(l.split_once(':')?).filter(|(k, _)| k.trim() == name).map(|v| v.1.trim().to_string()));
        let settings = Some(self.screens.settings).filter(|w| *w != 0).and_then(|w| read(w, self.a._XSETTINGS_SETTINGS)).map(|b| settings(&b)).unwrap_or_default();
        let number = |name: &str| settings.iter().find(|s| s.0 == name).and_then(|s| if let Setting::Number(n) = s.1 { Some(n as f64) } else { None });
        let text = |name: &str| settings.iter().find(|s| s.0 == name).and_then(|s| if let Setting::Text(t) = &s.1 { Some(t.clone()) } else { None });
        let own = std::env::var("HAYAI_SCALE").ok().and_then(|s| s.parse().ok());
        // GNOME mixes the size of text into the dots per inch, and that comes in separately.
        let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d == "GNOME"));
        let whole = number("Gdk/WindowScalingFactor").filter(|_| gnome);
        let dots = || resource("Xft.dpi").and_then(|s| s.parse().ok()).or(number("Xft/DPI").map(|d| d / 1024.0)).map(|d: f64| d / 96.0);
        let scale = own.or(whole).or_else(dots).map_or(1.0, |s| (s * 120.0).round() / 120.0);
        let size = resource("Xcursor.size").and_then(|s| s.parse().ok()).or(number("Gtk/CursorThemeSize")).filter(|s| *s > 0.0);
        self.screens.cursor = (resource("Xcursor.theme").or(text("Gtk/CursorThemeName")), size);
        if (0.5..=8.0).contains(&scale) && scale != self.scale {
            self.scale = scale;
            self.new_scale();
            self.tell_screens();
        }
    }
}

enum Setting {
    Number(i32),
    Text(String),
    Colour,
}

/// Reads what the settings program has written down: https://specifications.freedesktop.org/xsettings-spec
fn settings(b: &[u8]) -> Vec<(String, Setting)> {
    let little = b.first() == Some(&0);
    let short = |i: usize| b.get(i..i + 2).map(|v| if little { u16::from_le_bytes([v[0], v[1]]) } else { u16::from_be_bytes([v[0], v[1]]) } as usize);
    let long = |i: usize| b.get(i..i + 4).map(|v| [v[0], v[1], v[2], v[3]]).map(|v| if little { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) });
    let text = |i: usize, n: usize| b.get(i..i.checked_add(n)?).map(|v| String::from_utf8_lossy(v).into_owned());
    let mut out = vec![];
    let mut at = 12;
    for _ in 0..long(8).unwrap_or(0).min(10_000) {
        let mut one = || {
            let (kind, n) = (*b.get(at)?, short(at + 2)?);
            let name = text(at + 4, n)?;
            // The name is filled up to four bytes, and the number of the change follows.
            at += 4 + n.next_multiple_of(4) + 4;
            let value = match kind {
                0 => (Setting::Number(long(at)? as i32), 4),
                1 => {
                    let n = long(at)? as usize;
                    (Setting::Text(text(at + 4, n)?), 4 + n.next_multiple_of(4))
                }
                2 => (Setting::Colour, 8),
                _ => return None,
            };
            at += value.1;
            Some((name, value.0))
        };
        let Some(s) = one() else { break };
        out.push(s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(big: bool) -> Vec<u8> {
        let long = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let short = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let mut b = vec![big as u8, 0, 0, 0];
        b.extend(long(7));
        b.extend(long(3));
        let name = |kind: u8, n: &str, b: &mut Vec<u8>| {
            b.extend([kind, 0]);
            b.extend(short(n.len() as u16));
            b.extend(n.as_bytes());
            b.resize(b.len().next_multiple_of(4), 0);
            b.extend(long(1));
        };
        name(0, "Xft/DPI", &mut b);
        b.extend(long(147456));
        name(2, "Some/Colour", &mut b);
        b.extend([0; 8]);
        name(1, "Gtk/CursorThemeName", &mut b);
        b.extend(long(5));
        b.extend(b"Bibia\0\0\0");
        b
    }

    #[test]
    fn settings_of_the_desktop() {
        for big in [false, true] {
            let s = settings(&written(big));
            assert_eq!(s.len(), 3);
            assert!(matches!(&s[0], (n, Setting::Number(147456)) if n == "Xft/DPI"));
            assert!(matches!(&s[2], (n, Setting::Text(t)) if n == "Gtk/CursorThemeName" && t == "Bibia"));
        }
        // Broken in any way.
        let (mut d, whole) = (crate::testing::dice(), written(false));
        for _ in 0..crate::testing::rounds(500) {
            let mut b = whole.clone();
            for _ in 0..1 + d(4) {
                let at = d(b.len());
                b[at] = [0, 1, 0x7F, 0xFF][d(4)];
            }
            b.truncate(d(b.len() * 2));
            settings(&b);
        }
    }

    #[test]
    fn rates() {
        let m = randr::ModeInfo { dot_clock: 148_500_000, htotal: 2200, vtotal: 1125, ..Default::default() };
        assert_eq!(period(&m).unwrap().as_micros(), 16_666);
        assert_eq!(period(&randr::ModeInfo::default()), None);
    }

    #[test]
    fn the_screen_at_a_point() {
        let s = |n: u32, area| Screen { id: ScreenId(n), name: String::new(), area, period: Duration::ZERO };
        let all = Screens { all: vec![s(1, [0, 0, 100, 100]), s(2, [100, 50, 200, 100])], ..Default::default() };
        let at = |x, y| all.at((x, y)).unwrap().id.0;
        assert_eq!((at(99, 99), at(100, 60), at(-50, 20), at(900, 900)), (1, 2, 1, 2));
    }
}
