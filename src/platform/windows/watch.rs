//! Changes in a folder and everything in it.

use super::wide;
use crate::files::Watching;
use std::{io::{Error, Result}, os::windows::ffi::OsStringExt, path::{Path, PathBuf}, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::*,
    System::{IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED}, Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects}},
};

struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn watch(folder: &Path, on: &Watching, tell: &mut dyn FnMut(Vec<PathBuf>)) -> Result<()> {
    let own = |h: HANDLE| if h.is_null() || h == INVALID_HANDLE_VALUE { Err(Error::last_os_error()) } else { Ok(Handle(h)) };
    let name = wide(&folder.to_string_lossy());
    let dir = own(unsafe {
        CreateFileW(name.as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, null_mut())
    })?;
    let news = own(unsafe { CreateEventW(null(), 1, 0, null()) })?;
    let wake = std::sync::Arc::new(own(unsafe { CreateEventW(null(), 1, 0, null()) })?);
    let w = wake.clone();
    on.wake_with(Some(Box::new(move || unsafe { _ = SetEvent(w.0) })));
    // Aligned as Windows wants it, and no larger than what a network folder can answer.
    let mut buffer = vec![0u32; 15 << 10];
    let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let mut cx: OVERLAPPED = unsafe { std::mem::zeroed() };
    cx.hEvent = news.0;
    let ask = |cx: &mut OVERLAPPED, b: &mut Vec<u32>| match unsafe { ReadDirectoryChangesW(dir.0, b.as_mut_ptr().cast(), (b.len() * 4) as u32, 1, what, null_mut(), cx, None) } {
        0 => Err(Error::last_os_error()),
        _ => Ok(()),
    };
    ask(&mut cx, &mut buffer)?;
    tell(vec![]);
    let (mut all, mut lost) = (vec![], false);
    let end = loop {
        if on.over() {
            break Ok(());
        }
        let both = [news.0, wake.0];
        let wait = if all.is_empty() && !lost { INFINITE } else { 30 };
        match unsafe { WaitForMultipleObjects(2, both.as_ptr(), 0, wait) } {
            WAIT_OBJECT_0 => {
                let mut n = 0;
                if unsafe { GetOverlappedResult(dir.0, &cx, &mut n, 0) } == 0 {
                    break Err(Error::last_os_error());
                }
                // Nothing in it: there was more than fits.
                lost |= n == 0;
                let words: &[u16] = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), n as usize / 2) };
                let mut at = 0;
                while !words.is_empty() {
                    // Next entry, action, length of the name in bytes, the name.
                    let long = |i: usize| words[at + i] as usize | (words[at + i + 1] as usize) << 16;
                    let name = PathBuf::from(std::ffi::OsString::from_wide(&words[at + 6..at + 6 + long(4) / 2]));
                    if !name.parent().is_some_and(|p| p.iter().any(|n| n.to_string_lossy().starts_with('.'))) {
                        all.push(folder.join(name));
                    }
                    if long(0) == 0 {
                        break;
                    }
                    at += long(0) / 2;
                }
                if let Err(e) = ask(&mut cx, &mut buffer) {
                    break Err(e);
                }
            }
            WAIT_TIMEOUT => {
                all.sort();
                all.dedup();
                let news = std::mem::take(&mut all);
                tell(if std::mem::take(&mut lost) { vec![] } else { news });
            }
            _ => break Ok(()),
        }
    };
    on.wake_with(None);
    // Windows writes into the buffer until this is done.
    unsafe {
        CancelIoEx(dir.0, &cx);
        GetOverlappedResult(dir.0, &cx, &mut 0, 1);
    }
    end
}
