//! Pictures in memory shared with the Wayland desktop.

use super::{R, fill, paint::Surface, pool::Pool};
use std::{
    ffi::c_void,
    os::fd::{AsFd, FromRawFd, OwnedFd},
    sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::ObjectId,
    delegate_noop,
    protocol::{wl_buffer::{self, WlBuffer}, wl_shm::{Format, WlShm}, wl_shm_pool::WlShmPool, wl_surface::WlSurface},
};

/// Set while the desktop may be reading a buffer.
type Busy = Arc<AtomicBool>;

struct Events;
impl Dispatch<WlBuffer, Busy> for Events {
    fn event(_: &mut Self, _: &WlBuffer, e: wl_buffer::Event, busy: &Busy, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = e {
            busy.store(false, Relaxed);
        }
    }
}
delegate_noop!(Events: ignore WlShmPool);

pub struct Shm {
    conn: Connection,
    shm: WlShm,
    /// Its own queue: the window loop reads for all of them.
    queue: EventQueue<Events>,
    /// Of windows that are gone or went over to another renderer.
    parted: Vec<Screen>,
}

/// One piece of shared memory, holding one picture.
struct Page {
    pool: WlShmPool,
    px: *mut u32,
    bytes: usize,
    buffer: Option<WlBuffer>,
    size: [i32; 2],
    opaque: bool,
    /// What is in each tile.
    hashes: Vec<u64>,
    busy: Busy,
    /// When it was last shown.
    turn: u64,
}

/// What one window shows.
pub struct Screen {
    surface: WlSurface,
    pages: Vec<Page>,
    /// The tiles the desktop has now.
    shown: Vec<u64>,
    turn: u64,
}

impl Page {
    fn busy(&self) -> bool {
        self.busy.load(Relaxed)
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        if let Some(b) = self.buffer.take() {
            b.destroy();
        }
        self.pool.destroy();
        unsafe { libc::munmap(self.px as *mut c_void, self.bytes) };
    }
}

impl Shm {
    pub fn new(conn: Connection, shm: WlShm) -> Shm {
        Shm { queue: conn.new_event_queue(), conn, shm, parted: vec![] }
    }

    pub fn screen(&self, surface: *mut c_void) -> R<Screen> {
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface as *mut _) }.map_err(|e| e.to_string())?;
        let surface = WlSurface::from_id(&self.conn, id).map_err(|e| e.to_string())?;
        Ok(Screen { surface, pages: vec![], shown: vec![], turn: 0 })
    }

    /// The desktop may still show the last picture, so it stays until something else had time to replace it.
    pub fn part(&mut self, s: Screen) {
        self.parted.push(s);
    }

    fn page(&self, pool: &Pool, needed: usize) -> R<Page> {
        let failed = |what: &str| format!("shared memory: {what}: {}", std::io::Error::last_os_error());
        // Room to grow by a bit.
        let bytes = needed.next_multiple_of(1 << 21);
        let len = i32::try_from(bytes).map_err(|_| "shared memory: a picture of more than 2 GB")?;
        unsafe {
            let fd = libc::memfd_create(c"hayai".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
            if fd < 0 {
                return Err(failed("create"));
            }
            let fd = OwnedFd::from_raw_fd(fd);
            use std::os::fd::AsRawFd;
            if libc::ftruncate(fd.as_raw_fd(), bytes as i64) != 0 {
                return Err(failed("size"));
            }
            // So the desktop need not fear that it shrinks.
            libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL);
            let px = libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if px == libc::MAP_FAILED {
                return Err(failed("map"));
            }
            libc::madvise(px, bytes, libc::MADV_HUGEPAGE);
            fill(pool, px as *mut u32, needed);
            let pool = self.shm.create_pool(fd.as_fd(), len, &self.queue.handle(), ());
            Ok(Page { pool, px: px as *mut u32, bytes, buffer: None, size: [0; 2], opaque: true, hashes: vec![], busy: Busy::default(), turn: 0 })
        }
    }

    /// Makes memory for the first picture.
    pub fn ready(&self, pool: &Pool, s: &mut Screen, bytes: usize) -> R<()> {
        s.pages.push(self.page(pool, bytes)?);
        Ok(())
    }

    /// Finds a picture the desktop is not reading, and what is in it.
    pub fn start(&mut self, pool: &Pool, s: &mut Screen, size: [i32; 2], opaque: bool) -> R<(usize, Surface)> {
        self.parted.clear();
        _ = self.queue.dispatch_pending(&mut Events);
        let bytes = size[0] as usize * size[1] as usize * 4;
        // While a window changes size, what is too small only takes up space.
        s.pages.retain(|p| p.busy() || p.bytes >= bytes && p.bytes / 4 <= bytes.max(1 << 20));
        let free = (0..s.pages.len()).filter(|i| !s.pages[*i].busy()).max_by_key(|i| s.pages[*i].turn);
        let i = match free {
            Some(i) => i,
            None => {
                if s.pages.len() == 4 {
                    // A desktop that keeps four of them is stuck, and need not be able to read all of them.
                    let oldest = (0..4).min_by_key(|i| s.pages[*i].turn).unwrap();
                    s.pages.swap_remove(oldest);
                }
                s.pages.push(self.page(pool, bytes)?);
                s.pages.len() - 1
            }
        };
        let p = &mut s.pages[i];
        if p.buffer.is_none() || (p.size, p.opaque) != (size, opaque) {
            if let Some(b) = p.buffer.take() {
                b.destroy();
                p.busy = Busy::default();
            }
            let format = if opaque { Format::Xrgb8888 } else { Format::Argb8888 };
            p.buffer = Some(p.pool.create_buffer(0, size[0], size[1], size[0] * 4, format, &self.queue.handle(), p.busy.clone()));
            (p.size, p.opaque) = (size, opaque);
            p.hashes.clear();
        }
        Ok((i, Surface { px: p.px, stride: size[0] as usize, x: 0, y: 0 }))
    }
}

impl Screen {
    pub fn hashes(&self, page: usize) -> &[u64] {
        &self.pages[page].hashes
    }

    /// Hands the picture to the desktop, which gets told which tiles are new.
    pub fn show(&mut self, page: usize, hashes: &[u64], tile: [i32; 2], before: &mut dyn FnMut()) {
        let p = &mut self.pages[page];
        p.hashes.clear();
        p.hashes.extend_from_slice(hashes);
        before();
        self.turn += 1;
        let across = (p.size[0] + tile[0] - 1) / tile[0];
        let rows = hashes.len() as i32 / across;
        let same = self.shown.len() == hashes.len();
        self.surface.attach(p.buffer.as_ref(), 0, 0);
        p.busy.store(true, Relaxed);
        p.turn = self.turn;
        for y in 0..rows {
            let changed = |x: i32| x < across && (!same || self.shown[(y * across + x) as usize] != hashes[(y * across + x) as usize]);
            let mut x = 0;
            while x < across {
                let from = x;
                while changed(x) {
                    x += 1;
                }
                if x > from {
                    self.surface.damage_buffer(from * tile[0], y * tile[1], (x - from) * tile[0], tile[1]);
                }
                x += 1;
            }
        }
        self.surface.commit();
        self.shown.clear();
        self.shown.extend_from_slice(hashes);
    }

    /// Everything counts as new after a change of size.
    pub fn resized(&mut self) {
        self.shown.clear();
    }
}
