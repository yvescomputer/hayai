//! Reading picture files. Runs on worker threads: everything here only knows bytes.

use super::image::Fit;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) enum Data {
    Static(&'static [u8]),
    Shared(Arc<[u8]>),
    File(PathBuf),
    Pixels(u32, u32, Arc<[u8]>),
    /// Its own size, and what makes its pixels in any size.
    Drawn(u32, u32, Draw),
}
pub(crate) type Draw = Arc<dyn Fn(u32, u32) -> Vec<u8> + Send + Sync>;

/// How large it will be shown, in physical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Want {
    Box(u32, u32, Fit),
    /// At its own size, times the scale of the window.
    Natural(f32),
}

pub(crate) struct Decoded {
    /// Its own size, which `w` and `h` may be a fraction of.
    pub natural: (u32, u32),
    pub vector: bool,
    pub w: u32,
    pub h: u32,
    /// RGBA, multiplied by alpha.
    pub pixels: Arc<[u8]>,
}

/// Larger pictures are refused: decoding needs four bytes for each pixel.
const MOST_PIXELS: u64 = 200_000_000;
/// Textures larger than this do not work everywhere.
const MOST: u32 = 8192;
/// Drawings get no more pixels than this, enough for the largest screens. Someone who zooms in far sees softer lines.
const MOST_DRAWN: f32 = 24_000_000.0;

impl Want {
    /// Width and height of the whole picture as shown.
    pub fn shown(self, (w, h): (u32, u32)) -> (f32, f32) {
        let (w, h) = (w as f32, h as f32);
        match self {
            Want::Natural(s) => (w * s, h * s),
            Want::Box(bw, bh, Fit::Fill) => (bw as f32, bh as f32),
            Want::Box(bw, bh, fit) => {
                let (x, y) = (bw as f32 / w, bh as f32 / h);
                let k = if fit == Fit::Cover { x.max(y) } else { x.min(y) };
                (w * k, h * k)
            }
        }
    }
    /// The size worth having. Drawings are made in exactly the size shown. Photos are halved while they stay
    /// at least as large as shown, like the smaller copies a GPU keeps of a texture.
    pub fn size(self, natural: (u32, u32), vector: bool, more_halvings: u32) -> (u32, u32) {
        let s = self.shown(natural);
        if vector {
            let k = (MOST as f32 / s.0.max(s.1)).min((MOST_DRAWN / (s.0 * s.1)).sqrt()).min(1.0) / (1 << more_halvings) as f32;
            return (((s.0 * k).round() as u32).max(1), ((s.1 * k).round() as u32).max(1));
        }
        let at = |l: u32| (natural.0.div_ceil(1 << l), natural.1.div_ceil(1 << l));
        let mut l = 0;
        while l < 12 && (at(l).0.max(at(l).1) > MOST || at(l + 1).0 as f32 >= s.0 && at(l + 1).1 as f32 >= s.1) {
            l += 1;
        }
        at(l + more_halvings)
    }
}

/// Size of a picture without decoding it, and whether it is a drawing. None if that is unclear.
pub(crate) fn probe(b: &[u8]) -> Option<((u32, u32), bool)> {
    let be = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32);
    let le = |i: usize| Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32);
    let size = match kind(b)? {
        Kind::Png => (be(16)? << 16 | be(18)?, be(20)? << 16 | be(22)?),
        Kind::Webp => match b.get(12..16)? {
            b"VP8X" => (1 + (le(24)? | (*b.get(26)? as u32) << 16), 1 + (le(27)? | (*b.get(29)? as u32) << 16)),
            b"VP8 " => (le(26)? & 0x3FFF, le(28)? & 0x3FFF),
            b"VP8L" => {
                let v = le(21)? | le(23)? << 16;
                (1 + (v & 0x3FFF), 1 + (v >> 14 & 0x3FFF))
            }
            _ => return None,
        },
        Kind::Jpeg => {
            let (mut at, mut turned) = (2, false);
            loop {
                let (marker, len) = (be(at)?, be(at + 2)? as usize);
                match marker {
                    0xFFC0..=0xFFC3 | 0xFFC5..=0xFFC7 | 0xFFC9..=0xFFCB | 0xFFCD..=0xFFCF => {
                        let (h, w) = (be(at + 5)?, be(at + 7)?);
                        break if turned { (h, w) } else { (w, h) };
                    }
                    0xFFE1 if b.get(at + 4..at + 10) == Some(b"Exif\0\0") => turned = orientation(b.get(at + 10..at + 2 + len)?) >= 5,
                    0xFF00.. => {}
                    _ => return None,
                }
                at += 2 + len;
            }
        }
        Kind::Svg => return super::icon::svg_size(std::str::from_utf8(b).ok()?).map(|s| (s, true)),
    };
    (size.0 > 0 && size.1 > 0).then_some((size, false))
}

