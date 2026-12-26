//! Cursor themes, for desktops that leave the pointer's picture to the app.

use crate::scene::Cursor;
use std::path::PathBuf;

/// Names in cursor themes, new and old.
fn names(c: Cursor) -> [&'static str; 2] {
    match c {
        Cursor::Arrow | Cursor::Hidden => ["default", "left_ptr"],
        Cursor::Hand => ["pointer", "hand2"],
        Cursor::Text => ["text", "xterm"],
        Cursor::Grab => ["grab", "openhand"],
        Cursor::Grabbing => ["grabbing", "closedhand"],
        Cursor::ResizeH => ["ew-resize", "sb_h_double_arrow"],
        Cursor::ResizeV => ["ns-resize", "sb_v_double_arrow"],
        Cursor::ResizeNwse => ["nwse-resize", "bottom_right_corner"],
        Cursor::ResizeNesw => ["nesw-resize", "bottom_left_corner"],
        Cursor::Crosshair => ["crosshair", "cross"],
        Cursor::NotAllowed => ["not-allowed", "crossed_circle"],
        Cursor::Move => ["move", "fleur"],
        Cursor::Wait => ["wait", "watch"],
        Cursor::Progress => ["progress", "left_ptr_watch"],
        Cursor::Help => ["help", "question_arrow"],
        Cursor::Copy => ["copy", "dnd-copy"],
        Cursor::ZoomIn => ["zoom-in", "zoom_in"],
        Cursor::ZoomOut => ["zoom-out", "zoom_out"],
    }
}

/// A picture from a cursor theme: ARGB with premultiplied alpha.
pub(super) struct Picture {
    pub w: u32,
    pub h: u32,
    pub hot: (u32, u32),
    pub pixels: Vec<u8>,
}

pub fn edge_cursor(e: crate::scene::Edge) -> Cursor {
    use crate::scene::Edge::*;
    match e {
        Top | Bottom => Cursor::ResizeV,
        Left | Right => Cursor::ResizeH,
        TopLeft | BottomRight => Cursor::ResizeNwse,
        TopRight | BottomLeft => Cursor::ResizeNesw,
    }
}

/// The picture for a cursor, about `px` pixels high. The user's theme is `theme`, unless the environment names one.
pub(super) fn picture(c: Cursor, px: u32, theme: Option<&str>) -> Option<Picture> {
    names(c).iter().find_map(|n| load(n, px, theme)).or_else(|| load("left_ptr", px, theme))
}

/// Looks through the user's theme, the themes it builds on, and the usual ones.
fn load(name: &str, px: u32, theme: Option<&str>) -> Option<Picture> {
    let env = |v: &str| std::env::var(v).ok().filter(|v| !v.is_empty());
    let home = env("HOME").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = vec![env("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")).into(), format!("{home}/.icons").into()];
    dirs[0].push("icons");
    dirs.extend(env("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into()).split(':').map(|d| PathBuf::from(d).join("icons")));
    let mut themes: Vec<String> = env("XCURSOR_THEME").or(theme.map(String::from)).into_iter().chain(["default", "Adwaita", "breeze_cursors"].map(String::from)).collect();
    let mut i = 0;
    while i < themes.len() && i < 32 {
        let theme = themes[i].clone();
        for d in &dirs {
            if let Some(p) = std::fs::read(d.join(&theme).join("cursors").join(name)).ok().and_then(|b| parse(&b, px)) {
                return Some(p);
            }
            let index = std::fs::read_to_string(d.join(&theme).join("index.theme")).unwrap_or_default();
            let parents = index.lines().filter_map(|l| l.strip_prefix("Inherits")).flat_map(|l| l.trim_start_matches([' ', '=']).split([',', ';'])).map(str::trim);
            for (n, parent) in parents.enumerate() {
                if !themes.iter().any(|t| t == parent) {
                    themes.insert((i + 1 + n).min(themes.len()), parent.into());
                }
            }
        }
        i += 1;
    }
    None
}

/// Reads the first frame in the size closest to `px` out of an Xcursor file.
fn parse(b: &[u8], px: u32) -> Option<Picture> {
    let n = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if b.get(..4)? != b"Xcur" {
        return None;
    }
    let (start, count) = (n(4)? as usize, n(12)?.min(4096) as usize);
    let mut best: Option<(u32, usize)> = None;
    for i in 0..count {
        let e = start + i * 12;
        let (kind, size, at) = (n(e)?, n(e + 4)?, n(e + 8)? as usize);
        if kind == 0xFFFD_0002 && best.is_none_or(|(s, _)| size.abs_diff(px) < s.abs_diff(px)) {
            best = Some((size, at));
        }
    }
    let at = best?.1;
    let (w, h) = (n(at + 16)?, n(at + 20)?);
    if w > 1024 || h > 1024 {
        return None;
    }
    let pixels = b.get(at + 36..at + 36 + (w * h * 4) as usize)?.to_vec();
    Some(Picture { w, h, hot: (n(at + 24)?.min(w), n(at + 28)?.min(h)), pixels })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_files() {
        // Two sizes, 2x2 and 1x1 pixels.
        let word = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let mut f = b"Xcur".to_vec();
        f.extend(word(&[16, 0x10000, 2, 0xFFFD0002, 48, 40, 0xFFFD0002, 24, 92]));
        f.extend(word(&[36, 0xFFFD0002, 48, 1, 2, 2, 1, 0, 50, 1, 2, 3, 4]));
        f.extend(word(&[36, 0xFFFD0002, 24, 1, 1, 1, 0, 0, 50, 9]));
        let p = parse(&f, 40).unwrap();
        assert_eq!((p.w, p.h, p.hot, p.pixels.len()), (2, 2, (1, 0), 16));
        assert_eq!(parse(&f, 10).unwrap().pixels, [9, 0, 0, 0]);
        assert!(parse(&f[..90], 40).is_none());
        // Broken in any way.
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let mut f = f.clone();
            for _ in 0..1 + d(4) {
                let at = d(f.len());
                f[at] = [0, 1, 12, 0x7F, 0xFF][d(5)];
            }
            f.truncate(d(f.len() * 2));
            if let Some(p) = parse(&f, d(100) as u32) {
                assert_eq!(p.pixels.len(), p.w as usize * p.h as usize * 4);
                assert!(p.hot.0 <= p.w && p.hot.1 <= p.h);
            }
        }
    }
}
