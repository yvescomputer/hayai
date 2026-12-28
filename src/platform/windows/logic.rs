//! The parts of the Windows backend that need no Windows: DPI maths, hit testing, keys, wheel.
//! Compiled for tests on every system.

use crate::{
    app::{Place, Side},
    base::*,
    input::*,
    ui::Align,
};

// ---- Sizes ----

pub const BASE_DPI: u32 = 96;

/// Physical size of a logical length. No screen comes near the limits, which leave room to add a few of them.
pub fn px(v: f32, dpi: u32) -> i32 {
    (v * dpi as f32 / BASE_DPI as f32).round().clamp(-1e8, 1e8) as i32
}

/// Where a popup of this size goes: on the side it asked for, on the other one when only that has room, and always
/// inside the work area. All in physical pixels on screen; rectangles are x0 y0 x1 y1.
pub fn place_popup(a: [i32; 4], p: &Place, gap: i32, size: (i32, i32), work: [i32; 4]) -> (i32, i32) {
    // Before or after the anchor along one axis, given the room there is on both sides.
    let beside = |after: bool, (a0, a1): (i32, i32), len: i32, (lo, hi): (i32, i32)| {
        let (before_room, after_room) = (a0 - gap - lo, hi - a1 - gap);
        let after = if after { len <= after_room || after_room >= before_room } else { len > before_room && after_room > before_room };
        if after { a1 + gap } else { a0 - gap - len }
    };
    let along = |(a0, a1): (i32, i32), len: i32| match p.align {
        Align::Center => (a0 + a1 - len) / 2,
        Align::End => a1 - len,
        _ => a0,
    };
    let fit = |v: i32, len: i32, lo: i32, hi: i32| v.min(hi - len).max(lo);
    let ((ax, ay), (wx, wy)) = (((a[0], a[2]), (a[1], a[3])), ((work[0], work[2]), (work[1], work[3])));
    let (x, y) = match p.side {
        Side::Below | Side::Above => (along(ax, size.0), beside(p.side == Side::Below, ay, size.1, wy)),
        Side::Left | Side::Right => (beside(p.side == Side::Right, ax, size.0, wx), along(ay, size.1)),
    };
    (fit(x, size.0, wx.0, wx.1), fit(y, size.1, wy.0, wy.1))
}

// ---- Colours ----

