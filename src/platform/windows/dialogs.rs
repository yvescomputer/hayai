//! Windows' own dialogs for files, and notifications.

use super::{WM_NOTE, com::{Com, make, ok}, wide};
use crate::{
    platform::{Chosen, OnClick},
    scene::Request,
    system::{Clicked, FileDialog, FileKind, Notification},
};
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::{Mutex, atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed}, mpsc::channel},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::Com::*,
        UI::{
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::{IDI_APPLICATION, LoadIconW, MB_ICONERROR, MB_OK, MessageBoxW},
        },
    },
    core::{GUID, HRESULT, PCWSTR, PWSTR},
};

type P = *mut c_void;

const OPEN: (GUID, GUID) = (GUID::from_u128(0xdc1c5a9c_e88a_4dde_a5a1_60f82a20aef7), GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960));
const SAVE: (GUID, GUID) = (GUID::from_u128(0xc0b4e2f3_ba21_4773_8dba_335ec946eb8b), GUID::from_u128(0x84bccd23_5fde_4cdb_aea4_af64b83d78ab));
const SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);

pub(crate) fn file_dialog(d: FileDialog, done: Chosen) {
    let (to, window) = channel();
    crate::app::request(Request::Export(d.window, to));
    // It blocks until the user is done, so it gets a thread. The window it belongs to stays alive meanwhile.
    std::thread::spawn(move || {
        let owner = window.recv().ok().and_then(|h: String| h.parse::<usize>().ok()).unwrap_or(0);
        let r = unsafe {
            CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
            let r = choose(&d, owner as HWND);
            CoUninitialize();
            r
        };
        done(r.unwrap_or_else(|e| {
            if e != CANCELLED {
                eprintln!("hayai: file dialog: {e}");
            }
            vec![]
        }));
    });
}

const CANCELLED: &str = "cancelled";

unsafe fn choose(d: &FileDialog, owner: HWND) -> Result<Vec<PathBuf>, String> {
    type Set<T> = unsafe extern "system" fn(P, T) -> HRESULT;
    type Get<T> = unsafe extern "system" fn(P, *mut T) -> HRESULT;
    type SetTypes = unsafe extern "system" fn(P, u32, *const COMDLG_FILTERSPEC) -> HRESULT;
    type ItemAt = unsafe extern "system" fn(P, u32, *mut P) -> HRESULT;
    unsafe {
        let (class, kind) = if d.kind == FileKind::Save { SAVE } else { OPEN };
        let f = make("dialog", |out| CoCreateInstance(&class, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &kind, out))?;
        let set = |i: usize, s: &str| ok("dialog", f.method::<Set<PCWSTR>>(i)(f.ptr(), wide(s).as_ptr()));
        let mut o: u32 = 0;
        ok("options", f.method::<Get<u32>>(10)(f.ptr(), &mut o))?;
        o |= FOS_FORCEFILESYSTEM as u32 | if d.kind == FileKind::Folder { FOS_PICKFOLDERS as u32 } else { 0 } | if d.many { FOS_ALLOWMULTISELECT as u32 } else { 0 };
        ok("options", f.method::<Set<u32>>(9)(f.ptr(), o))?;
        if !d.title.is_empty() {
            set(17, &d.title)?;
        }
        if !d.name.is_empty() {
            set(15, &d.name)?;
        }
        // Windows shows the list of kinds also when it is empty, so take the one of the name.
        let own = match std::path::Path::new(&d.name).extension() {
            Some(e) if d.kind == FileKind::Save && d.filters.is_empty() => vec![(format!("*.{}", e.to_string_lossy()), vec![e.to_string_lossy().into_owned()])],
            _ => vec![],
        };
        let filters = if own.is_empty() { &d.filters } else { &own };
        if d.kind != FileKind::Folder && !filters.is_empty() {
            let text: Vec<_> = filters.iter().map(|(n, e)| (wide(n), wide(&super::logic::pattern(e)))).collect();
            let specs: Vec<_> = text.iter().map(|(n, p)| COMDLG_FILTERSPEC { pszName: n.as_ptr(), pszSpec: p.as_ptr() }).collect();
            ok("filters", f.method::<SetTypes>(4)(f.ptr(), specs.len() as u32, specs.as_ptr()))?;
            if let (FileKind::Save, Some(e)) = (d.kind, filters[0].1.first().filter(|e| *e != "*")) {
                set(22, e)?; // added to names typed without an ending, and follows the filter from here on
            }
        }
        if let Some(p) = &d.folder {
            // One that is not there (any more) is no reason not to ask.
            let p = wide(&p.to_string_lossy());
            if let Ok(i) = make("folder", |out| SHCreateItemFromParsingName(p.as_ptr(), std::ptr::null_mut(), &SHELL_ITEM, out)) {
                ok("folder", f.method::<Set<P>>(12)(f.ptr(), i.ptr()))?;
            }
        }
        let r = f.method::<Set<HWND>>(3)(f.ptr(), owner);
        if r as u32 == 0x8007_04C7 {
            return Err(CANCELLED.into());
        }
        ok("dialog", r)?;
        if d.kind == FileKind::Save {
            let i = make("choice", |out| f.method::<Get<P>>(20)(f.ptr(), out))?;
            return Ok(vec![path(&i)?]);
        }
        let all = make("choice", |out| f.method::<Get<P>>(27)(f.ptr(), out))?;
        let mut n = 0u32;
        ok("choice", all.method::<Get<u32>>(7)(all.ptr(), &mut n))?;
        (0..n).map(|i| path(&make("choice", |out| all.method::<ItemAt>(8)(all.ptr(), i, out))?)).collect()
    }
}

