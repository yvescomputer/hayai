//! Tells when files change. On Linux the kernel says so; elsewhere their times are compared.

use std::{collections::HashSet, path::PathBuf, sync::{Arc, Mutex, mpsc::Sender}};

pub struct Watch {
    #[cfg(target_os = "linux")]
    fd: i32,
    #[cfg(target_os = "linux")]
    dirs: Arc<Mutex<Vec<(i32, PathBuf)>>>,
    files: Arc<Mutex<HashSet<PathBuf>>>,
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn inotify_init1(flags: i32) -> i32;
    fn inotify_add_watch(fd: i32, path: *const std::ffi::c_char, mask: u32) -> i32;
    fn read(fd: i32, buf: *mut std::ffi::c_void, n: usize) -> isize;
    fn poll(fds: *mut Poll, n: std::ffi::c_ulong, ms: i32) -> i32;
}
#[cfg(target_os = "linux")]
#[repr(C)]
struct Poll {
    fd: i32,
    /// 1: something to read.
    events: i16,
    got: i16,
}
#[cfg(target_os = "linux")]
fn watch_dir(fd: i32, dir: &std::path::Path) -> Option<i32> {
    // Finished writing, or moved into place: how editors save.
    const MASK: u32 = 0x8 | 0x80;
    let c = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()).ok()?;
    Some(unsafe { inotify_add_watch(fd, c.as_ptr(), MASK) }).filter(|wd| *wd >= 0)
}

#[cfg(target_os = "linux")]
impl Watch {
    pub fn new<T: Send + 'static>(out: Sender<T>, wrap: fn(PathBuf) -> T) -> Result<Watch, String> {
        const CLOEXEC: i32 = 0o2000000;
        let fd = unsafe { inotify_init1(CLOEXEC) };
        if fd < 0 {
            return Err(format!("cannot watch files: {}", std::io::Error::last_os_error()));
        }
        let w = Watch { fd, dirs: Default::default(), files: Default::default() };
        let (dirs, files) = (w.dirs.clone(), w.files.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 16384];
            // Folders that are gone, perhaps to come back: a switch between branches does that.
            let mut lost: Vec<PathBuf> = vec![];
            loop {
                while !lost.is_empty() && unsafe { poll(&mut Poll { fd, events: 1, got: 0 }, 1, 100) } == 0 {
                    for (wd, dir) in lost.extract_if(.., |d| d.exists()).filter_map(|d| Some((watch_dir(fd, &d)?, d))).collect::<Vec<_>>() {
                        for f in files.lock().unwrap().iter().filter(|f| f.parent() == Some(&dir) && f.exists()) {
                            _ = out.send(wrap(f.clone()));
                        }
                        dirs.lock().unwrap().push((wd, dir));
                    }
                }
                let n = unsafe { read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    return;
                }
                let mut at = 0;
                // struct inotify_event: wd, mask, cookie, len, then the name.
                while at + 16 <= n as usize {
                    let int = |i: usize| u32::from_ne_bytes(buf[at + i..at + i + 4].try_into().unwrap());
                    let (wd, mask, len) = (int(0) as i32, int(4), int(12) as usize);
                    let name = &buf[at + 16..at + 16 + len];
                    let name = String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(len)]).into_owned();
                    at += 16 + len;
                    if mask & 0x8000 != 0 {
                        lost.extend(dirs.lock().unwrap().extract_if(.., |d| d.0 == wd).map(|d| d.1));
                    }
                    let dir = dirs.lock().unwrap().iter().find(|d| d.0 == wd).map(|d| d.1.clone());
                    if let Some(p) = dir.map(|d| d.join(name)).filter(|p| files.lock().unwrap().contains(p)) {
                        if out.send(wrap(p)).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Ok(w)
    }
    /// Replaces the list of files to watch.
    pub fn set(&self, files: HashSet<PathBuf>) {
        let mut dirs = self.dirs.lock().unwrap();
        for d in files.iter().filter_map(|f| f.parent()) {
            if dirs.iter().any(|k| k.1 == d) {
                continue;
            }
            dirs.extend(watch_dir(self.fd, d).map(|wd| (wd, d.into())));
        }
        *self.files.lock().unwrap() = files;
    }
}

#[cfg(not(target_os = "linux"))]
impl Watch {
    pub fn new<T: Send + 'static>(out: Sender<T>, wrap: fn(PathBuf) -> T) -> Result<Watch, String> {
        let w = Watch { files: Default::default() };
        let files = w.files.clone();
        std::thread::spawn(move || {
            let mut seen = std::collections::HashMap::new();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(60));
                let now: Vec<PathBuf> = files.lock().unwrap().iter().cloned().collect();
                for f in now {
                    let Ok(t) = std::fs::metadata(&f).and_then(|m| m.modified()) else { continue };
                    if seen.insert(f.clone(), t).is_some_and(|old| old != t) && out.send(wrap(f)).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(w)
    }
    pub fn set(&self, files: HashSet<PathBuf>) {
        *self.files.lock().unwrap() = files;
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn hears_of_saves_also_after_the_folder_was_away() {
        let dir = std::env::temp_dir().join(format!("hayai-watch-{}", std::process::id()));
        let file = dir.join("src/a.rs");
        let make = || { fs::create_dir_all(dir.join("src")).unwrap(); fs::write(&file, "x").unwrap() };
        make();
        let (tx, rx) = std::sync::mpsc::channel();
        let w = Watch::new(tx, |p| p).unwrap();
        w.set([file.clone()].into());
        let heard = || {
            let got = rx.recv_timeout(Duration::from_secs(2)).ok();
            while rx.recv_timeout(Duration::from_millis(30)).is_ok() {}
            got
        };
        fs::write(dir.join("src/other.rs"), "y").unwrap();
        fs::write(&file, "y").unwrap();
        assert_eq!(heard().as_ref(), Some(&file));
        fs::remove_dir_all(dir.join("src")).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        make();
        assert_eq!(heard().as_ref(), Some(&file), "it is back");
        fs::write(&file, "z").unwrap();
        assert_eq!(heard().as_ref(), Some(&file), "and watched again");
        fs::remove_dir_all(dir).unwrap();
    }
}
