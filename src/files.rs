//! What apps do with files: folders for them, writing without losing anything, noticing changes from outside, and values
//! that are still there the next time.

use crate::{
    app::{WindowOptions, request, this_window, window_state},
    input::WindowState,
    keep::{Keep, Saved},
    platform,
    reactive::{Signal, effect, on_cleanup, signal},
    scene::Request,
    task::mailbox,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering}},
    time::Duration,
};

// ---- Folders ----

fn from_home(var: &str, or: &str) -> PathBuf {
    let set = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    // What stands in the environment has to be a whole path; anything else counts as not set.
    set(var).unwrap_or_else(|| set(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(std::env::temp_dir).join(or))
}
/// Where an app keeps what belongs to the user, such as documents without another place. It may not exist yet.
pub fn data_folder(app: &str) -> PathBuf {
    match () {
        _ if cfg!(target_os = "macos") => from_home("", "Library/Application Support"),
        _ if cfg!(windows) => from_home("APPDATA", "AppData/Roaming"),
        _ => from_home("XDG_DATA_HOME", ".local/share"),
    }.join(app)
}
/// Where an app keeps what it only wants to remember on this computer, such as the size of its window.
pub fn state_folder(app: &str) -> PathBuf {
    match () {
        _ if cfg!(target_os = "macos") => from_home("", "Library/Application Support"),
        _ if cfg!(windows) => from_home("LOCALAPPDATA", "AppData/Local"),
        _ => from_home("XDG_STATE_HOME", ".local/state"),
    }.join(app)
}
/// Where an app keeps what it can make again.
pub fn cache_folder(app: &str) -> PathBuf {
    match () {
        _ if cfg!(target_os = "macos") => from_home("", "Library/Caches"),
        _ if cfg!(windows) => from_home("LOCALAPPDATA", "AppData/Local").join("Cache"),
        _ => from_home("XDG_CACHE_HOME", ".cache"),
    }.join(app)
}

// ---- Writing ----

/// Writes a file so that it is either the old or the new one, whatever happens meanwhile, even if the power fails. Makes the
/// folder if it is missing, keeps the permissions, and writes through links. Takes some milliseconds: not for the app thread.
pub fn write_file(path: impl AsRef<Path>, content: impl AsRef<[u8]>) -> std::io::Result<()> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    // The file a link leads to is replaced, not the link.
    let path = std::fs::canonicalize(path.as_ref()).unwrap_or_else(|_| path.as_ref().into());
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut name = OsString::from(".");
    name.push(path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?);
    name.push(format!(".{}-{}.new", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let new = folder.join(name);
    let done = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&new)?;
        f.write_all(content.as_ref())?;
        if let Ok(old) = std::fs::metadata(&path) {
            f.set_permissions(old.permissions())?;
        }
        f.sync_all()?;
        std::fs::rename(&new, &path)
    })();
    if done.is_err() {
        _ = std::fs::remove_file(&new);
    }
    // The new name has to reach the disk as well.
    #[cfg(unix)]
    if done.is_ok() && let Ok(d) = std::fs::File::open(folder) {
        _ = d.sync_all();
    }
    done
}

type End = Box<dyn FnOnce() + Send>;
static ENDS: Mutex<Vec<End>> = Mutex::new(vec![]);

/// Runs `f` when the app ends: after its last window closed, when the desktop goes away, when the system tells it to stop, and
/// after a panic. For saving what is not saved yet. It runs on another thread than the app's code and should take no longer
/// than a moment.
pub fn at_end(f: impl FnOnce() + Send + 'static) {
    let first = {
        let mut e = ENDS.lock().unwrap();
        e.push(Box::new(f));
        e.len() == 1
    };
    #[cfg(unix)]
    if first {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(stop_gently);
    }
    _ = first;
}
/// The last ones added go first.
pub(crate) fn run_ends() {
    loop {
        let f = ENDS.lock().unwrap().pop();
        let Some(f) = f else { return };
        f();
    }
}
/// In the middle of a panic that ends the program. Something may be locked for good then, so nobody waits for ever.
pub(crate) fn ends_in_time() {
    let (to, done) = std::sync::mpsc::channel();
    _ = std::thread::Builder::new().spawn(move || {
        run_ends();
        _ = to.send(());
    });
    _ = done.recv_timeout(Duration::from_secs(2));
}
/// Lets the app finish when it is told to stop, as at the end of a session.
#[cfg(unix)]
fn stop_gently() {
    static PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    extern "C" fn told(signal: libc::c_int) {
        let b = signal as u8;
        unsafe { libc::write(PIPE.load(Ordering::Relaxed), (&raw const b).cast(), 1) };
    }
    let mut ends = [0; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return;
    }
    for fd in ends {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    PIPE.store(ends[1], Ordering::Relaxed);
    let from = ends[0];
    let listens = std::thread::Builder::new().name("end".into()).stack_size(256 << 10).spawn(move || {
        let mut b = 0u8;
        while unsafe { libc::read(from, (&raw mut b).cast(), 1) } < 0 {}
        run_ends();
        // Then as if nobody had listened, so that whoever sent it sees that it worked.
        unsafe {
            libc::signal(b as _, libc::SIG_DFL);
            libc::raise(b as _);
        }
        std::process::exit(128 + b as i32);
    });
    if listens.is_ok() {
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe {
                // Someone else may take care of it, or it is to be ignored, as under nohup.
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(s, std::ptr::null(), &mut old);
                if old.sa_sigaction == libc::SIG_DFL {
                    let mut new: libc::sigaction = std::mem::zeroed();
                    (new.sa_sigaction, new.sa_flags) = (told as *const () as usize, libc::SA_RESTART);
                    libc::sigaction(s, &new, std::ptr::null_mut());
                }
            }
        }
    }
}

