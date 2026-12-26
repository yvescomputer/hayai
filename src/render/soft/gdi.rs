//! Shows a software picture in a window on Windows.

use std::{ffi::c_void, sync::Mutex};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*};

/// Windows forgot what these windows look like and asked for all of it.
static LOST: Mutex<Vec<usize>> = Mutex::new(vec![]);

pub fn lost(hwnd: HWND) {
    let mut all = LOST.lock().unwrap();
    if !all.contains(&(hwnd as usize)) {
        all.push(hwnd as usize);
    }
}

/// A bitmap both we and Windows can reach: drawn into directly, then copied to the window.
pub struct Bitmap {
    pub hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pub px: *mut u32,
    /// The system draws the background.
    pub empty: bool,
}

impl Bitmap {
    pub fn new(hwnd: *mut c_void, empty: bool, w: i32, h: i32) -> Result<Bitmap, String> {
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w.max(1), biHeight: -h.max(1), // from the top down
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut px = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut px, std::ptr::null_mut(), 0);
            if bitmap.is_null() || px.is_null() {
                DeleteDC(dc);
                return Err("no memory for the window's picture".into());
            }
            Ok(Bitmap { hwnd, dc, bitmap, before: SelectObject(dc, bitmap), px: px as *mut u32, empty })
        }
    }

    /// Whether all of it has to be shown again.
    pub fn was_lost(&self) -> bool {
        let mut all = LOST.lock().unwrap();
        let before = all.len();
        all.retain(|w| *w != self.hwnd as usize);
        all.len() < before
    }

    /// Copies an area (x0 y0 x1 y1) to the window. Alpha goes along, for windows that show what is behind them.
    pub fn show(&self, a: [i32; 4]) {
        unsafe {
            let to = GetDC(self.hwnd);
            BitBlt(to, a[0], a[1], a[2] - a[0], a[3] - a[1], self.dc, a[0], a[1], SRCCOPY);
            ReleaseDC(self.hwnd, to);
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