#[derive(PartialEq)]
enum Kind {
    Png,
    Jpeg,
    Webp,
    Svg,
}

fn kind(b: &[u8]) -> Option<Kind> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Kind::Png)
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Kind::Jpeg)
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some(Kind::Webp)
    } else {
        let start = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b).trim_ascii_start();
        (start.starts_with(b"<") && b.windows(4).take(4096).any(|w| w == b"<svg")).then_some(Kind::Svg)
    }
}

/// The orientation in Exif data: 1 to 8. 1 is upright.
fn orientation(tiff: &[u8]) -> u32 {
    let little = tiff.starts_with(b"II");
    let u16_at = |i: usize| tiff.get(i..i + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) } as usize);
    let find = || {
        let dir = if little { u16_at(4)? | u16_at(6)? << 16 } else { u16_at(4)? << 16 | u16_at(6)? };
        (0..u16_at(dir)?).find_map(|i| {
            let e = dir + 2 + i * 12;
            (u16_at(e)? == 0x0112).then(|| u16_at(e + 8))?
        })
    };
    find().filter(|o| (1..=8).contains(o)).unwrap_or(1) as u32
}

pub(crate) fn decode(data: &Data, want: Want, more_halvings: u32) -> Result<Decoded, String> {
    let read;
    let b: &[u8] = match data {
        Data::Static(b) => b,
        Data::Shared(b) => b,
        Data::File(p) => {
            read = std::fs::read(p).map_err(|e| e.to_string())?;
            &read
        }
        &Data::Drawn(nw, nh, ref draw) => {
            let (w, h) = want.size((nw, nh), true, more_halvings);
            let mut px = draw(w, h);
            if px.len() as u64 != w as u64 * h as u64 * 4 {
                return Err(format!("{} bytes are not {w} x {h} pixels", px.len()));
            }
            premultiply(&mut px);
            return Ok(Decoded { natural: (nw, nh), vector: true, w, h, pixels: px.into() });
        }
        &Data::Pixels(w, h, ref px) => return Ok(finish((w, h), (w, h), px.to_vec(), want.size((w, h), false, more_halvings), 1)),
    };
    let k = kind(b).ok_or("this is not a png, jpeg, webp or svg file")?;
    let size = |natural| want.size(natural, false, more_halvings);
    match k {
        Kind::Svg => svg(b, want, more_halvings),
        #[cfg(feature = "images")]
        Kind::Png => {
            let (natural, px) = png(b)?;
            Ok(finish(natural, natural, px, size(natural), 1))
        }
        #[cfg(feature = "images")]
        Kind::Webp => {
            let (natural, px) = webp(b)?;
            Ok(finish(natural, natural, px, size(natural), 1))
        }
        #[cfg(feature = "images")]
        Kind::Jpeg => jpeg(b, size),
        #[cfg(not(feature = "images"))]
        _ => Err("built without the feature `images`".into()),
    }
}

#[cfg(feature = "svg")]
fn svg(b: &[u8], want: Want, more_halvings: u32) -> Result<Decoded, String> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(b, &usvg::Options::default()).map_err(|e| e.to_string())?;
    let s = tree.size();
    let natural = ((s.width().round() as u32).max(1), (s.height().round() as u32).max(1));
    let (w, h) = want.size(natural, true, more_halvings);
    let mut map = tiny_skia::Pixmap::new(w, h).ok_or("no size")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(w as f32 / s.width(), h as f32 / s.height()), &mut map.as_mut());
    Ok(Decoded { natural, vector: true, w, h, pixels: map.take().into() })
}
#[cfg(not(feature = "svg"))]
fn svg(_: &[u8], _: Want, _: u32) -> Result<Decoded, String> {
    Err("built without the feature `svg`".into())
}

#[cfg(feature = "images")]
type Pixels = ((u32, u32), Vec<u8>);

