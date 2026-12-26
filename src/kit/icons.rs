//! The few icons components need, as path data in a 24 by 24 box. For more, bring your own set: `icon()` takes any svg.

/// Lines drawn with round ends.
macro_rules! line {
    ($w:literal, $d:literal) => {
        concat!("<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"", $w, "\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"", $d, "\"/></svg>")
    };
}
pub const CHECK: &str = line!("3", "M5 12.6l4.6 4.6L19 7.4");
pub const MINUS: &str = line!("2", "M5.5 12h13");
pub const PLUS: &str = line!("2", "M12 5.5v13M5.5 12h13");
pub const CLOSE: &str = line!("2", "M7 7l10 10M17 7L7 17");
pub const SEARCH: &str = line!("2", "M11 18.2a7.2 7.2 0 1 0 0-14.4 7.2 7.2 0 0 0 0 14.4zM16.2 16.2L20.4 20.4");
pub const DOWN: &str = line!("2", "M7 10l5 5 5-5");
pub const UP: &str = line!("2", "M7 14l5-5 5 5");
/// Up and down: something can be chosen here.
pub const CHOOSE: &str = line!("2", "M8 9.4L12 5.4l4 4M8 14.6l4 4 4-4");
pub const RIGHT: &str = line!("2", "M10 7l5 5-5 5");
pub const LEFT: &str = line!("2", "M14 7l-5 5 5 5");
pub const MORE: &str = line!("2.6", "M6 12h.01M12 12h.01M18 12h.01");
/// A circle around a tick, an i, and a triangle around an exclamation mark, for messages.
pub const DONE: &str = line!("2", "M12 20.500a8.500 8.500 0 1 0 0-17 8.500 8.500 0 0 0 0 17zM8.300 12.300l2.600 2.600 4.800-5.200");
pub const INFO: &str = line!("2", "M12 20.500a8.500 8.500 0 1 0 0-17 8.500 8.500 0 0 0 0 17zM12 11.300v4.700M12 8.100h.01");
pub const WARN: &str = line!("2", "M10.500 4.900L3.300 17.400A1.700 1.700 0 0 0 4.800 20h14.400a1.700 1.700 0 0 0 1.500-2.600L13.500 4.900a1.700 1.700 0 0 0-3 0zM12 9.500v4M12 16.700h.01");
pub const CALENDAR: &str = line!("2", "M6.500 5.500h11a2.500 2.500 0 0 1 2.500 2.500v9.500a2.500 2.500 0 0 1-2.500 2.500h-11A2.500 2.500 0 0 1 4 17.500V8a2.500 2.500 0 0 1 2.500-2.500zM4 10.500h16M8.500 3.500v4M15.500 3.500v4");
pub const UPLOAD: &str = line!("2", "M12 15.500v-11M7.500 8.800L12 4.300l4.500 4.500M4.500 15.500v2.500a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-2.500");
pub const FOLDER: &str = line!("2", "M3.500 7.500a2 2 0 0 1 2-2h3.700l2.300 2.500h7a2 2 0 0 1 2 2v6.500a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z");
pub const FILE: &str = line!("2", "M7 3.500h6.500L18.500 8.500v10a2 2 0 0 1-2 2H7.500a2 2 0 0 1-2-2v-13a2 2 0 0 1 2-2zM13.500 3.500v5h5");
pub const ARROW: &str = line!("2", "M5 12h14M13 6l6 6-6 6");
/// Leads out of the app.
pub const OUT: &str = line!("2", "M8 16L17 7M9.5 7H17v7.5");
pub const TRASH: &str = line!("2", "M4.5 7h15M9.5 7V4.5h5V7M6.5 7l.8 12.5h9.4L17.5 7M10.3 11v5M13.7 11v5");
pub const HEART: &str = line!("2", "M12 19.5C7 16 4 13 4 9.300A4.200 4.200 0 0 1 12 7.500 4.200 4.200 0 0 1 20 9.300C20 13 17 16 12 19.5z");
