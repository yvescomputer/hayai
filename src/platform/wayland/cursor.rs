//! Pointer pictures. The desktop draws them where it can (cursor-shape); elsewhere they come from the cursor theme.

use super::{Qh, State};
use crate::{platform::linux_cursor::{Picture, edge_cursor, picture}, scene::Cursor};
use std::{
    collections::HashMap,
    os::fd::{AsFd, FromRawFd, OwnedFd},
};
use wayland_client::{Connection, Dispatch, delegate_noop, protocol::{wl_buffer, wl_shm, wl_shm_pool, wl_surface}};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{wp_cursor_shape_device_v1::{self as shape_device, Shape}, wp_cursor_shape_manager_v1 as shape_manager},
    viewporter::client::wp_viewport,
};

/// The shape for desktops that draw it.
fn shape(c: Cursor) -> Shape {
    match c {
        Cursor::Arrow | Cursor::Hidden => Shape::Default,
        Cursor::Hand => Shape::Pointer,
        Cursor::Text => Shape::Text,
        Cursor::Grab => Shape::Grab,
        Cursor::Grabbing => Shape::Grabbing,
        Cursor::ResizeH => Shape::EwResize,
        Cursor::ResizeV => Shape::NsResize,
        Cursor::ResizeNwse => Shape::NwseResize,
        Cursor::ResizeNesw => Shape::NeswResize,
        Cursor::Crosshair => Shape::Crosshair,
        Cursor::NotAllowed => Shape::NotAllowed,
        Cursor::Move => Shape::Move,
        Cursor::Wait => Shape::Wait,
        Cursor::Progress => Shape::Progress,
        Cursor::Help => Shape::Help,
        Cursor::Copy => Shape::Copy,
        Cursor::ZoomIn => Shape::ZoomIn,
        Cursor::ZoomOut => Shape::ZoomOut,
    }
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
            s.set_shape(self.pointer_serial, shape(c));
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
            let p = picture(c, px, None)?;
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
