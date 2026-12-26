//! Pointer pictures from the user's cursor theme.

use super::*;
use crate::{platform::linux_cursor::{edge_cursor, picture}, scene::Cursor};
use std::collections::HashMap;
use x11rb::protocol::{render::{self, ConnectionExt as _}, xproto::ImageFormat};

#[derive(Default)]
pub(super) struct Cursors {
    /// By what they show and their size; 0 is the desktop's own.
    loaded: HashMap<(Cursor, u32), u32>,
    /// How X calls pixels with red, green, blue and alpha.
    format: Option<u32>,
}

impl State {
    pub(super) fn show_cursor(&mut self) {
        let Some(w) = self.windows.iter().find(|w| Some(w.id) == self.pointer_in) else { return };
        let (c, xid) = (self.on_edge.map_or(w.cursor, edge_cursor), w.xid);
        let cursor = self.cursor(c);
        _ = self.c.change_window_attributes(xid, &xproto::ChangeWindowAttributesAux::new().cursor(cursor));
    }

    pub(super) fn cursor(&mut self, c: Cursor) -> u32 {
        let (theme, size) = &self.screens.cursor;
        // What the desktop names is in pixels already.
        let env = std::env::var("XCURSOR_SIZE").ok().and_then(|s| s.parse::<f64>().ok());
        let size = env.or(*size).unwrap_or(24.0 * self.scale).clamp(8.0, 512.0) as u32;
        if let Some(c) = self.cursors.loaded.get(&(c, size)) {
            return *c;
        }
        let made = if c == Cursor::Hidden { self.picture_cursor(1, 1, (0, 0), &[0; 4]) } else {
            picture(c, size, theme.as_deref()).and_then(|p| self.picture_cursor(p.w, p.h, p.hot, &p.pixels))
        };
        let made = made.unwrap_or(0);
        self.cursors.loaded.insert((c, size), made);
        made
    }

    /// Makes a pointer picture from pixels: ARGB with premultiplied alpha.
    fn picture_cursor(&mut self, w: u32, h: u32, hot: (u32, u32), pixels: &[u8]) -> Option<u32> {
        let format = match self.cursors.format {
            Some(f) => f,
            None => {
                let all = self.c.render_query_pict_formats().ok()?.reply().ok()?.formats;
                let argb = |f: &&render::Pictforminfo| f.depth == 32 && f.type_ == render::PictType::DIRECT && (f.direct.alpha_shift, f.direct.red_shift, f.direct.green_shift, f.direct.blue_shift) == (24, 16, 8, 0);
                *self.cursors.format.insert(all.iter().find(argb)?.id)
            }
        };
        let id = || self.c.generate_id().ok();
        let (map, gc, pic, cursor) = (id()?, id()?, id()?, id()?);
        self.c.create_pixmap(32, map, self.root, w as u16, h as u16).ok()?;
        self.c.create_gc(gc, map, &Default::default()).ok()?;
        self.c.put_image(ImageFormat::Z_PIXMAP, map, gc, w as u16, h as u16, 0, 0, 0, 32, pixels).ok()?;
        self.c.render_create_picture(pic, map, format, &Default::default()).ok()?;
        self.c.render_create_cursor(cursor, pic, hot.0.min(w - 1) as u16, hot.1.min(h - 1) as u16).ok()?;
        _ = self.c.render_free_picture(pic);
        _ = self.c.free_gc(gc);
        _ = self.c.free_pixmap(map);
        Some(cursor)
    }
}