unsafe fn path(item: &Com) -> Result<PathBuf, String> {
    type Name = unsafe extern "system" fn(P, i32, *mut PWSTR) -> HRESULT;
    unsafe {
        let mut p: PWSTR = std::ptr::null_mut();
        ok("path", item.method::<Name>(5)(item.ptr(), SIGDN_FILESYSPATH, &mut p))?;
        let n = (0..).take_while(|i| *p.add(*i) != 0).count();
        let path = OsString::from_wide(std::slice::from_raw_parts(p, n)).into();
        CoTaskMemFree(p as _);
        Ok(path)
    }
}

// ---- Notifications ----

/// The window that hears about clicks.
pub static HUB: AtomicUsize = AtomicUsize::new(0);
/// The icon of a window, for programs that have none in their file.
pub static ICON: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicU32 = AtomicU32::new(1);
static SHOWN: Mutex<Vec<(u32, Option<OnClick>)>> = Mutex::new(vec![]);

/// Only for programs without a console, which have nowhere else to say it.
pub(crate) fn last_words(title: &str, text: &str) {
    use std::os::windows::io::AsRawHandle;
    if std::io::stderr().as_raw_handle().is_null() {
        let [title, text] = [title, text].map(|s| wide(&s.replace('\0', " ")));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }
}

/// Windows shows it as a toast. Without a program that is installed and registered there can be no buttons,
/// and the icon next to the clock that it hangs on is there for as long as the toast is.
pub(crate) fn notify(n: Notification, done: Option<OnClick>) {
    let id = NEXT.fetch_add(1, Relaxed);
    let mut d = data(id);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_INFO | NIF_TIP;
    d.uCallbackMessage = WM_NOTE;
    unsafe {
        let own = LoadIconW(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()), 1 as _);
        d.hIcon = [own, ICON.load(Relaxed) as _].into_iter().find(|i| !i.is_null()).unwrap_or_else(|| LoadIconW(std::ptr::null_mut(), IDI_APPLICATION));
    }
    fill(&mut d.szInfoTitle, &n.title);
    // An empty text would take the last one away instead of showing a new one.
    fill(&mut d.szInfo, if n.body.is_empty() { " " } else { &n.body });
    fill(&mut d.szTip, &n.title);
    d.dwInfoFlags = if n.urgent { NIIF_WARNING } else { NIIF_USER | NIIF_LARGE_ICON };
    d.hBalloonIcon = d.hIcon;
    SHOWN.lock().unwrap().push((id, done));
    if unsafe { Shell_NotifyIconW(NIM_ADD, &d) } == 0 {
        over(id, false);
    }
}

fn data(id: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: HUB.load(Relaxed) as HWND, uID: id, ..Default::default() }
}

/// Copies as much as there is room for, never half a character.
fn fill(to: &mut [u16], s: &str) {
    let mut at = 0;
    for c in s.chars() {
        if at + c.len_utf16() >= to.len() {
            break;
        }
        at += c.encode_utf16(&mut to[at..]).len();
    }
}

/// Something happened to a notification.
pub fn note(id: u32, what: u32) {
    match what {
        NIN_BALLOONUSERCLICK => over(id, true),
        NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => over(id, false),
        _ => {}
    }
}

fn over(id: u32, clicked: bool) {
    let mut shown = SHOWN.lock().unwrap();
    let Some(i) = shown.iter().position(|s| s.0 == id) else { return };
    let done = shown.remove(i).1;
    drop(shown);
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data(id)) };
    if let Some(f) = done {
        f(clicked.then_some(Clicked::Body));
    }
}

/// The program ends: nothing of it stays next to the clock.
pub fn end() {
    let all: Vec<u32> = SHOWN.lock().unwrap().iter().map(|s| s.0).collect();
    all.into_iter().for_each(|id| over(id, false));
}
