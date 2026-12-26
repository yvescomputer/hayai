//! Changes in a folder, from FSEvents, which tells about everything in it at once.

use crate::files::Watching;
use std::{
    ffi::{CStr, CString, OsStr, c_char, c_void},
    io::Result,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null,
    sync::mpsc::{Sender, channel},
};

type Told = extern "C" fn(*const c_void, *mut c_void, usize, *const *const c_char, *const u32, *const u64);
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    others: [*const c_void; 3],
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFStringCreateWithFileSystemRepresentation(a: *const c_void, s: *const c_char) -> *const c_void;
    fn CFArrayCreate(a: *const c_void, values: *const *const c_void, n: isize, how: *const c_void) -> *const c_void;
    fn CFRelease(v: *const c_void);
    fn FSEventStreamCreate(a: *const c_void, f: Told, cx: *const Context, paths: *const c_void, since: u64, latency: f64, flags: u32) -> *mut c_void;
    fn FSEventStreamSetDispatchQueue(s: *mut c_void, q: *mut c_void);
    fn FSEventStreamStart(s: *mut c_void) -> u8;
    fn FSEventStreamStop(s: *mut c_void);
    fn FSEventStreamInvalidate(s: *mut c_void);
    fn FSEventStreamRelease(s: *mut c_void);
    fn dispatch_queue_create(name: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(q: *mut c_void);
    fn dispatch_sync_f(q: *mut c_void, cx: *mut c_void, f: extern "C" fn(*mut c_void));
}
const SINCE_NOW: u64 = u64::MAX;
/// Single files, and the first change of a group at once.
const FLAGS: u32 = 0x10 | 0x2;
/// Look at everything below again; some were dropped by the user's program or by the system.
const LOST: u32 = 0x1 | 0x2 | 0x4;

extern "C" fn told(_: *const c_void, to: *mut c_void, n: usize, paths: *const *const c_char, flags: *const u32, _: *const u64) {
    let to = unsafe { &*to.cast::<Sender<Option<Vec<PathBuf>>>>() };
    let all: Vec<(PathBuf, u32)> = (0..n).map(|i| unsafe { (PathBuf::from(OsStr::from_bytes(CStr::from_ptr(*paths.add(i)).to_bytes())), *flags.add(i)) }).collect();
    let lost = all.iter().any(|a| a.1 & LOST != 0);
    _ = to.send(Some(if lost { vec![] } else { all.into_iter().map(|a| a.0).collect() }));
}

pub(crate) fn watch(folder: &Path, on: &Watching, tell: &mut dyn FnMut(Vec<PathBuf>)) -> Result<()> {
    // Changes are told with the real path of the folder.
    let real = std::fs::canonicalize(folder)?;
    let name = CString::new(real.as_os_str().as_bytes())?;
    let (to, news) = channel::<Option<Vec<PathBuf>>>();
    let wake = to.clone();
    on.wake_with(Some(Box::new(move || _ = wake.send(None))));
    let to = Box::into_raw(Box::new(to));
    extern "C" fn nothing(_: *mut c_void) {}
    unsafe {
        let s = CFStringCreateWithFileSystemRepresentation(null(), name.as_ptr());
        let paths = CFArrayCreate(null(), &s, 1, &raw const kCFTypeArrayCallBacks);
        let queue = dispatch_queue_create(c"hayai.files".as_ptr(), null());
        let cx = Context { version: 0, info: to.cast(), others: [null(); 3] };
        let stream = FSEventStreamCreate(null(), told, &cx, paths, SINCE_NOW, 0.03, FLAGS);
        FSEventStreamSetDispatchQueue(stream, queue);
        let runs = FSEventStreamStart(stream) != 0;
        tell(vec![]);
        while runs && !on.over() && let Ok(Some(all)) = news.recv() {
            let seen = |p: &PathBuf| !p.strip_prefix(&real).is_ok_and(|p| p.parent().is_some_and(|f| f.iter().any(|n| n.as_bytes().first() == Some(&b'.'))));
            let lost = all.is_empty();
            let all: Vec<PathBuf> = all.into_iter().filter(seen).map(|p| p.strip_prefix(&real).map(|p| folder.join(p)).unwrap_or(p)).collect();
            if lost || !all.is_empty() {
                tell(all);
            }
        }
        on.wake_with(None);
        if runs {
            FSEventStreamStop(stream);
        }
        FSEventStreamInvalidate(stream);
        FSEventStreamRelease(stream);
        // A last call may still be under way.
        dispatch_sync_f(queue, std::ptr::null_mut(), nothing);
        dispatch_release(queue);
        CFRelease(paths);
        CFRelease(s);
        drop(Box::from_raw(to));
        if runs { Ok(()) } else { Err(std::io::ErrorKind::Other.into()) }
    }
}
