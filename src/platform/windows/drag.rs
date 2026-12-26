//! Drag and drop between programs, which Windows does through COM.

use super::{SHARED, Win, clipboard::{bytes, global, text_bytes, text_from}, com::{Com, ok}, logic};
use crate::{
    input::{Dragged, Input},
    scene::{DragData, WindowId},
};
use std::{cell::Cell, ffi::c_void};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{Com::*, Ole::*},
        UI::Shell::*,
    },
    core::{GUID, HRESULT},
};

type P = *mut c_void;

const UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const DROP_TARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);
const DATA_OBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);

fn format(kind: u16) -> FORMATETC {
    FORMATETC { cfFormat: kind, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT, lindex: -1, tymed: TYMED_HGLOBAL as u32 }
}

fn is(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}
fn hold(count: &Cell<u32>) -> u32 {
    count.set(count.get() + 1);
    count.get()
}
fn let_go(count: &Cell<u32>) -> u32 {
    count.set(count.get() - 1);
    count.get()
}

// ---- From other programs ----

/// Windows calls it while something is dragged over one of our windows.
#[repr(C)]
struct Target {
    table: *const Table,
    count: Cell<u32>,
    id: WindowId,
}

#[repr(C)]
struct Table {
    query: unsafe extern "system" fn(*mut Target, *const GUID, *mut P) -> HRESULT,
    add: unsafe extern "system" fn(*mut Target) -> u32,
    release: unsafe extern "system" fn(*mut Target) -> u32,
    enter: unsafe extern "system" fn(*mut Target, P, u32, POINTL, *mut u32) -> HRESULT,
    over: unsafe extern "system" fn(*mut Target, u32, POINTL, *mut u32) -> HRESULT,
    leave: unsafe extern "system" fn(*mut Target) -> HRESULT,
    dropped: unsafe extern "system" fn(*mut Target, P, u32, POINTL, *mut u32) -> HRESULT,
}

static TABLE: Table = Table { query, add, release, enter, over, leave, dropped };

/// Lets things be dropped on a window. The first call starts COM, which takes a few milliseconds.
pub fn accept(w: &Win) {
    unsafe {
        if OleInitialize(std::ptr::null()) >= 0 {
            let t = Box::into_raw(Box::new(Target { table: &TABLE, count: Cell::new(1), id: w.id }));
            RegisterDragDrop(w.hwnd.get(), t as P);
            release(t);
        }
    }
}
pub fn stop(hwnd: HWND) {
    unsafe { RevokeDragDrop(hwnd) };
}

