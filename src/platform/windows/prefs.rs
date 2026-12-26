//! What the user chose in Windows' settings.

use super::logic;
use crate::{
    base::Color,
    system::{Prefs, Theme},
};
use std::sync::{Arc, Mutex};
use windows_sys::{
    Win32::{
        Graphics::Gdi::*,
        System::Registry::*,
        UI::{Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW}, WindowsAndMessaging::*},
    },
    core::w,
};

const PERSONALIZE: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// Who wants to know, and what they know already.
static ASKED: Mutex<Option<(fn(Prefs), Prefs)>> = Mutex::new(None);

static LOOK: Mutex<Option<(bool, bool, bool)>> = Mutex::new(None);

pub(crate) fn preferences(report: fn(Prefs)) -> Prefs {
    let p = read();
    *ASKED.lock().unwrap() = Some((report, p.clone()));
    p
}

/// Windows said that some setting changed. It says so often, and rarely which one.
pub fn changed() {
    let known = *LOOK.lock().unwrap();
    let now = smoothing();
    if known.is_some_and(|k| k != now) {
        *LOOK.lock().unwrap() = Some(now);
        crate::app::post(|| crate::ui::ui(|u| u.text.ask_look()));
    }
    if let Some((report, known)) = &mut *ASKED.lock().unwrap() {
        let p = read();
        if p != *known {
            *known = p.clone();
            report(p);
        }
    }
}

fn setting(path: *const u16, name: *const u16) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as _, &mut n) };
    (r == 0).then_some(v)
}

/// Whether materials may let anything through.
pub(crate) fn transparency() -> bool {
    setting(PERSONALIZE, w!("EnableTransparency")) != Some(0)
}

fn parameter<T: Copy>(what: u32, size: u32, mut v: T) -> Option<T> {
    (unsafe { SystemParametersInfoW(what, size, &mut v as *mut T as _, 0) } != 0).then_some(v)
}

fn read() -> Prefs {
    let contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let high_contrast = parameter(SPI_GETHIGHCONTRAST, contrast.cbSize, contrast).is_some_and(|c| c.dwFlags & HCF_HIGHCONTRASTON != 0);
    let light = setting(PERSONALIZE, w!("AppsUseLightTheme"));
    // High contrast has its own few colours, which apps should then use for everything.
    let theme = high_contrast.then(|| {
        let c = |i| logic::color_ref(unsafe { GetSysColor(i) });
        let names = [
            ("background", COLOR_WINDOW), ("foreground", COLOR_WINDOWTEXT), ("accent", COLOR_HIGHLIGHT), ("selection", COLOR_HIGHLIGHT),
            ("selected_foreground", COLOR_HIGHLIGHTTEXT), ("muted", COLOR_GRAYTEXT), ("link", COLOR_HOTLIGHT), ("button", COLOR_BTNFACE), ("button_foreground", COLOR_BTNTEXT),
        ];
        let colors: Vec<(String, Color)> = names.map(|(n, i)| (n.to_string(), c(i))).into();
        Arc::new(Theme { dark: logic::is_dark(colors[0].1), colors, settings: vec![] })
    });
    Prefs {
        dark: theme.as_ref().map_or(light == Some(0), |t| t.dark),
        accent: setting(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")).map(logic::color_ref),
        high_contrast,
        reduced_motion: parameter(SPI_GETCLIENTAREAANIMATION, 0, 1i32) == Some(0),
        text_scale: setting(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor")).map_or(1.0, |v| v.clamp(100, 225) as f32 / 100.0),
        theme,
        corners: None,
    }
}

/// How the user wants letters smoothed: whether at all, whether with the coloured stripes of the pixels, and
/// whether those run red, green, blue.
pub(crate) fn smoothing() -> (bool, bool, bool) {
    let get = |what| parameter(what, 0, 0u32);
    let on = get(SPI_GETFONTSMOOTHING) != Some(0);
    let clear_type = get(SPI_GETFONTSMOOTHINGTYPE) == Some(FE_FONTSMOOTHINGCLEARTYPE);
    let look = (on, clear_type, get(SPI_GETFONTSMOOTHINGORIENTATION) != Some(FE_FONTSMOOTHINGORIENTATIONBGR));
    LOOK.lock().unwrap().get_or_insert(look);
    look
}
