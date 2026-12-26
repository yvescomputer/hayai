//! Shows a software picture in a window on X11: through memory shared with the server, or sent to it where that is
//! not possible, such as over a network.

use super::R;
use std::{ffi::c_void, os::fd::{AsRawFd, FromRawFd, OwnedFd}, sync::{Arc, Mutex}};
use x11rb::{
    connection::RequestConnection,
    cookie::Cookie,
    protocol::{shm::ConnectionExt as _, xproto::{ConnectionExt as _, CreateGCAux, GetInputFocusReply, ImageFormat}},
    connection::Connection,
    xcb_ffi::XCBConnection,
};

/// The server forgot what these windows look like.
static LOST: Mutex<Vec<u32>> = Mutex::new(vec![]);

pub fn lost(window: u32) {
    let mut all = LOST.lock().unwrap();
    if !all.contains(&window) {
        all.push(window);
    }
}

pub struct Server {
    conn: Arc<XCBConnection>,
    shares: bool,
}

/// Memory for one window. The server reads it some time after it was told to.
pub struct Picture {
    conn: Arc<XCBConnection>,
    window: u32,
    gc: u32,
    depth: u8,
    size: [i32; 2],
    memory: Memory,
}

enum Memory {
    Shared { px: *mut u32, bytes: usize, segment: u32, read: bool },
    Own(Vec<u32>),
}

fn failed(e: impl std::fmt::Display) -> String {
    format!("a picture for the X server: {e}")
}

impl Memory {
    fn new(conn: &XCBConnection, shares: bool, size: [i32; 2]) -> Memory {
        let n = size[0] as usize * size[1] as usize;
        shares.then(|| Memory::shared(conn, n * 4)).flatten().unwrap_or_else(|| Memory::Own(vec![0; n]))
    }
    fn shared(conn: &XCBConnection, bytes: usize) -> Option<Memory> {
        unsafe {
            let fd = libc::memfd_create(c"hayai".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return None;
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if libc::ftruncate(fd.as_raw_fd(), bytes as i64) != 0 {
                return None;
            }
            let px = libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if px == libc::MAP_FAILED {
                return None;
            }
            // Asked, not assumed: a server on another machine says no.
            let segment = conn.generate_id().ok()?;
            if !conn.shm_attach_fd(segment, fd, true).ok().is_some_and(|c| c.check().is_ok()) {
                libc::munmap(px, bytes);
                return None;
            }
            Some(Memory::Shared { px: px as *mut u32, bytes, segment, read: true })
        }
    }
    fn free(&mut self, conn: &XCBConnection) {
        if let Memory::Shared { px, bytes, segment, .. } = self {
            _ = conn.shm_detach(*segment);
            unsafe { libc::munmap(*px as *mut c_void, *bytes) };
        }
        *self = Memory::Own(vec![]);
    }
}

impl Server {
    pub fn new(conn: Arc<XCBConnection>) -> Server {
        // Memory without a name came with version 1.2.
        let shares = conn.shm_query_version().ok().and_then(|r| r.reply().ok()).is_some_and(|v| (v.major_version, v.minor_version) >= (1, 2));
        Server { conn, shares }
    }
    pub fn picture(&self, window: u32, clear: bool, w: i32, h: i32) -> R<Picture> {
        let gc = self.conn.generate_id().map_err(failed)?;
        self.conn.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0)).map_err(failed)?;
        let size = [w.max(1), h.max(1)];
        lost(window);
        Ok(Picture { memory: Memory::new(&self.conn, self.shares, size), conn: self.conn.clone(), window, gc, depth: if clear { 32 } else { 24 }, size })
    }
}

impl Picture {
    pub fn resize(&mut self, w: i32, h: i32) -> R<()> {
        self.size = [w.max(1), h.max(1)];
        let shares = matches!(self.memory, Memory::Shared { .. });
        self.wait()?;
        self.memory.free(&self.conn);
        self.memory = Memory::new(&self.conn, shares, self.size);
        lost(self.window);
        Ok(())
    }

    /// The server has read everything once it answers something asked later.
    fn wait(&mut self) -> R<()> {
        if let Memory::Shared { read, .. } = &mut self.memory && !std::mem::replace(read, true) {
            let asked: Cookie<_, GetInputFocusReply> = self.conn.get_input_focus().map_err(failed)?;
            asked.reply().map_err(failed)?;
        }
        Ok(())
    }

    /// Where the next picture is drawn, on top of the last one.
    pub fn start(&mut self) -> R<*mut u32> {
        self.wait()?;
        Ok(match &mut self.memory {
            Memory::Shared { px, .. } => *px,
            Memory::Own(v) => v.as_mut_ptr(),
        })
    }

    /// Whether all of it has to be shown again.
    pub fn was_lost(&self) -> bool {
        let mut all = LOST.lock().unwrap();
        let before = all.len();
        all.retain(|w| *w != self.window);
        all.len() < before
    }

    /// Shows an area (x0 y0 x1 y1) in the window.
    pub fn show(&mut self, [x0, y0, x1, y1]: [i32; 4]) -> R<()> {
        let [w, h] = self.size;
        let (x1, y1) = (x1.min(w), y1.min(h));
        if x1 <= x0 || y1 <= y0 {
            return Ok(());
        }
        match &mut self.memory {
            Memory::Shared { segment, read, .. } => {
                *read = false;
                let (sw, sh) = ((x1 - x0) as u16, (y1 - y0) as u16);
                self.conn.shm_put_image(self.window, self.gc, w as u16, h as u16, x0 as u16, y0 as u16, sw, sh, x0 as i16, y0 as i16, self.depth, ImageFormat::Z_PIXMAP.into(), false, *segment, 0).map_err(failed)?;
            }
            Memory::Own(px) => {
                // Whole rows, as many at a time as fit into a message.
                let most = ((self.conn.maximum_request_bytes() - 64) / (w as usize * 4)).max(1);
                for (i, rows) in px[(y0 * w) as usize..(y1 * w) as usize].chunks(most * w as usize).enumerate() {
                    let y = y0 + (i * most) as i32;
                    let n = (rows.len() / w as usize) as u16;
                    self.conn.put_image(ImageFormat::Z_PIXMAP, self.window, self.gc, w as u16, n, 0, y as i16, 0, self.depth, bytemuck::cast_slice(rows)).map_err(failed)?;
                }
            }
        }
        Ok(())
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        _ = self.conn.free_gc(self.gc);
        self.memory.free(&self.conn);
        self.was_lost();
    }
}