/// Windows writes colours as blue, green, red.
pub fn color_ref(c: u32) -> Color {
    rgb((c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF)
}
pub fn is_dark(c: Color) -> bool {
    let [r, g, b, _] = c.f();
    r * 0.3 + g * 0.59 + b * 0.11 < 0.5
}

// ---- What the clipboard and drag and drop carry ----

/// A list of files: a header of 20 bytes, then names, each ending in 0, and one more 0.
pub fn to_files(names: &[Vec<u16>]) -> Vec<u8> {
    let mut b = vec![0u8; 20];
    b[0] = 20; // where the names start
    b[16] = 1; // in UTF-16
    for u in names.iter().flat_map(|n| n.iter().chain([&0])).chain([&0]) {
        b.extend(u.to_le_bytes());
    }
    b
}
pub fn files_from(b: &[u8]) -> Vec<Vec<u16>> {
    let word = |at: usize| b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let names = b.get(word(0) as usize..).unwrap_or(&[]);
    let units: Vec<u16> = if word(16) != 0 {
        names.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect()
    } else {
        names.iter().map(|c| *c as u16).collect() // programs from the last century
    };
    units.split(|u| *u == 0).take_while(|n| !n.is_empty()).map(|n| n.to_vec()).collect()
}

/// Windows' own kind of picture (a `BITMAPV5HEADER` and its pixels) from straight RGBA.
#[cfg(any(test, feature = "images"))]
pub fn to_dib(w: u32, h: u32, px: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 124];
    let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 124);
    put(4, w);
    put(8, h); // from the bottom up, which is what every program can read
    put(12, 1 | 32 << 16);
    put(16, 3); // the masks below say where the colours are
    put(20, px.len() as u32);
    for (i, m) in [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000].into_iter().enumerate() {
        put(40 + i * 4, m);
    }
    put(56, 0x7352_4742); // sRGB
    put(108, 4);
    for row in px.chunks_exact((w as usize * 4).max(1)).rev() {
        b.extend(row.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    b
}

/// Straight RGBA from such a picture, for the kinds programs put on the clipboard today: 24 and 32 bits.
#[cfg(any(test, feature = "images"))]
pub fn from_dib(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().unwrap()));
    let (header, w, h, bits, kind) = (word(0)? as usize, word(4)?, word(8)? as i32, word(12)? >> 16, word(16)?);
    let (up, h) = (h > 0, h.unsigned_abs());
    if w == 0 || h == 0 || w as u64 * h as u64 > 1 << 28 || !matches!((bits, kind), (24, 0) | (32, 0 | 3)) {
        return None;
    }
    let masks = if kind == 3 { [word(40)?, word(44)?, word(48)?, if header >= 56 { word(52)? } else { 0 }] } else { [0xFF_0000, 0xFF00, 0xFF, 0] };
    // Old headers keep the masks behind themselves.
    let start = header + if kind == 3 && header == 40 { 12 } else { 0 };
    let (step, stride) = (bits as usize / 8, (w as usize * bits as usize).div_ceil(32) * 4);
    let data = b.get(start..start.checked_add(stride * h as usize)?)?;
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let row = &data[if up { h as usize - 1 - y } else { y } * stride..];
        for p in row[..w as usize * step].chunks_exact(step) {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p.get(3).copied().unwrap_or(0)]);
            let c = |m: u32| if m == 0 { 255 } else { ((v & m) >> m.trailing_zeros()) as u8 };
            out.extend([c(masks[0]), c(masks[1]), c(masks[2]), c(masks[3])]);
        }
    }
    // Many programs leave the fourth byte at 0 and mean a solid picture.
    if out.iter().skip(3).step_by(4).all(|a| *a == 0) {
        out.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    Some((w, h, out))
}

/// Text that is there already, for input methods (a `RECONVERTSTRING`): all of it, and what is selected.
pub fn reconvert(text: &str, cursor: usize, anchor: usize) -> Vec<u8> {
    let units = |to: usize| text[..text.floor_char_boundary(to)].encode_utf16().count() as u32;
    let (a, b) = (units(cursor.min(anchor)), units(cursor.max(anchor)));
    let all: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let (n, at) = (all.len() as u32 - 1, 32);
    let head = [at + all.len() as u32 * 2, 0, n, at, b - a, a * 2, b - a, a * 2];
    head.iter().flat_map(|v| v.to_le_bytes()).chain(all.iter().flat_map(|u| u.to_le_bytes())).collect()
}

/// How the file dialog wants endings: `*.png;*.jpg`.
pub fn pattern(endings: &[String]) -> String {
    let one = |e: &String| if e == "*" { "*.*".to_string() } else { format!("*.{e}") };
    endings.iter().map(one).collect::<Vec<_>>().join(";")
}

// ---- Hit testing for windows that draw their own title bar ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Client,
    Caption,
    Minimize,
    Maximize,
    Close,
    Top,
    TopLeft,
    TopRight,
}

/// `at` and `size` in client pixels. `edge` is how thick the resize border at the top is, 0 for none.
/// The other three edges are real window borders and never get here. Later zones lie on top.
pub fn hit(at: (i32, i32), size: (i32, i32), edge: i32, zones: &[(Hit, [i32; 4])]) -> Hit {
    let (x, y) = at;
    if y < edge {
        // Corners are easier to grab than the edge between them.
        return if x < edge * 2 { Hit::TopLeft } else if x >= size.0 - edge * 2 { Hit::TopRight } else { Hit::Top };
    }
    let inside = |r: &[i32; 4]| x >= r[0] && y >= r[1] && x < r[2] && y < r[3];
    zones.iter().rev().find(|z| inside(&z.1)).map_or(Hit::Client, |z| z.0)
}