// ---- Changes from outside ----

/// Whether someone still wants to know, and how to wake the thread that waits for changes.
#[derive(Clone, Default)]
pub(crate) struct Watching(Arc<(AtomicBool, Mutex<Option<Box<dyn Fn() + Send>>>)>);
impl Watching {
    pub fn stop(&self) {
        self.0.0.store(true, Ordering::SeqCst);
        if let Some(w) = &*self.0.1.lock().unwrap() {
            w();
        }
    }
    pub fn over(&self) -> bool {
        self.0.0.load(Ordering::SeqCst)
    }
    /// None: whatever it used is about to go.
    pub fn wake_with(&self, f: Option<Box<dyn Fn() + Send>>) {
        *self.0.1.lock().unwrap() = f;
    }
}

/// Tells about changes in a folder and everything in it but hidden folders, whoever makes them, this app included. `f` runs on the app thread with
/// the files and folders that were written, made, moved or removed, collected for a moment. An empty list means that some got
/// lost: look at everything again. Ends with the element it was called in.
pub fn watch_files(folder: impl Into<PathBuf>, f: impl FnMut(Vec<PathBuf>) + 'static) {
    let (folder, tell) = (folder.into(), mailbox(f));
    let on = Watching::default();
    let ended = on.clone();
    on_cleanup(move || ended.stop());
    _ = std::thread::Builder::new().name("files".into()).stack_size(512 << 10).spawn(move || {
        if let Err(e) = platform::watch(&folder, &on, &mut |paths| tell.send(paths)) {
            eprintln!("hayai: changes in {} go unnoticed: {e}", folder.display());
        }
    });
}

// ---- Values that stay ----

/// Remembers values from one start of the app to the next, in a small file: signals, and sizes of windows.
///
/// ```no_run
/// # use hayai::*;
/// let memory = Memory::open(state_folder("notes").join("state.json"));
/// run(memory.window("main", WindowOptions::default()), move || {
///     memory.keep_window("main");
///     let width = memory.signal("side", || 240.0f32);
///     col()
/// });
/// ```
///
/// It is written half a second after a change, and at the end. A file that cannot be read counts as empty.
#[derive(Clone)]
pub struct Memory(Arc<Mutex<Known>>);
struct Known {
    file: PathBuf,
    values: BTreeMap<String, Saved>,
    changed: bool,
    waits: bool,
}

impl Memory {
    /// Reads the file, if there is one.
    pub fn open(file: impl Into<PathBuf>) -> Memory {
        let file = file.into();
        let values = std::fs::read_to_string(&file).ok().and_then(|s| Saved::parse(&s));
        let values = match values {
            Some(Saved::Fields(f)) => f.into_iter().collect(),
            _ => BTreeMap::new(),
        };
        let m = Memory(Arc::new(Mutex::new(Known { file, values, changed: false, waits: false })));
        let last = m.clone();
        at_end(move || last.write());
        m
    }
    /// What is known by a name, if it is of this type.
    pub fn get<T: Keep>(&self, name: &str) -> Option<T> {
        self.0.lock().unwrap().values.get(name).and_then(T::load)
    }
    /// Remembers a value.
    pub fn set<T: Keep>(&self, name: &str, value: &T) {
        let new = value.save();
        let mut k = self.0.lock().unwrap();
        if k.values.get(name) == Some(&new) {
            return;
        }
        k.values.insert(name.into(), new);
        k.changed = true;
        if !std::mem::replace(&mut k.waits, true) {
            let me = self.clone();
            crate::task::after(Duration::from_millis(500), move || crate::task::background(move || me.write(), |_| ()));
        }
    }
    /// A signal that starts with what it was the last time.
    #[cfg_attr(feature = "dev", track_caller)]
    pub fn signal<T: Keep>(&self, name: &str, initial: impl FnOnce() -> T) -> Signal<T> {
        let s = signal(self.get(name).unwrap_or_else(initial));
        let (me, name) = (self.clone(), name.to_string());
        effect(move || s.with(|v| me.set(&name, v)));
        s
    }
    /// A window as large as it was the last time.
    pub fn window(&self, name: &str, options: WindowOptions) -> WindowOptions {
        let (w, h) = self.get(&format!("{name} size")).unwrap_or((options.width, options.height));
        let least = options.min_size.unwrap_or((1, 1));
        WindowOptions { width: w.max(least.0), height: h.max(least.1), ..options }
    }
    /// Call this while the window is built: it follows its size, and fills the screen if it did the last time.
    pub fn keep_window(&self, name: &str) {
        let (win, me) = (this_window(), self.clone());
        let (size, full) = (format!("{name} size"), format!("{name} fills the screen"));
        if me.get(&full) == Some(true) {
            request(Request::ToggleMaximize(win));
        }
        let (state, now) = (window_state(win), window_size(win));
        effect(move || {
            let (s, (w, h), z) = (state.get(), now.get(), crate::app::zoom().get());
            let (w, h) = (w * z, h * z);
            // Only what the user chose: not what the desktop made of it by tiling. Windows that are not active may still be on their way.
            if w > 0.0 && s.active && !s.fullscreen {
                me.set(&full, &s.maximized);
                if !s.maximized && s.tiled == WindowState::default().tiled {
                    me.set(&size, &(w.round() as u32, h.round() as u32));
                }
            }
        });
    }
    fn write(&self) {
        let (file, text) = {
            let mut k = self.0.lock().unwrap();
            k.waits = false;
            if !std::mem::take(&mut k.changed) {
                return;
            }
            (k.file.clone(), Saved::Fields(k.values.clone().into_iter().collect()).to_string())
        };
        if let Err(e) = write_file(&file, text) {
            eprintln!("hayai: {} cannot be written: {e}", file.display());
        }
    }
}

