//! What Windows does around our windows: links, title bar, materials.

use super::wide;
use crate::app::Backdrop;
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::{CreateRectRgn, DeleteObject}},
        System::SystemInformation::OSVERSIONINFOW,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::w,
};

/// Starting a browser can take a while, so it happens elsewhere.
pub fn open_url(u: String) {
    std::thread::spawn(move || unsafe {
        ShellExecuteW(std::ptr::null_mut(), w!("open"), wide(&u).as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
    });
}

/// A title bar and material that suit the content, and corners for popups: round, unless they draw a shape of their own.
pub fn dress(hwnd: HWND, dark: bool, popup: Option<bool>) {
    let set = |what: i32, v: u32| unsafe { _ = DwmSetWindowAttribute(hwnd, what as u32, &v as *const u32 as _, 4) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    if let Some(own_shape) = popup {
        set(DWMWA_WINDOW_CORNER_PREFERENCE, if own_shape { DWMWCP_DONOTROUND } else { DWMWCP_ROUNDSMALL } as u32);
    }
}

fn build() -> u32 {
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    unsafe { RtlGetVersion(&mut v) };
    v.dwBuildNumber
}

/// Asks for a material behind the window. False if this Windows has none.
pub fn backdrop(hwnd: HWND, b: Backdrop) -> bool {
    let kind = match b {
        Backdrop::None => return false,
        Backdrop::Mica => DWMSBT_MAINWINDOW,
        Backdrop::MicaAlt => DWMSBT_TABBEDWINDOW,
        Backdrop::Acrylic => DWMSBT_TRANSIENTWINDOW,
    };
    // Windows 11 22H2. Older ones have to be asked in ways Microsoft never documented.
    build() >= 22621 && unsafe { DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32, &kind as *const i32 as _, 4) } >= 0
}

/// Makes Windows look at the alpha of what the window shows. Blurring an empty area is the way to say that.
pub fn see_through(hwnd: HWND) {
    unsafe {
        let nowhere = CreateRectRgn(0, 0, -1, -1);
        let b = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: 1, hRgnBlur: nowhere, fTransitionOnMaximized: 0 };
        DwmEnableBlurBehindWindow(hwnd, &b);
        DeleteObject(nowhere);
    }
}