unsafe extern "system" fn query(t: *mut Target, id: *const GUID, out: *mut P) -> HRESULT {
    unsafe {
        if is(&*id, &UNKNOWN) || is(&*id, &DROP_TARGET) {
            add(t);
            *out = t as P;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}
unsafe extern "system" fn add(t: *mut Target) -> u32 {
    hold(unsafe { &(*t).count })
}
unsafe extern "system" fn release(t: *mut Target) -> u32 {
    let n = let_go(unsafe { &(*t).count });
    if n == 0 {
        drop(unsafe { Box::from_raw(t) });
    }
    n
}

/// Tells the app where the pointer is, what it carries, and Windows whether the app would take that.
unsafe fn tell(t: *mut Target, at: POINTL, effect: *mut u32, more: impl FnOnce(&Win) -> Option<Input>) {
    SHARED.with(|s| {
        let Some(w) = super::find(s, unsafe { (*t).id }) else { return };
        let mut p = POINT { x: at.x, y: at.y };
        unsafe { ScreenToClient(w.hwnd.get(), &mut p) };
        s.push(w.id, Input::Pointer(Some(w.logical(p.x, p.y))));
        if let Some(e) = more(&w) {
            s.push(w.id, e);
        }
        // What it answered to the last position; Windows asks again in a moment.
        let takes = w.dragged.get().is_some() && w.takes.get();
        unsafe { *effect = if takes { *effect & DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        // During a drag of our own the main loop is waiting for this one to end.
        super::tick(s);
    });
}

unsafe extern "system" fn enter(t: *mut Target, data: P, _: u32, at: POINTL, effect: *mut u32) -> HRESULT {
    type Query = unsafe extern "system" fn(P, *const FORMATETC) -> HRESULT;
    unsafe {
        let ask = |kind| {
            let table = *(data as *const *const *const c_void);
            let f: Query = std::mem::transmute(*table.add(5));
            f(data, &format(kind)) == S_OK
        };
        let what = Dragged { files: ask(CF_HDROP), text: ask(CF_UNICODETEXT) };
        tell(t, at, effect, |w| {
            w.takes.set(false);
            w.dragged.set((what != Dragged::default()).then_some(what));
            w.dragged.get().map(|d| Input::DragOver(Some(d)))
        });
    }
    S_OK
}
unsafe extern "system" fn over(t: *mut Target, _: u32, at: POINTL, effect: *mut u32) -> HRESULT {
    unsafe { tell(t, at, effect, |w| w.dragged.get().map(|d| Input::DragOver(Some(d)))) };
    S_OK
}
unsafe extern "system" fn leave(t: *mut Target) -> HRESULT {
    SHARED.with(|s| {
        if let Some(w) = super::find(s, unsafe { (*t).id }) {
            w.dragged.set(None);
            s.events.borrow_mut().extend([(w.id, Input::DragOver(None)), (w.id, Input::Pointer(None))]);
            super::tick(s);
        }
    });
    S_OK
}
unsafe extern "system" fn dropped(t: *mut Target, data: P, _: u32, at: POINTL, effect: *mut u32) -> HRESULT {
    unsafe {
        tell(t, at, effect, |w| {
            let d = w.dragged.take()?;
            // Not every app says beforehand what it takes, so it gets it in any case.
            if d.files {
                let list = get(data, CF_HDROP)?;
                return Some(Input::Drop(logic::files_from(&list).into_iter().map(|u| {
                    <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&u).into()
                }).collect()));
            }
            Some(Input::DropText(text_from(&get(data, CF_UNICODETEXT)?)))
        });
    }
    S_OK
}

unsafe fn get(data: P, kind: u16) -> Option<Vec<u8>> {
    type Get = unsafe extern "system" fn(P, *const FORMATETC, *mut STGMEDIUM) -> HRESULT;
    unsafe {
        let table = *(data as *const *const *const c_void);
        let f: Get = std::mem::transmute(*table.add(3));
        let mut m: STGMEDIUM = std::mem::zeroed();
        if f(data, &format(kind), &mut m) != S_OK {
            return None;
        }
        let b = bytes(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        b
    }
}

// ---- To other programs ----

/// What is being dragged, for whoever asks. The shell has a ready-made one, but not under Wine.
#[repr(C)]
struct Data {
    table: *const DataTable,
    count: Cell<u32>,
    formats: Vec<(u16, Vec<u8>)>,
}

#[repr(C)]
struct DataTable {
    query: unsafe extern "system" fn(*mut Data, *const GUID, *mut P) -> HRESULT,
    add: unsafe extern "system" fn(*mut Data) -> u32,
    release: unsafe extern "system" fn(*mut Data) -> u32,
    get: unsafe extern "system" fn(*mut Data, *const FORMATETC, *mut STGMEDIUM) -> HRESULT,
    get_here: unsafe extern "system" fn(*mut Data, P, P) -> HRESULT,
    has: unsafe extern "system" fn(*mut Data, *const FORMATETC) -> HRESULT,
    same_as: unsafe extern "system" fn(*mut Data, P, P) -> HRESULT,
    set: unsafe extern "system" fn(*mut Data, P, P, i32) -> HRESULT,
    list: unsafe extern "system" fn(*mut Data, u32, *mut P) -> HRESULT,
    watch: unsafe extern "system" fn(*mut Data, P, u32, P, P) -> HRESULT,
    unwatch: unsafe extern "system" fn(*mut Data, u32) -> HRESULT,
    watchers: unsafe extern "system" fn(*mut Data, P) -> HRESULT,
}

static DATA: DataTable = {
    unsafe extern "system" fn query(d: *mut Data, id: *const GUID, out: *mut P) -> HRESULT {
        unsafe {
            if !is(&*id, &UNKNOWN) && !is(&*id, &DATA_OBJECT) {
                *out = std::ptr::null_mut();
                return E_NOINTERFACE;
            }
            add(d);
            *out = d as P;
        }
        S_OK
    }
    unsafe extern "system" fn add(d: *mut Data) -> u32 {
        hold(unsafe { &(*d).count })
    }
    unsafe extern "system" fn release(d: *mut Data) -> u32 {
        let n = let_go(unsafe { &(*d).count });
        if n == 0 {
            drop(unsafe { Box::from_raw(d) });
        }
        n
    }
    unsafe fn find(d: *mut Data, f: *const FORMATETC) -> Option<&'static [u8]> {
        // SAFETY: only used until the call that asks returns, and the caller holds the object that long.
        let (d, f) = unsafe { (&*d, &*f) };
        d.formats.iter().find(|x| x.0 == f.cfFormat && f.tymed & TYMED_HGLOBAL as u32 != 0 && f.dwAspect == DVASPECT_CONTENT).map(|x| &x.1[..])
    }
    unsafe extern "system" fn get(d: *mut Data, f: *const FORMATETC, out: *mut STGMEDIUM) -> HRESULT {
        unsafe {
            let Some(b) = find(d, f) else { return DV_E_FORMATETC };
            *out = STGMEDIUM { tymed: TYMED_HGLOBAL as u32, u: STGMEDIUM_0 { hGlobal: global(b) }, pUnkForRelease: std::ptr::null_mut() };
        }
        S_OK
    }
    unsafe extern "system" fn has(d: *mut Data, f: *const FORMATETC) -> HRESULT {
        if unsafe { find(d, f) }.is_some() { S_OK } else { DV_E_FORMATETC }
    }
    unsafe extern "system" fn list(d: *mut Data, way: u32, out: *mut P) -> HRESULT {
        unsafe {
            let all: Vec<FORMATETC> = (*d).formats.iter().map(|f| format(f.0)).collect();
            if way == DATADIR_GET as u32 { SHCreateStdEnumFmtEtc(all.len() as u32, all.as_ptr(), out) } else { E_NOTIMPL }
        }
    }
    unsafe extern "system" fn get_here(_: *mut Data, _: P, _: P) -> HRESULT { E_NOTIMPL }
    unsafe extern "system" fn same_as(_: *mut Data, _: P, _: P) -> HRESULT { E_NOTIMPL }
    unsafe extern "system" fn set(_: *mut Data, _: P, _: P, _: i32) -> HRESULT { E_NOTIMPL }
    unsafe extern "system" fn watch(_: *mut Data, _: P, _: u32, _: P, _: P) -> HRESULT { OLE_E_ADVISENOTSUPPORTED }
    unsafe extern "system" fn unwatch(_: *mut Data, _: u32) -> HRESULT { OLE_E_ADVISENOTSUPPORTED }
    unsafe extern "system" fn watchers(_: *mut Data, _: P) -> HRESULT { OLE_E_ADVISENOTSUPPORTED }
    DataTable { query, add, release, get, get_here, has, same_as, set, list, watch, unwatch, watchers }
};

/// Runs until the user lets go.
pub fn start(hwnd: HWND, d: &DragData) -> Result<(), String> {
    let mut formats = vec![];
    if !d.files.is_empty() {
        let names: Vec<Vec<u16>> = d.files.iter().map(|f| std::os::windows::ffi::OsStrExt::encode_wide(f.as_os_str()).collect()).collect();
        formats.push((CF_HDROP, logic::to_files(&names)));
    }
    if let Some(t) = &d.text {
        formats.push((CF_UNICODETEXT, text_bytes(t)));
    }
    unsafe {
        let data = Com::own(Box::into_raw(Box::new(Data { table: &DATA, count: Cell::new(1), formats })) as P).unwrap();
        let mut done = 0;
        // Without a source of our own, the shell brings one that works like everywhere else.
        ok("drag", SHDoDragDrop(hwnd, data.ptr(), std::ptr::null_mut(), DROPEFFECT_COPY, &mut done))
    }
}
