//! Text and pictures on the clipboard, and the memory they travel in.

use super::{logic, wide};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{DataExchange::*, Memory::*, Ole::*},
    },
    core::w,
};

/// The clipboard belongs to one program at a time; others hold it for a moment only.
fn clipboard<T>(hwnd: HWND, f: impl FnOnce() -> Option<T>) -> Option<T> {
    unsafe {
        for _ in 0..10 {
            if OpenClipboard(hwnd) != 0 {
                let r = f();
                CloseClipboard();
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        None
    }
}

/// Memory of the kind Windows passes between programs.
pub fn global(bytes: &[u8]) -> HGLOBAL {
    unsafe {
        let m = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        let p = GlobalLock(m) as *mut u8;
        if p.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(m);
        m
    }
}

/// What is in such memory. It can be a little longer than what was put there.
pub unsafe fn bytes(m: HGLOBAL) -> Option<Vec<u8>> {
    unsafe {
        let p = GlobalLock(m) as *const u8;
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, GlobalSize(m)).to_vec();
        GlobalUnlock(m);
        Some(all)
    }
}

pub fn text_bytes(t: &str) -> Vec<u8> {
    wide(&logic::to_crlf(t)).iter().flat_map(|u| u.to_le_bytes()).collect()
}

pub fn text_from(b: &[u8]) -> String {
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&u).replace("\r\n", "\n")
}

/// Replaces what is there with the same thing in several formats, best first.
fn put(hwnd: HWND, all: &[(u32, Vec<u8>)]) {
    clipboard(hwnd, || unsafe {
        EmptyClipboard();
        for (format, b) in all {
            // Afterwards the memory is the system's.
            let m = global(b);
            if !m.is_null() && SetClipboardData(*format, m).is_null() {
                GlobalFree(m);
            }
        }
        Some(())
    });
}

fn take(hwnd: HWND, format: u32) -> Option<Vec<u8>> {
    if unsafe { IsClipboardFormatAvailable(format) } == 0 {
        return None;
    }
    clipboard(hwnd, || unsafe { bytes(GetClipboardData(format)) })
}

pub fn copy_text(hwnd: HWND, t: &str) {
    put(hwnd, &[(CF_UNICODETEXT as u32, text_bytes(t))]);
}
pub fn paste_text(hwnd: HWND) -> Option<String> {
    take(hwnd, CF_UNICODETEXT as u32).map(|b| text_from(&b))
}

/// Files copied in Explorer.
pub fn paste_files(hwnd: HWND) -> Vec<std::path::PathBuf> {
    let list = take(hwnd, CF_HDROP as u32).unwrap_or_default();
    logic::files_from(&list).into_iter().map(|u| <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&u).into()).collect()
}

/// The name under which browsers, Office and most picture programs exchange png files.
fn png() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

pub fn copy_image(hwnd: HWND, file: &[u8]) {
    // For programs that only know Windows' own kind of picture. It makes the older ones of these itself.
    #[cfg(feature = "images")]
    let own = decode(file).map(|(w, h, px)| (CF_DIBV5 as u32, logic::to_dib(w, h, &px)));
    #[cfg(not(feature = "images"))]
    let own = None;
    put(hwnd, &[(png(), file.to_vec())].into_iter().chain(own).collect::<Vec<_>>());
}

/// The bytes of a png file.
pub fn paste_image(hwnd: HWND) -> Option<Vec<u8>> {
    if let Some(b) = take(hwnd, png()) {
        return Some(b);
    }
    #[cfg(feature = "images")]
    {
        // Windows offers this for every picture, a screenshot for example.
        let (w, h, px) = logic::from_dib(&take(hwnd, CF_DIBV5 as u32)?)?;
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_compression(png::Compression::Fast);
        e.write_header().and_then(|mut e| e.write_image_data(&px)).ok()?;
        Some(out)
    }
    #[cfg(not(feature = "images"))]
    None
}

/// Straight RGBA.
#[cfg(feature = "images")]
fn decode(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use png::ColorType::*;
    let mut d = png::Decoder::new(std::io::Cursor::new(file));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut px = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut px).ok()?;
    let px = &px[..i.buffer_size()];
    let px = match i.color_type {
        Rgba => px.to_vec(),
        Rgb => px.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        GrayscaleAlpha => px.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        Grayscale => px.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
        Indexed => return None,
    };
    Some((i.width, i.height, px))
}
