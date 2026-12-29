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
    /// At its own size (clamped to a max logical width), times the scale of the window.
    Natural(f32, f32),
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
            Want::Natural(s, max_w) => {
                let k = (max_w / w).min(1.0);
                (w * k * s, h * k * s)
            }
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
        &Data::Pixels(w, h, ref px) => {
            let target = want.size((w, h), false, more_halvings);
            let (steps, _) = halving_steps((w, h), target);
            if steps > 0 {
                // Fuse premultiply and first 2x2 halving straight from `px` without copying the full buffer.
                let (nw, nh, halved) = premultiply_and_halve(w, h, px);
                return Ok(finish((w, h), (nw, nh), halved, target, 1, true));
            }
            return Ok(finish((w, h), (w, h), px.to_vec(), target, 1, false));
        }
    };
    let k = kind(b).ok_or("this is not a png, jpeg, webp or svg file")?;
    let size = |natural| want.size(natural, false, more_halvings);
    match k {
        Kind::Svg => svg(b, want, more_halvings),
        #[cfg(feature = "images")]
        Kind::Png => png(b, size),
        #[cfg(feature = "images")]
        Kind::Webp => {
            let (natural, px, opaque) = webp(b)?;
            Ok(finish(natural, natural, px, size(natural), 1, opaque))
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

/// Asked before room for the pixels is made.
#[cfg(feature = "images")]
fn not_too_large((w, h): (u32, u32)) -> Result<(), String> {
    if w as u64 * h as u64 > MOST_PIXELS { Err(format!("{w} x {h} is too large")) } else { Ok(()) }
}

/// Streams non-interlaced PNG rows through progressive 2x2 halving when downscaling, keeping peak memory O(width).
#[cfg(feature = "images")]
fn png(b: &[u8], size: impl Fn((u32, u32)) -> (u32, u32)) -> Result<Decoded, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let natural = (r.info().width, r.info().height);
    not_too_large(natural)?;
    let target = size(natural);
    let (levels, (dw, dh)) = halving_steps(natural, target);
    if levels == 0 || r.info().interlaced || natural.0 == 0 || natural.1 == 0 {
        let mut px = vec![0; r.output_buffer_size().ok_or("too large")?];
        let i = r.next_frame(&mut px).map_err(|e| e.to_string())?;
        px.truncate(i.buffer_size());
        let (px, opaque) = match i.color_type {
            png::ColorType::Rgba => (px, false),
            png::ColorType::Rgb => (rgba(&px), true),
            png::ColorType::GrayscaleAlpha => (px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(), false),
            _ => (px.iter().flat_map(|v| [*v, *v, *v, 255]).collect(), true),
        };
        return Ok(finish((i.width, i.height), (i.width, i.height), px, target, 1, opaque));
    }
    let (ct, _) = r.output_color_type();
    let levels = levels as usize;
    let mut widths = Vec::with_capacity(levels + 1);
    let mut cw = natural.0 as usize;
    widths.push(cw);
    for _ in 0..levels {
        cw = cw.div_ceil(2);
        widths.push(cw);
    }
    let mut buf_a: Vec<Vec<u8>> = widths[..levels].iter().map(|&lw| vec![0u8; lw * 4]).collect();
    let mut cur: Vec<Vec<u8>> = widths[..levels].iter().map(|&lw| vec![0u8; lw * 4]).collect();
    let mut has_a = vec![false; levels];
    let out_stride = dw as usize * 4;
    let mut out = vec![0u8; out_stride * dh as usize];
    let mut out_row = 0usize;

    let propagate = |start: usize, buf_a: &mut [Vec<u8>], cur: &mut [Vec<u8>], has_a: &mut [bool], out: &mut [u8], out_row: &mut usize| {
        let mut l = start;
        loop {
            has_a[l] = false;
            let lw = widths[l];
            if l + 1 == levels {
                let dst = &mut out[*out_row * out_stride..(*out_row + 1) * out_stride];
                halve_row(&buf_a[l], &cur[l], dst, lw);
                *out_row += 1;
                break;
            }
            let next = l + 1;
            if !has_a[next] {
                let (lo, hi) = buf_a.split_at_mut(next);
                halve_row(&lo[l], &cur[l], &mut hi[0], lw);
                has_a[next] = true;
                break;
            }
            let (lo, hi) = cur.split_at_mut(next);
            halve_row(&buf_a[l], &lo[l], &mut hi[0], lw);
            l = next;
        }
    };

    for _ in 0..natural.1 {
        let Some(row) = r.next_row().map_err(|e| e.to_string())? else { return Err("truncated png".into()) };
        let dst = if !has_a[0] { &mut buf_a[0] } else { &mut cur[0] };
        unpack_png_row(ct, row.data(), dst)?;
        if !has_a[0] {
            has_a[0] = true;
        } else {
            propagate(0, &mut buf_a, &mut cur, &mut has_a, &mut out, &mut out_row);
        }
    }
    // Reading past the last row checks the final IDAT checksum, as next_frame does.
    let _ = r.next_row().map_err(|e| e.to_string())?;
    // Flush trailing odd rows at each level, matching `(y * 2 + 1).min(h - 1)`.
    for l in 0..levels {
        if has_a[l] {
            has_a[l] = false;
            let lw = widths[l];
            if l + 1 == levels {
                let dst = &mut out[out_row * out_stride..(out_row + 1) * out_stride];
                halve_row(&buf_a[l], &buf_a[l], dst, lw);
                out_row += 1;
            } else {
                let next = l + 1;
                if !has_a[next] {
                    let (lo, hi) = buf_a.split_at_mut(next);
                    halve_row(&lo[l], &lo[l], &mut hi[0], lw);
                    has_a[next] = true;
                } else {
                    halve_row(&buf_a[l], &buf_a[l], &mut cur[next], lw);
                    propagate(next, &mut buf_a, &mut cur, &mut has_a, &mut out, &mut out_row);
                }
            }
        }
    }
    if out_row != dh as usize {
        return Err("truncated png".into());
    }
    Ok(Decoded { natural, vector: false, w: dw, h: dh, pixels: out.into() })
}

#[cfg(feature = "images")]
fn unpack_png_row(ct: png::ColorType, src: &[u8], dst: &mut [u8]) -> Result<(), String> {
    let w = dst.len() / 4;
    match ct {
        png::ColorType::Rgba => {
            if src.len() < w * 4 {
                return Err("truncated png row".into());
            }
            dst.copy_from_slice(&src[..w * 4]);
            premultiply(dst);
        }
        png::ColorType::Rgb => {
            if src.len() < w * 3 {
                return Err("truncated png row".into());
            }
            for (o, i) in dst.chunks_exact_mut(4).zip(src.chunks_exact(3)) {
                o[0] = i[0];
                o[1] = i[1];
                o[2] = i[2];
                o[3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            if src.len() < w * 2 {
                return Err("truncated png row".into());
            }
            for (o, i) in dst.chunks_exact_mut(4).zip(src.chunks_exact(2)) {
                let a = i[1] as u32;
                let v = if a < 255 { ((i[0] as u32 * a + 127) / 255) as u8 } else { i[0] };
                o[0] = v;
                o[1] = v;
                o[2] = v;
                o[3] = i[1];
            }
        }
        _ => {
            if src.len() < w {
                return Err("truncated png row".into());
            }
            for (o, &v) in dst.chunks_exact_mut(4).zip(src) {
                o[0] = v;
                o[1] = v;
                o[2] = v;
                o[3] = 255;
            }
        }
    }
    Ok(())
}

#[cfg(feature = "images")]
fn webp(b: &[u8]) -> Result<((u32, u32), Vec<u8>, bool), String> {
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).map_err(|e| e.to_string())?;
    not_too_large(d.dimensions())?;
    let mut px = vec![0; d.output_buffer_size().ok_or("too large")?];
    d.read_image(&mut px).map_err(|e| e.to_string())?;
    let alpha = d.has_alpha();
    Ok((d.dimensions(), if alpha { px } else { rgba(&px) }, !alpha))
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
    Ok(finish(natural, have, px, target, turn, true))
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
            p[0] = ((p[0] as u32 * a + 127) / 255) as u8;
            p[1] = ((p[1] as u32 * a + 127) / 255) as u8;
            p[2] = ((p[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

#[inline]
fn halving_steps((mut w, mut h): (u32, u32), target: (u32, u32)) -> (u32, (u32, u32)) {
    let mut steps = 0;
    while w > target.0 && h > target.1 || w / 2 >= target.0 && h / 2 >= target.1 && w * h > 1 {
        (w, h) = (w.div_ceil(2), h.div_ceil(2));
        steps += 1;
    }
    (steps, (w, h))
}

/// Averages two RGBA rows into one half-width row. Split into pair and tail loops so LLVM vectorizes it.
fn halve_row(a: &[u8], b: &[u8], out: &mut [u8], w: usize) {
    let pairs = w / 2;
    for ((o, ap), bp) in out[..pairs * 4].chunks_exact_mut(4).zip(a.chunks_exact(8)).zip(b.chunks_exact(8)) {
        o[0] = ((ap[0] as u16 + ap[4] as u16 + bp[0] as u16 + bp[4] as u16 + 2) >> 2) as u8;
        o[1] = ((ap[1] as u16 + ap[5] as u16 + bp[1] as u16 + bp[5] as u16 + 2) >> 2) as u8;
        o[2] = ((ap[2] as u16 + ap[6] as u16 + bp[2] as u16 + bp[6] as u16 + 2) >> 2) as u8;
        o[3] = ((ap[3] as u16 + ap[7] as u16 + bp[3] as u16 + bp[7] as u16 + 2) >> 2) as u8;
    }
    if w & 1 != 0 {
        let i = pairs * 8;
        let o = &mut out[pairs * 4..pairs * 4 + 4];
        for c in 0..4 {
            o[c] = ((a[i + c] as u16 * 2 + b[i + c] as u16 * 2 + 2) >> 2) as u8;
        }
    }
}

/// Premultiplies and halves straight-alpha RGBA directly from `&[u8]` without cloning the full source buffer.
fn premultiply_and_halve(w: u32, h: u32, src: &[u8]) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    let line = w as usize * 4;
    let pairs = w as usize / 2;
    let pm = |p: &[u8]| -> [u16; 4] {
        let a = p[3] as u32;
        if a == 255 {
            [p[0] as u16, p[1] as u16, p[2] as u16, 255]
        } else {
            [((p[0] as u32 * a + 127) / 255) as u16, ((p[1] as u32 * a + 127) / 255) as u16, ((p[2] as u32 * a + 127) / 255) as u16, a as u16]
        }
    };
    for (y, row) in out.chunks_exact_mut(nw as usize * 4).enumerate() {
        let a = &src[y * 2 * line..][..line];
        let b = &src[(y * 2 + 1).min(h as usize - 1) * line..][..line];
        for ((o, ap), bp) in row[..pairs * 4].chunks_exact_mut(4).zip(a.chunks_exact(8)).zip(b.chunks_exact(8)) {
            if ap[3] & ap[7] & bp[3] & bp[7] == 255 {
                o[0] = ((ap[0] as u16 + ap[4] as u16 + bp[0] as u16 + bp[4] as u16 + 2) >> 2) as u8;
                o[1] = ((ap[1] as u16 + ap[5] as u16 + bp[1] as u16 + bp[5] as u16 + 2) >> 2) as u8;
                o[2] = ((ap[2] as u16 + ap[6] as u16 + bp[2] as u16 + bp[6] as u16 + 2) >> 2) as u8;
                o[3] = 255;
            } else {
                let (p0, p1, p2, p3) = (pm(&ap[..4]), pm(&ap[4..]), pm(&bp[..4]), pm(&bp[4..]));
                for c in 0..4 {
                    o[c] = ((p0[c] + p1[c] + p2[c] + p3[c] + 2) >> 2) as u8;
                }
            }
        }
        if w & 1 != 0 {
            let i = pairs * 8;
            let (p0, p1) = (pm(&a[i..i + 4]), pm(&b[i..i + 4]));
            let o = &mut row[pairs * 4..pairs * 4 + 4];
            for c in 0..4 {
                o[c] = ((p0[c] * 2 + p1[c] * 2 + 2) >> 2) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// Brings straight pixels to the size and the way up they are shown in.
fn finish(natural: (u32, u32), (mut w, mut h): (u32, u32), mut px: Vec<u8>, target: (u32, u32), turn: u32, opaque: bool) -> Decoded {
    if !opaque {
        premultiply(&mut px);
    }
    let target = if turn >= 5 { (target.1, target.0) } else { target };
    while w > target.0 && h > target.1 || w / 2 >= target.0 && h / 2 >= target.1 && w * h > 1 {
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = vec![0u8; nw as usize * nh as usize * 4];
        let line = w as usize * 4;
        for (y, row) in out.chunks_exact_mut(nw as usize * 4).enumerate() {
            let a = &px[y * 2 * line..][..line];
            let b = &px[(y * 2 + 1).min(h as usize - 1) * line..][..line];
            halve_row(a, b, row, w as usize);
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
        assert_eq!(Want::Natural(1.5, f32::INFINITY).size((24, 10), true, 0), (36, 15));
        assert_eq!(Want::Natural(1.0, 400.0).size(photo, false, 0), (500, 375));
        assert!(Want::Natural(1.0, f32::INFINITY).size((20000, 100), false, 0).0 <= MOST);
        let (w, h) = Want::Natural(9.0, f32::INFINITY).size((800, 1000), true, 0);
        assert!(w as f32 * h as f32 <= MOST_DRAWN * 1.001 && (w as f32 / h as f32 - 0.8).abs() < 0.001, "{w} x {h}");
    }

    #[test]
    fn halving_keeps_the_average_and_turning_moves_corners() {
        // Two columns: red and see-through white.
        let px = [255, 0, 0, 255, 255, 255, 255, 0].repeat(2);
        let d = finish((2, 2), (2, 2), px, (1, 1), 1, false);
        assert_eq!((d.w, d.h, &d.pixels[..]), (1, 1, &[128, 0, 0, 128][..]));
        let px: Vec<u8> = (0..6u8).flat_map(|v| [v, v, v, 255]).collect(); // 3 x 2
        let d = finish((2, 3), (3, 2), px, (2, 3), 6, true); // a quarter turn clockwise
        assert_eq!((d.w, d.h), (2, 3));
        assert_eq!(d.pixels.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [3, 0, 4, 1, 5, 2]);
    }

    #[test]
    fn streaming_png_downscale_is_bit_identical_to_full_frame() {
        for (w, h) in [(15u32, 13u32), (17, 19), (64, 48), (33, 21)] {
            for ct in [::png::ColorType::Rgba, ::png::ColorType::Rgb, ::png::ColorType::GrayscaleAlpha, ::png::ColorType::Grayscale] {
                let bpp = match ct { ::png::ColorType::Rgba => 4, ::png::ColorType::Rgb => 3, ::png::ColorType::GrayscaleAlpha => 2, _ => 1 };
                let src: Vec<u8> = (0..(w * h) as usize * bpp).map(|i| ((i * 53 + 17) & 255) as u8).collect();
                let mut encoded = vec![];
                {
                    let mut e = ::png::Encoder::new(&mut encoded, w, h);
                    e.set_color(ct);
                    e.write_header().unwrap().write_image_data(&src).unwrap();
                }
                let full_rgba: Vec<u8> = match ct {
                    ::png::ColorType::Rgba => src.clone(),
                    ::png::ColorType::Rgb => rgba(&src),
                    ::png::ColorType::GrayscaleAlpha => src.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
                    _ => src.iter().flat_map(|&v| [v, v, v, 255]).collect(),
                };
                for target_w in [2u32, 5, 10] {
                    let want = Want::Box(target_w, target_w, Fit::Contain);
                    let streamed = decode(&Data::Shared(encoded.clone().into()), want, 0).unwrap();
                    let expected = finish((w, h), (w, h), full_rgba.clone(), want.size((w, h), false, 0), 1, false);
                    assert_eq!((streamed.w, streamed.h), (expected.w, expected.h), "{w}x{h} {ct:?} -> {target_w}");
                    assert_eq!(&streamed.pixels[..], &expected.pixels[..], "{w}x{h} {ct:?} -> {target_w}");
                }
            }
        }
    }

    #[test]
    fn streaming_png_checks_the_last_idat() {
        let mut encoded = vec![];
        {
            let mut e = ::png::Encoder::new(&mut encoded, 16, 16);
            e.set_color(::png::ColorType::Rgb);
            e.write_header().unwrap().write_image_data(&[127; 16 * 16 * 3]).unwrap();
        }
        let want = Want::Box(4, 4, Fit::Contain);
        let read = |bytes: &[u8]| decode(&Data::Shared(bytes.into()), want, 0);
        assert!(read(&encoded).is_ok());
        let crc = encoded.len() - 16; // Four bytes of CRC followed by IEND.
        encoded[crc] ^= 1;
        assert!(read(&encoded).is_err());
        assert!(read(&encoded[..crc]).is_err());
    }

    #[test]
    fn fused_pixels_halving_is_bit_identical_to_finish() {
        for (w, h) in [(15u32, 13u32), (16, 16), (31, 25)] {
            let src: Arc<[u8]> = (0..(w * h * 4) as usize).map(|i| ((i * 31 + 7) & 255) as u8).collect::<Vec<_>>().into();
            let want = Want::Box(4, 4, Fit::Contain);
            let got = decode(&Data::Pixels(w, h, src.clone()), want, 0).unwrap();
            let expected = finish((w, h), (w, h), src.to_vec(), want.size((w, h), false, 0), 1, false);
            assert_eq!((got.w, got.h, &got.pixels[..]), (expected.w, expected.h, &expected.pixels[..]));
        }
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
            assert!(decode(&Data::Shared(b.into()), Want::Natural(1.0, f32::INFINITY), 0).is_err());
        }
    }
}