/// Asked before room for the pixels is made.
#[cfg(feature = "images")]
fn not_too_large((w, h): (u32, u32)) -> Result<(), String> {
    if w as u64 * h as u64 > MOST_PIXELS { Err(format!("{w} x {h} is too large")) } else { Ok(()) }
}

#[cfg(feature = "images")]
fn png(b: &[u8]) -> Result<Pixels, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    not_too_large((r.info().width, r.info().height))?;
    let mut px = vec![0; r.output_buffer_size().ok_or("too large")?];
    let i = r.next_frame(&mut px).map_err(|e| e.to_string())?;
    px.truncate(i.buffer_size());
    let px = match i.color_type {
        png::ColorType::Rgba => px,
        png::ColorType::Rgb => rgba(&px),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => px.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
    };
    Ok(((i.width, i.height), px))
}

#[cfg(feature = "images")]
fn webp(b: &[u8]) -> Result<Pixels, String> {
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).map_err(|e| e.to_string())?;
    not_too_large(d.dimensions())?;
    let mut px = vec![0; d.output_buffer_size().ok_or("too large")?];
    d.read_image(&mut px).map_err(|e| e.to_string())?;
    Ok((d.dimensions(), if d.has_alpha() { px } else { rgba(&px) }))
}

/// Large photos are decoded small right away, which is several times faster.
#[cfg(feature = "images")]
fn jpeg(b: &[u8], size: impl Fn((u32, u32)) -> (u32, u32)) -> Result<Decoded, String> {
    use zune_jpeg::{JpegDecoder, zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::{DecoderOptions, JpegScale}}};
    let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(65535).set_max_height(65535);
    let mut d = JpegDecoder::new_with_options(ZCursor::new(b), o);
    d.decode_headers().map_err(|e| e.to_string())?;
    let i = d.info().ok_or("no header")?;
    let turn = d.exif().map_or(1, |e| orientation(e));
    let stored = (i.width as u32, i.height as u32);
    not_too_large(stored)?;
    let natural = if turn >= 5 { (stored.1, stored.0) } else { stored };
    let target = size(natural);
    let halvings = (0..4).rev().find(|l| natural.0.div_ceil(1 << l) >= target.0 && natural.1.div_ceil(1 << l) >= target.1).unwrap_or(0);
    d.set_options(o.jpeg_set_scale([None, Some(JpegScale::Half), Some(JpegScale::Quarter), Some(JpegScale::Eighth)][halvings]));
    let px = d.decode().map_err(|e| e.to_string())?;
    let have = d.output_dimensions().map_or(stored, |s| (s.0 as u32, s.1 as u32));
    let px = if px.len() as u64 == have.0 as u64 * have.1 as u64 * 4 { px } else { rgba(&px) };
    if px.len() as u64 != have.0 as u64 * have.1 as u64 * 4 {
        return Err("this kind of jpeg is not supported".into());
    }
    Ok(finish(natural, have, px, target, turn))
}

#[cfg(feature = "images")]
fn rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = vec![255; rgb.len() / 3 * 4];
    out.chunks_exact_mut(4).zip(rgb.chunks_exact(3)).for_each(|(o, i)| o[..3].copy_from_slice(i));
    out
}

/// Multiplies by alpha, which smaller copies and soft edges need.
pub(crate) fn premultiply(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
        }
    }
}

