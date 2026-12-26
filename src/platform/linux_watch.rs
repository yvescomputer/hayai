//! Changes in a folder, from inotify. It watches one folder at a time, so every folder in it is added on its own.

use crate::files::Watching;
use std::{
    collections::HashMap,
    ffi::{CString, OsStr},
    io::{Error, Result},
    os::{fd::{AsRawFd, FromRawFd, OwnedFd}, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const WHAT: u32 = libc::IN_CLOSE_WRITE | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_ONLYDIR | libc::IN_EXCL_UNLINK;

struct Folders {
    fd: OwnedFd,
    known: HashMap<i32, PathBuf>,
}
impl Folders {
    /// Watches a folder and those in it. What it has already goes to `found`, if that is asked for: files may have been
    /// written before it was watched.
    fn add(&mut self, p: &Path, mut found: Option<&mut Vec<PathBuf>>) -> Result<()> {
        let c = CString::new(p.as_os_str().as_bytes())?;
        let wd = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), c.as_ptr(), WHAT) };
        if wd < 0 {
            return Err(Error::last_os_error());
        }
        self.known.insert(wd, p.into());
        for e in std::fs::read_dir(p)?.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !hidden(&e.file_name()) {
                    // One that is gone again or may not be read is no reason to give up on the others.
                    _ = self.add(&e.path(), found.as_deref_mut());
                }
            } else if let Some(f) = &mut found {
                f.push(e.path());
            }
        }
        Ok(())
    }
    fn drop_below(&mut self, p: &Path) {
        let fd = self.fd.as_raw_fd();
        self.known.retain(|wd, k| {
            let stays = !k.starts_with(p);
            if !stays {
                unsafe { libc::inotify_rm_watch(fd, *wd) };
            }
            stays
        });
    }
}
fn hidden(name: &OsStr) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

pub(crate) fn watch(folder: &Path, on: &Watching, tell: &mut dyn FnMut(Vec<PathBuf>)) -> Result<()> {
    let own = |fd: i32| if fd < 0 { Err(Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) };
    let mut all = Folders { fd: own(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })?, known: HashMap::new() };
    let wake = Arc::new(own(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?);
    let w = wake.clone();
    on.wake_with(Some(Box::new(move || unsafe { _ = libc::write(w.as_raw_fd(), (&raw const *&1u64).cast(), 8) })));
    all.add(folder, None)?;
    // Whatever changed between the app's own look and now.
    tell(vec![]);
    let (mut news, mut since, mut lost) = (vec![], None::<Instant>, false);
    // Aligned as the events in it.
    let mut buffer = [0u64; 2048];
    while !on.over() {
        // Changes come in groups: a program that saves a file makes several, a sync hundreds.
        let wait = if news.is_empty() && !lost { -1 } else { 20 };
        let mut fds = [all.fd.as_raw_fd(), wake.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) };
        if n == 0 || since.is_some_and(|s| s.elapsed() > Duration::from_millis(200)) {
            since = None;
            news.sort();
            news.dedup();
            let all = std::mem::take(&mut news);
            tell(if std::mem::take(&mut lost) { vec![] } else { all });
        }
        let n = unsafe { libc::read(all.fd.as_raw_fd(), buffer.as_mut_ptr().cast(), size_of_val(&buffer)) };
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), n.max(0) as usize) };
        const HEAD: usize = size_of::<libc::inotify_event>();
        let mut at = 0;
        while at + HEAD <= bytes.len() {
            let e = unsafe { bytes.as_ptr().add(at).cast::<libc::inotify_event>().read_unaligned() };
            let name = &bytes[at + HEAD..at + HEAD + e.len as usize];
            at += HEAD + e.len as usize;
            if e.mask & libc::IN_Q_OVERFLOW != 0 {
                lost = true;
            }
            if e.mask & libc::IN_IGNORED != 0 {
                all.known.remove(&e.wd);
                continue;
            }
            let name = OsStr::from_bytes(&name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())]);
            let Some(p) = all.known.get(&e.wd).filter(|_| !name.is_empty()).map(|f| f.join(name)) else { continue };
            if e.mask & libc::IN_ISDIR != 0 {
                if hidden(name) {
                    continue;
                }
                if e.mask & (libc::IN_MOVED_FROM | libc::IN_DELETE) != 0 {
                    all.drop_below(&p);
                } else {
                    _ = all.add(&p, Some(&mut news));
                }
            }
            since.get_or_insert_with(Instant::now);
            news.push(p);
        }
        if lost {
            // Folders may be among what was lost.
            _ = all.add(folder, None);
        }
        if all.known.is_empty() {
            on.wake_with(None);
            return Err(std::io::ErrorKind::NotFound.into());
        }
    }
    on.wake_with(None);
    Ok(())
}
