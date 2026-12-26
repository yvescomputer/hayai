//! The screens there are. Desktops name a window's scale only once it is on one, which is after its first picture.
//! So that this one is sharp too, and is not laid out twice, the scale is guessed from the screens.

use super::{Qh, State};
use crate::app::{self, AppEvent, ScreenId};
use wayland_client::{Connection, Dispatch, Proxy, WEnum, delegate_noop, protocol::{wl_output::{self, WlOutput}, wl_registry::WlRegistry}};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1::ZxdgOutputManagerV1, zxdg_output_v1::{self as output, ZxdgOutputV1}};

pub(super) struct Screen {
    /// Its number in the desktop's list.
    pub name: u32,
    /// What people know it by.
    title: String,
    pub output: WlOutput,
    more: Option<ZxdgOutputV1>,
    /// In whole steps, for desktops that do not name one per window.
    pub scale: i32,
    size: Size,
}

/// Widths of a screen in its own pixels and in the desktop's units.
#[derive(Default)]
struct Size {
    pixels: (i32, i32),
    turned: bool,
    units: i32,
    height: i32,
    at: (i32, i32),
}

impl Size {
    fn scale(&self) -> Option<f64> {
        let w = if self.turned { self.pixels.1 } else { self.pixels.0 };
        // Scales come in steps of 1/120.
        (w > 0 && self.units > 0).then(|| (w as f64 / self.units as f64 * 120.0).round() / 120.0)
    }
}

/// Screens can be plugged in and out at any time.
impl State {
    pub(super) fn screen_added(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        let output = registry.bind::<WlOutput, _, _>(name, version.min(4), &self.qh, ());
        let more = self.g.screens.as_ref().map(|m| m.get_xdg_output(&output, &self.qh, output.clone()));
        self.screens.push(Screen { name, title: String::new(), output, more, scale: 1, size: Size::default() });
    }
    pub(super) fn screen_gone(&mut self, name: u32) {
        for s in self.screens.extract_if(.., |s| s.name == name) {
            self.windows.iter_mut().for_each(|w| w.screens.retain(|o| *o != s.output));
            s.more.inspect(|m| m.destroy());
            if s.output.version() >= 3 {
                s.output.release();
            }
        }
        self.rescale();
        self.screens_changed = true;
    }

    /// Tells the app which screens there are, once it is known where they are.
    pub(super) fn tell_screens(&mut self) {
        if !std::mem::take(&mut self.screens_changed) {
            return;
        }
        let known = |s: &Screen| s.size.pixels.0 > 0 && (s.more.is_none() || s.size.units > 0);
        if !self.screens.iter().all(known) {
            return;
        }
        let list = self.screens.iter().map(|s| {
            let (w, h) = if s.size.turned { (s.size.pixels.1, s.size.pixels.0) } else { s.size.pixels };
            let scale = s.size.scale().unwrap_or(s.scale.max(1) as f64) as f32;
            let size = if s.size.units > 0 { (s.size.units as f32, s.size.height as f32) } else { (w as f32 / scale, h as f32 / scale) };
            app::Screen { id: ScreenId(s.name), name: s.title.clone(), area: [s.size.at.0 as f32, s.size.at.1 as f32, size.0, size.1], scale }
        }).collect();
        _ = self.app.send(AppEvent::Screens(list));
    }
    /// With several screens the sharpest one: too many pixels look better than too few.
    pub(super) fn guessed_scale(&self) -> Option<f64> {
        self.screens.iter().filter_map(|s| s.size.scale()).max_by(f64::total_cmp)
    }

    /// Pixels of the largest screen each way.
    pub(super) fn largest_screen(&self) -> (u32, u32) {
        let each = self.screens.iter().map(|s| if s.size.turned { (s.size.pixels.1, s.size.pixels.0) } else { s.size.pixels });
        each.fold((0, 0), |a, s| (a.0.max(s.0 as u32), a.1.max(s.1 as u32)))
    }

    /// For desktops without wp_fractional_scale.
    pub(super) fn rescale(&mut self) {
        let screens = &self.screens;
        for w in self.windows.iter_mut().filter(|w| w.follows_screens()) {
            let s = w.screens.iter().filter_map(|o| screens.iter().find(|s| s.output == *o)).map(|s| s.scale).max();
            if let Some(s) = s {
                w.set_scale(s as f64);
            }
        }
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(s: &mut Self, o: &WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &Qh) {
        let Some(screen) = s.screens.iter_mut().find(|s| s.output == *o) else { return };
        match e {
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => {
                screen.size.pixels = (width, height);
                // The rate may be another one as well.
                s.windows.iter_mut().filter(|w| w.screens.contains(o)).for_each(|w| w.asks_refresh = true);
            }
            wl_output::Event::Geometry { transform: WEnum::Value(t), .. } => {
                use wl_output::Transform::*;
                screen.size.turned = matches!(t, _90 | _270 | Flipped90 | Flipped270);
            }
            wl_output::Event::Name { name } => screen.title = name,
            wl_output::Event::Done => {
                s.screens_changed = true;
                s.panels_back();
            }
            wl_output::Event::Scale { factor } => {
                screen.scale = factor;
                s.rescale();
            }
            _ => {}
        }
    }
}
impl Dispatch<ZxdgOutputV1, WlOutput> for State {
    fn event(s: &mut Self, _: &ZxdgOutputV1, e: output::Event, o: &WlOutput, _: &Connection, _: &Qh) {
        let Some(screen) = s.screens.iter_mut().find(|s| s.output == *o) else { return };
        match e {
            output::Event::LogicalSize { width, height } => (screen.size.units, screen.size.height) = (width, height),
            output::Event::LogicalPosition { x, y } => screen.size.at = (x, y),
            output::Event::Done => {}
            _ => return,
        }
        s.screens_changed = true;
    }
}
delegate_noop!(State: ignore ZxdgOutputManagerV1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scales_from_sizes() {
        let s = |pixels, turned, units| Size { pixels, turned, units, ..Default::default() }.scale();
        assert_eq!(s((3840, 2160), false, 2560), Some(1.5));
        assert_eq!(s((3840, 2160), true, 1728), Some(1.25));
        assert_eq!(s((3840, 2160), false, 2304), Some(200.0 / 120.0));
        assert_eq!(s((3840, 2160), false, 0), None);
    }
}