/// Brings straight pixels to the size and the way up they are shown in.
fn finish(natural: (u32, u32), (mut w, mut h): (u32, u32), mut px: Vec<u8>, target: (u32, u32), turn: u32) -> Decoded {
    premultiply(&mut px);
    let target = if turn >= 5 { (target.1, target.0) } else { target };
    while w > target.0 && h > target.1 || w / 2 >= target.0 && h / 2 >= target.1 && w * h > 1 {
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = vec![0u8; nw as usize * nh as usize * 4];
        let line = w as usize * 4;
        for (y, row) in out.chunks_exact_mut(nw as usize * 4).enumerate() {
            let a = &px[y * 2 * line..][..line];
            let b = &px[(y * 2 + 1).min(h as usize - 1) * line..][..line];
            for (x, o) in row.chunks_exact_mut(4).enumerate() {
                let (i, j) = (x * 8, (x * 8 + 4).min(line - 4));
                for c in 0..4 {
                    o[c] = ((a[i + c] as u32 + a[j + c] as u32 + b[i + c] as u32 + b[j + c] as u32 + 2) / 4) as u8;
                }
            }
        }
        (px, w, h) = (out, nw, nh);
    }
    if turn > 1 {
        let (nw, nh) = if turn >= 5 { (h, w) } else { (w, h) };
        let mut out = vec![0u8; px.len()];
        for y in 0..nh {
            for x in 0..nw {
                let (sx, sy) = match turn {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let (to, from) = ((y * nw + x) as usize * 4, (sy * w + sx) as usize * 4);
                out[to..to + 4].copy_from_slice(&px[from..from + 4]);
            }
        }
        (px, w, h) = (out, nw, nh);
    }
    Decoded { natural, vector: false, w, h, pixels: px.into() }
}

#[cfg(all(test, feature = "images"))]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn asks_for_what_is_shown() {
        let photo = (4000, 3000);
        assert_eq!(Want::Box(400, 300, Fit::Cover).size(photo, false, 0), (500, 375));
        assert_eq!(Want::Box(4000, 300, Fit::Cover).size(photo, false, 0), photo);
        assert_eq!(Want::Box(100, 100, Fit::Contain).size((50, 50), false, 0), (50, 50));
        assert_eq!(Want::Box(300, 100, Fit::Contain).size((24, 24), true, 0), (100, 100));
        assert_eq!(Want::Natural(1.5).size((24, 10), true, 0), (36, 15));
        assert!(Want::Natural(1.0).size((20000, 100), false, 0).0 <= MOST);
        let (w, h) = Want::Natural(9.0).size((800, 1000), true, 0);
        assert!(w as f32 * h as f32 <= MOST_DRAWN * 1.001 && (w as f32 / h as f32 - 0.8).abs() < 0.001, "{w} x {h}");
    }

    #[test]
    fn halving_keeps_the_average_and_turning_moves_corners() {
        // Two columns: red and see-through white.
        let px = [255, 0, 0, 255, 255, 255, 255, 0].repeat(2);
        let d = finish((2, 2), (2, 2), px, (1, 1), 1);
        assert_eq!((d.w, d.h, &d.pixels[..]), (1, 1, &[128, 0, 0, 128][..]));
        let px: Vec<u8> = (0..6u8).flat_map(|v| [v, v, v, 255]).collect(); // 3 x 2
        let d = finish((2, 3), (3, 2), px, (2, 3), 6); // a quarter turn clockwise
        assert_eq!((d.w, d.h), (2, 3));
        assert_eq!(d.pixels.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [3, 0, 4, 1, 5, 2]);
    }

    /// Files with some bytes changed, cut off or written twice.
    #[test]
    fn broken_files_are_no_danger() {
        let files: [&[u8]; 5] = [
            include_bytes!("../../examples/media/dusk.jpg"), include_bytes!("../../examples/media/lake.webp"), include_bytes!("../text/testdata/palette.png"),
            include_bytes!("../text/testdata/rgba.png"),
            br#"<svg viewBox="0 0 30 20"><g transform="rotate(20 3 4)"><path d="M1 2a3 4 20 0112 9h4zq1 2 3 4t1-3" stroke="red" stroke-dasharray="1 .5"/></g><rect rx="2" width="9" height="4"/></svg>"#,
        ];
        let mut dice = testing::dice();
        for i in 0..testing::rounds(60) {
            let b = testing::broken(files[i % files.len()], &mut dice);
            probe(&b);
            let known = decode(&Data::Shared(b.clone().into()), Want::Box(40, 30, Fit::Cover), 0);
            if let Ok(d) = known {
                assert_eq!(d.pixels.len(), d.w as usize * d.h as usize * 4);
            }
            crate::text::png::decode(&b, 2048);
            _ = testing::Picture::from_png(&b);
            if let Ok(s) = std::str::from_utf8(&b) {
                crate::ui::icon(s);
            }
        }
    }

    #[test]
    fn refuses_nonsense() {
        for b in [&b""[..], b"hello", b"\x89PNG\r\n\x1a\n", b"\xFF\xD8\xFF\xE0", b"RIFF\0\0\0\0WEBPVP8 ", b"<html></html>", b"<svg"] {
            assert!(decode(&Data::Shared(b.into()), Want::Natural(1.0), 0).is_err());
        }
    }
}