// ---- Keyboard ----

/// The keys that mean the same on every layout.
pub fn named_key(vk: u32) -> Option<Key> {
    Some(match vk {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2D => Key::Insert,
        0x2E => Key::Delete,
        0x70..=0x87 => Key::F((vk - 0x6F) as u8),
        _ => return None,
    })
}

/// `plain` is what the key types without modifiers on the current layout (None for dead or silent keys).
pub fn key(vk: u32, plain: Option<char>, mods: Mods) -> Key {
    if let Some(k) = named_key(vk) {
        return k;
    }
    // On layouts such as Russian or Greek, Ctrl+C still means the key that has a C on Latin ones,
    // which is exactly what the virtual key code of letters and digits is.
    let latin = matches!(vk, 0x30..=0x39 | 0x41..=0x5A).then(|| (vk as u8 as char).to_ascii_lowercase());
    match plain {
        Some(c) if c.is_ascii() || !(mods.ctrl || mods.meta) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
        _ => latin.map_or(Key::Other(vk), Key::Char),
    }
}

/// AltGr reaches us as Ctrl+Alt. When it typed something, it was not a shortcut.
pub fn without_alt_gr(mods: Mods, typed: bool) -> Mods {
    if typed && mods.ctrl && mods.alt { Mods { ctrl: false, alt: false, ..mods } } else { mods }
}

/// Puts UTF-16 units together and leaves out control characters (Ctrl+A sends 1, Backspace 8, and so on).
pub fn typed(units: &[u16]) -> Option<String> {
    let s: String = char::decode_utf16(units.iter().copied()).filter_map(|c| c.ok()).filter(|c| !c.is_control()).collect();
    (!s.is_empty()).then_some(s)
}

/// Byte position in the UTF-8 text for a position counted in UTF-16 units.
pub fn utf8_at(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    text.len()
}

/// The clause being converted in an IME composition, from one attribute per UTF-16 unit
/// (1 and 3 are the converted and unconverted target), as a byte range.
pub fn target_clause(text: &str, attrs: &[u8]) -> Option<(usize, usize)> {
    let is = |a: &u8| matches!(a, 1 | 3);
    let from = attrs.iter().position(is)?;
    let to = attrs[from..].iter().position(|a| !is(a)).map_or(attrs.len(), |n| from + n);
    Some((utf8_at(text, from), utf8_at(text, to)))
}

pub fn to_crlf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\n', "\r\n")
}

// ---- Wheel and touchpad ----

/// How far one notch (120 units) scrolls, in logical pixels.
pub fn notch(lines: u32, page: f32) -> f32 {
    // u32::MAX is the user's setting "one screen at a time".
    if lines == u32::MAX { page * 0.9 } else { lines as f32 * 100.0 / 3.0 }
}