/// The size of a window's content in logical pixels, kept up to date. (0, 0) before it is shown.
pub fn window_size(id: crate::scene::WindowId) -> Signal<(f32, f32)> {
    crate::app::size_of(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let f = std::env::temp_dir().join(format!("hayai-files-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&f);
            std::fs::create_dir_all(&f).unwrap();
            Folder(f)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn files_are_replaced_as_a_whole() {
        let f = Folder::new("write");
        let file = f.0.join("a/b/note.md");
        write_file(&file, "one").unwrap();
        write_file(&file, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            let link = f.0.join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            write_file(&link, "three").unwrap();
            assert!(link.is_symlink());
            assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), std::fs::metadata(&file).unwrap().permissions().mode() & 0o777), ("three", 0o600));
        }
        // What cannot be done leaves nothing behind.
        std::fs::create_dir(f.0.join("folder")).unwrap();
        assert!(write_file(f.0.join("folder"), "x").is_err());
        assert!(!std::fs::read_dir(&f.0).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".new")));
    }

    #[test]
    fn values_are_there_the_next_time() {
        let f = Folder::new("memory");
        let file = f.0.join("state.json");
        let m = Memory::open(&file);
        m.set("name", &"a \"b\"\\\n\u{1}ü".to_string());
        m.set("size", &(3u32, 4u32));
        m.set("width", &2.0f32);
        m.set("open", &vec![Some(true), None]);
        m.write();
        let m = Memory::open(&file);
        assert_eq!((m.get("name"), m.get("size"), m.get("width"), m.get("open")), (Some("a \"b\"\\\n\u{1}ü".to_string()), Some((3u32, 4u32)), Some(2.0f32), Some(vec![Some(true), None])));
        assert_eq!(m.get::<bool>("name"), None);
        let o = m.window("size not there", WindowOptions { width: 500, ..Default::default() });
        assert_eq!(o.width, 500);
        for broken in ["", "{", "{\"a\": }", "[1, 2", "{\"a\": \"\\u12\"}", "nonsense", "{\"a\":1}x"] {
            std::fs::write(&file, broken).unwrap();
            assert!(Memory::open(&file).0.lock().unwrap().values.is_empty(), "{broken}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn changes_from_outside_are_noticed() {
        let f = Folder::new("watch");
        std::fs::create_dir(f.0.join("old")).unwrap();
        let on = Watching::default();
        let (to, news) = std::sync::mpsc::channel();
        let (folder, w) = (f.0.clone(), on.clone());
        let t = std::thread::spawn(move || platform::watch(&folder, &w, &mut |p| _ = to.send(p)).unwrap());
        std::thread::sleep(Duration::from_millis(100));
        let wait = |want: &str| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                let left = until.saturating_duration_since(std::time::Instant::now());
                let p = news.recv_timeout(left).unwrap_or_else(|_| panic!("nobody told about {want}"));
                if p.contains(&f.0.join(want)) {
                    return;
                }
            }
        };
        std::fs::write(f.0.join("old/a"), "x").unwrap();
        wait("old/a");
        // Folders in folders that are made at once.
        std::fs::create_dir_all(f.0.join("new/deep")).unwrap();
        std::fs::write(f.0.join("new/deep/b"), "x").unwrap();
        wait("new/deep/b");
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(f.0.join("new/deep/c"), "x").unwrap();
        wait("new/deep/c");
        std::fs::rename(f.0.join("old/a"), f.0.join("d")).unwrap();
        wait("d");
        std::fs::remove_file(f.0.join("d")).unwrap();
        wait("d");
        on.stop();
        t.join().unwrap();
    }
}
