//! Pointer pictures. The desktop draws them where it can (cursor-shape); elsewhere they come from the cursor theme.

use super::{Qh, State};
use crate::scene::Cursor;
use std::{
    collections::HashMap,
    os::fd::{AsFd, FromRawFd, OwnedFd},
    path::PathBuf,
};
use wayland_client::{Connection, Dispatch, delegate_noop, protocol::{wl_buffer, wl_shm, wl_shm_pool, wl_surface}};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{wp_cursor_shape_device_v1::{self as shape_device, Shape}, wp_cursor_shape_manager_v1 as shape_manager},
    viewporter::client::wp_viewport,
};

/// The shape for desktops that draw it, and names in cursor themes, new and old.
fn names(c: Cursor) -> (Shape, [&'static str; 2]) {
    match c {
        Cursor::Arrow | Cursor::Hidden => (Shape::Default, ["default", "left_ptr"]),
        Cursor::Hand => (Shape::Pointer, ["pointer", "hand2"]),
        Cursor::Text => (Shape::Text, ["text", "xterm"]),
        Cursor::Grab => (Shape::Grab, ["grab", "openhand"]),
        Cursor::Grabbing => (Shape::Grabbing, ["grabbing", "closedhand"]),
        Cursor::ResizeH => (Shape::EwResize, ["ew-resize", "sb_h_double_arrow"]),
        Cursor::ResizeV => (Shape::NsResize, ["ns-resize", "sb_v_double_arrow"]),
        Cursor::ResizeNwse => (Shape::NwseResize, ["nwse-resize", "bottom_right_corner"]),
        Cursor::ResizeNesw => (Shape::NeswResize, ["nesw-resize", "bottom_left_corner"]),
        Cursor::Crosshair => (Shape::Crosshair, ["crosshair", "cross"]),
        Cursor::NotAllowed => (Shape::NotAllowed, ["not-allowed", "crossed_circle"]),
        Cursor::Move => (Shape::Move, ["move", "fleur"]),
        Cursor::Wait => (Shape::Wait, ["wait", "watch"]),
        Cursor::Progress => (Shape::Progress, ["progress", "left_ptr_watch"]),
        Cursor::Help => (Shape::Help, ["help", "question_arrow"]),
        Cursor::Copy => (Shape::Copy, ["copy", "dnd-copy"]),
        Cursor::ZoomIn => (Shape::ZoomIn, ["zoom-in", "zoom_in"]),
        Cursor::ZoomOut => (Shape::ZoomOut, ["zoom-out", "zoom_out"]),
    }
}

/// A picture from a cursor theme: ARGB with premultiplied alpha.
struct Picture {
    w: u32,
    h: u32,
    hot: (u32, u32),
    pixels: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Cursors {
    surface: Option<(wl_surface::WlSurface, Option<wp_viewport::WpViewport>)>,
    loaded: HashMap<(Cursor, u32), Option<(wl_buffer::WlBuffer, Picture)>>,
}

impl State {
    pub(super) fn show_cursor(&mut self) {
        let Some(w) = self.windows.iter().find(|w| Some(w.id) == self.pointer_in) else { return };
        let (c, scale) = (self.on_edge.map_or(w.cursor, edge_cursor), w.scale);
        let Some(p) = &self.pointer else { return };
        if c == Cursor::Hidden {
            p.set_cursor(self.pointer_serial, None, 0, 0);
        } else if let Some(s) = &self.shape {
            s.set_shape(self.pointer_serial, names(c).0);
        } else {
            self.theme_cursor(c, scale);
        }
    }

    fn theme_cursor(&mut self, c: Cursor, scale: f64) {
        let (Some(shm), Some(p)) = (&self.g.shm, &self.pointer) else { return };
        let size = std::env::var("XCURSOR_SIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(24.0);
        // Without a viewport the picture is shown pixel for pixel, so it has to be the right size already.
        let scale = if self.g.viewporter.is_some() { scale } else { 1.0 };
        let px = (size * scale).round() as u32;
        let found = self.cursors.loaded.entry((c, px)).or_insert_with(|| {
            let p = names(c).1.iter().find_map(|n| load(n, px)).or_else(|| load("left_ptr", px))?;
            Some((buffer(shm, &self.qh, p.w, p.h, &p.pixels, false)?, p))
        });
        let Some((buffer, pic)) = found else { return };
        let (surface, view) = self.cursors.surface.get_or_insert_with(|| {
            let s = self.g.compositor.create_surface(&self.qh, ());
            let v = self.g.viewporter.as_ref().map(|v| v.get_viewport(&s, &self.qh, ()));
            (s, v)
        });
        let logical = |v: u32| (v as f64 / scale).round() as i32;
        if let Some(v) = view {
            v.set_destination(logical(pic.w).max(1), logical(pic.h).max(1));
        }
        surface.attach(Some(buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        p.set_cursor(self.pointer_serial, Some(surface), logical(pic.hot.0), logical(pic.hot.1));
    }
}

pub(super) fn edge_cursor(e: crate::scene::Edge) -> Cursor {
    use crate::scene::Edge::*;
    match e {
        Top | Bottom => Cursor::ResizeV,
        Left | Right => Cursor::ResizeH,
        TopLeft | BottomRight => Cursor::ResizeNwse,
        TopRight | BottomLeft => Cursor::ResizeNesw,
    }
}

/// Pixels the desktop can read: ARGB with premultiplied alpha. With `once` they are freed as soon as it has read them.
pub(super) fn buffer(shm: &wl_shm::WlShm, qh: &Qh, w: u32, h: u32, pixels: &[u8], once: bool) -> Option<wl_buffer::WlBuffer> {
    // An empty one would be a mistake the desktop ends the app for.
    if pixels.is_empty() || pixels.len() != w as usize * h as usize * 4 {
        return None;
    }
    let fd = unsafe { libc::memfd_create(c"hayai".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let mut f = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    std::io::Write::write_all(&mut f, pixels).ok()?;
    let pool = shm.create_pool(f.as_fd(), pixels.len() as i32, qh, ());
    let b = pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, wl_shm::Format::Argb8888, qh, once);
    pool.destroy();
    Some(b)
}

// ---- Cursor themes ----

/// Looks through the user's theme, the themes it builds on, and the usual ones.
fn load(name: &str, px: u32) -> Option<Picture> {
    let env = |v: &str| std::env::var(v).ok().filter(|v| !v.is_empty());
    let home = env("HOME").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = vec![env("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")).into(), format!("{home}/.icons").into()];
    dirs[0].push("icons");
    dirs.extend(env("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into()).split(':').map(|d| PathBuf::from(d).join("icons")));
    let mut themes: Vec<String> = env("XCURSOR_THEME").into_iter().chain(["default", "Adwaita", "breeze_cursors"].map(String::from)).collect();
    let mut i = 0;
    while i < themes.len() && i < 32 {
        let theme = themes[i].clone();
        for d in &dirs {
            if let Some(p) = std::fs::read(d.join(&theme).join("cursors").join(name)).ok().and_then(|b| parse(&b, px)) {
                return Some(p);
            }
            let index = std::fs::read_to_string(d.join(&theme).join("index.theme")).unwrap_or_default();
            let parents = index.lines().filter_map(|l| l.strip_prefix("Inherits")).flat_map(|l| l.trim_start_matches([' ', '=']).split([',', ';'])).map(str::trim);
            for (n, parent) in parents.enumerate() {
                if !themes.iter().any(|t| t == parent) {
                    themes.insert((i + 1 + n).min(themes.len()), parent.into());
                }
            }
        }
        i += 1;
    }
    None
}

/// Reads the first frame in the size closest to `px` out of an Xcursor file.
fn parse(b: &[u8], px: u32) -> Option<Picture> {
    let n = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if b.get(..4)? != b"Xcur" {
        return None;
    }
    let (start, count) = (n(4)? as usize, n(12)?.min(4096) as usize);
    let mut best: Option<(u32, usize)> = None;
    for i in 0..count {
        let e = start + i * 12;
        let (kind, size, at) = (n(e)?, n(e + 4)?, n(e + 8)? as usize);
        if kind == 0xFFFD_0002 && best.is_none_or(|(s, _)| size.abs_diff(px) < s.abs_diff(px)) {
            best = Some((size, at));
        }
    }
    let at = best?.1;
    let (w, h) = (n(at + 16)?, n(at + 20)?);
    if w > 1024 || h > 1024 {
        return None;
    }
    let pixels = b.get(at + 36..at + 36 + (w * h * 4) as usize)?.to_vec();
    Some(Picture { w, h, hot: (n(at + 24)?.min(w), n(at + 28)?.min(h)), pixels })
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &Qh) {}
}
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
impl Dispatch<wl_buffer::WlBuffer, bool> for State {
    fn event(_: &mut Self, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, once: &bool, _: &Connection, _: &Qh) {
        if let (wl_buffer::Event::Release, true) = (e, once) {
            b.destroy();
        }
    }
}
delegate_noop!(State: ignore shape_manager::WpCursorShapeManagerV1);
delegate_noop!(State: ignore shape_device::WpCursorShapeDeviceV1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_files() {
        // Two sizes, 2x2 and 1x1 pixels.
        let word = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let mut f = b"Xcur".to_vec();
        f.extend(word(&[16, 0x10000, 2, 0xFFFD0002, 48, 40, 0xFFFD0002, 24, 92]));
        f.extend(word(&[36, 0xFFFD0002, 48, 1, 2, 2, 1, 0, 50, 1, 2, 3, 4]));
        f.extend(word(&[36, 0xFFFD0002, 24, 1, 1, 1, 0, 0, 50, 9]));
        let p = parse(&f, 40).unwrap();
        assert_eq!((p.w, p.h, p.hot, p.pixels.len()), (2, 2, (1, 0), 16));
        assert_eq!(parse(&f, 10).unwrap().pixels, [9, 0, 0, 0]);
        assert!(parse(&f[..90], 40).is_none());
        // Broken in any way.
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let mut f = f.clone();
            for _ in 0..1 + d(4) {
                let at = d(f.len());
                f[at] = [0, 1, 12, 0x7F, 0xFF][d(5)];
            }
            f.truncate(d(f.len() * 2));
            if let Some(p) = parse(&f, d(100) as u32) {
                assert_eq!(p.pixels.len(), p.w as usize * p.h as usize * 4);
                assert!(p.hot.0 <= p.w && p.hot.1 <= p.h);
            }
        }
    }
}