/// A pinch on a touchpad arrives as Ctrl+wheel; 120 units are a factor of 1.2.
pub fn pinch(delta: f32) -> f32 {
    1.2f32.powf(delta / 120.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_follow_the_monitor() {
        assert_eq!([96, 120, 144, 168, 192].map(|d| px(800.0, d)), [800, 1000, 1200, 1400, 1600]);
        assert_eq!(px(33.3, 144), 50);
    }

    #[test]
    fn popups_flip_and_stay_on_screen() {
        let work = [0, 0, 1000, 700];
        let at = |a, p: Place, size| place_popup(a, &p, p.gap as i32, size, work);
        let menu = Place::default();
        assert_eq!(at([100, 50, 200, 80], menu, (300, 200)), (100, 80));
        assert_eq!(at([100, 600, 200, 630], menu, (300, 200)), (100, 400), "no room below: above");
        assert_eq!(at([900, 50, 950, 80], menu, (300, 200)), (700, 80), "pushed back in from the right");
        assert_eq!(place_popup([-500, 50, -400, 80], &menu, 0, (300, 200), [-1000, 0, 0, 700]), (-500, 80), "screens left of the main one");
        assert_eq!(at([0, 10, 10, 20], menu, (300, 900)), (0, 0), "taller than the screen: top wins");
        let tip = Place { side: Side::Above, align: Align::Center, gap: 6.0, ..menu };
        assert_eq!(at([100, 300, 200, 330], tip, (60, 30)), (120, 264));
        assert_eq!(at([100, 20, 200, 50], tip, (60, 30)), (120, 56), "no room above: below");
        let sub = Place { side: Side::Right, gap: 2.0, ..menu };
        assert_eq!(at([100, 300, 200, 330], sub, (300, 200)), (202, 300));
        assert_eq!(at([700, 300, 900, 330], sub, (300, 200)), (398, 300), "submenus open to the left at the edge");
        assert_eq!(at([700, 600, 900, 630], Place { side: Side::Left, align: Align::End, ..menu }, (300, 200)), (400, 430));
    }

    #[test]
    fn pictures_survive_the_clipboard() {
        let px: Vec<u8> = (0..2 * 3 * 4).map(|i| i as u8 * 9 + 5).collect();
        assert_eq!(from_dib(&to_dib(2, 3, &px)), Some((2, 3, px.clone())));
        // 24 bits, rows padded to four bytes, from the top down.
        let mut b = vec![0u8; 40];
        (b[0], b[4], b[12], b[14]) = (40, 1, 1, 24);
        b[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        b.extend([1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(from_dib(&b), Some((1, 2, vec![3, 2, 1, 255, 6, 5, 4, 255])));
        assert_eq!(from_dib(&b[..44]), None, "cut off");
        // A screenshot: 32 bits, the fourth byte unused.
        let mut b = vec![0u8; 40];
        (b[0], b[4], b[8], b[12], b[14]) = (40, 1, 1, 1, 32);
        b.extend([1, 2, 3, 0]);
        assert_eq!(from_dib(&b), Some((1, 1, vec![3, 2, 1, 255])));
        assert_eq!(from_dib(&[]), None);
    }

    #[test]
    fn text_for_input_methods() {
        let b = reconvert("aü日本b", 3, 9);
        let v: Vec<u32> = b[..32].as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        assert_eq!(v, [32 + 12, 0, 5, 32, 2, 4, 2, 4]);
        assert_eq!((b.len(), &b[32..34]), (44, &[b'a', 0][..]));
        assert_eq!(reconvert("", 0, 0).len(), 34);
    }

    #[test]
    fn lists_of_files() {
        let names: Vec<Vec<u16>> = ["C:\\a b.txt", "D:\\ü\\日本.png"].iter().map(|n| n.encode_utf16().collect()).collect();
        assert_eq!(files_from(&to_files(&names)), names);
        assert_eq!(files_from(b""), Vec::<Vec<u16>>::new());
        assert_eq!(pattern(&["png".into(), "jpg".into()]), "*.png;*.jpg");
        assert_eq!(pattern(&["*".into()]), "*.*");
    }

    #[test]
    fn colours() {
        assert_eq!(color_ref(0xFF_D47800), rgb(0x0078D4));
        assert!(is_dark(rgb(0x202020)) && !is_dark(rgb(0xF3F3F3)));
    }

    #[test]
    fn title_bar_zones() {
        let z = [(Hit::Caption, [0, 0, 1000, 48]), (Hit::Client, [100, 8, 200, 40]), (Hit::Minimize, [850, 0, 900, 48]), (Hit::Maximize, [900, 0, 950, 48]), (Hit::Close, [950, 0, 1000, 48])];
        let at = |x, y| hit((x, y), (1000, 700), 8, &z);
        assert_eq!(at(400, 20), Hit::Caption);
        assert_eq!(at(150, 20), Hit::Client, "a button in the title bar");
        assert_eq!((at(860, 20), at(910, 20)), (Hit::Minimize, Hit::Maximize));
        assert_eq!(at(999, 30), Hit::Close);
        assert_eq!(at(910, 3), Hit::Top, "the resize edge wins");
        assert_eq!((at(3, 3), at(990, 3)), (Hit::TopLeft, Hit::TopRight));
        assert_eq!(at(400, 300), Hit::Client);
        assert_eq!(hit((910, 0), (1000, 700), 0, &z), Hit::Maximize, "maximised: reachable at the very edge of the screen");
    }

    #[test]
    fn keys_and_layouts() {
        let (none, ctrl) = (Mods::default(), Mods { ctrl: true, ..Default::default() });
        assert_eq!(key(0x41, Some('a'), none), Key::Char('a'));
        assert_eq!(key(0x5A, Some('y'), none), Key::Char('y'), "the layout decides, not the code");
        assert_eq!(key(0x43, Some('с'), none), Key::Char('с'), "Cyrillic es");
        assert_eq!(key(0x43, Some('с'), ctrl), Key::Char('c'), "Ctrl+C on a Russian layout");
        assert_eq!(key(0xBA, Some('ü'), none), Key::Char('ü'));
        assert_eq!(key(0xDC, None, none), Key::Other(0xDC), "a dead key");
        assert_eq!((key(0x70, None, none), key(0x87, None, none)), (Key::F(1), Key::F(24)));
        assert_eq!(key(0x20, Some(' '), none), Key::Space);
        let alt_gr = Mods { ctrl: true, alt: true, shift: true, meta: false };
        assert_eq!(without_alt_gr(alt_gr, true), Mods { shift: true, ..Default::default() });
        assert_eq!(without_alt_gr(alt_gr, false), alt_gr);
    }

    #[test]
    fn text_from_utf16() {
        assert_eq!(typed(&[1]), None);
        assert_eq!(typed(&"é😀".encode_utf16().collect::<Vec<_>>()).as_deref(), Some("é😀"));
        assert_eq!([0, 1, 2, 4, 9].map(|u| utf8_at("aé😀b", u)), [0, 1, 3, 7, 8]);
        assert_eq!(target_clause("日本語", &[2, 1, 1]), Some((3, 9)));
        assert_eq!(target_clause("にほん", &[0, 0, 0]), None);
        assert_eq!(to_crlf("a\nb\r\nc"), "a\r\nb\r\nc");
    }

    #[test]
    fn wheel_follows_the_users_setting() {
        assert_eq!(notch(3, 800.0), 100.0);
        assert_eq!(notch(u32::MAX, 800.0), 720.0);
        assert!((pinch(120.0) - 1.2).abs() < 1e-6 && (pinch(-120.0) * 1.2 - 1.0).abs() < 1e-6);
    }

    /// Other programs may put anything on the clipboard, and apps ask for anything.
    #[test]
    fn odd_input_is_harmless() {
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let mut b = to_dib(3, 2, &[7; 24]);
            for _ in 0..d(5) {
                let at = d(56);
                b[at] = [0, 1, 24, 32, 40, 124, 128, 255][d(8)];
            }
            b.truncate(d(b.len() + 1));
            if let Some((w, h, px)) = from_dib(&b) {
                assert_eq!(px.len(), w as usize * h as usize * 4);
            }
            let noise: Vec<u8> = (0..d(60)).map(|_| d(5) as u8 * 20).collect();
            files_from(&noise);
            let text = ["", "aü日本b", "😀😀", "\0"][d(4)];
            let r = reconvert(text, d(20), d(20));
            assert_eq!(r.len(), 34 + text.encode_utf16().count() * 2);
            let far = |v: usize| [f32::MIN, -1e9, -3.0, 0.0, 500.0, 1e9, f32::INFINITY, f32::NAN][v];
            let a = [0; 4].map(|_| px(far(d(8)), 144));
            let p = Place { side: [Side::Above, Side::Below, Side::Left, Side::Right][d(4)], align: [Align::Start, Align::Center, Align::End][d(3)], ..Default::default() };
            let (x, y) = place_popup(a, &p, px(far(d(8)), 96), (300, 200), [0, 0, 1000, 700]);
            assert!((0..=700).contains(&x) && (0..=500).contains(&y));
        }
    }
}
