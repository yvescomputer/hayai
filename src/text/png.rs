//! Just enough PNG for the pictures inside emoji fonts and those of tests.

/// Width, height and RGBA with straight alpha, of up to `most` pixels a side.
pub(crate) fn decode(d: &[u8], most: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut rest = d.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (mut w, mut h, mut depth, mut kind) = (0u32, 0u32, 0u8, 0u8);
    let (mut palette, mut clear, mut packed): (&[u8], &[u8], Vec<u8>) = (&[], &[], vec![]);
    while rest.len() >= 12 {
        let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let body = rest.get(8..8usize.checked_add(n)?)?;
        match &rest[4..8] {
            b"IHDR" => {
                let b: &[u8; 13] = body.try_into().ok()?;
                w = u32::from_be_bytes(b[..4].try_into().unwrap());
                h = u32::from_be_bytes(b[4..8].try_into().unwrap());
                (depth, kind) = (b[8], b[9]);
                if w == 0 || h == 0 || w > most || h > most || b[12] != 0 {
                    return None;
                }
            }
            b"PLTE" => palette = body,
            b"tRNS" => clear = body,
            b"IDAT" => packed.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        rest = rest.get(12 + n..)?;
    }
    let channels = match kind { 0 | 3 => 1, 2 => 3, 4 => 2, 6 => 4, _ => return None };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) || w == 0 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let row = (w * channels * depth as usize).div_ceil(8);
    let step = (channels * depth as usize / 8).max(1);
    let (mut raw, _) = yazi::decompress(&packed, yazi::Format::Zlib).ok()?;
    if raw.len() < (row + 1) * h {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    let mut above = vec![0u8; row];
    for line in raw.chunks_exact_mut(row + 1).take(h) {
        let (filter, line) = line.split_at_mut(1);
        for i in 0..row {
            let (a, b, c) = (if i >= step { line[i - step] } else { 0 }, above[i], if i >= step { above[i - step] } else { 0 });
            let guess = match filter[0] {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i16 + b as i16 - c as i16;
                    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                    if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                }
                _ => return None,
            };
            line[i] = line[i].wrapping_add(guess);
        }
        above.copy_from_slice(line);
        // Sample `i` of the row, not yet scaled to 8 bits.
        let raw = |i: usize| match depth {
            8 => line[i],
            16 => line[i * 2],
            d => line[i * d as usize / 8] >> (8 - d as usize - i * d as usize % 8) & ((1 << d) - 1),
        };
        let full = |i: usize| if depth < 8 { (raw(i) as u16 * 255 / ((1 << depth) - 1)) as u8 } else { raw(i) };
        for x in 0..w {
            out.extend(match kind {
                3 => {
                    let i = raw(x) as usize;
                    let c = palette.get(i * 3..i * 3 + 3)?;
                    [c[0], c[1], c[2], clear.get(i).copied().unwrap_or(255)]
                }
                0 => [full(x), full(x), full(x), 255],
                4 => [full(x * 2), full(x * 2), full(x * 2), full(x * 2 + 1)],
                2 => [full(x * 3), full(x * 3 + 1), full(x * 3 + 2), 255],
                _ => [full(x * 4), full(x * 4 + 1), full(x * 4 + 2), full(x * 4 + 3)],
            });
        }
    }
    Some((w as u32, h as u32, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_other_programs_write() {
        // 4 x 2 pixels, made with Python's zlib: a palette with alpha at 2 bits, and RGBA with filters.
        let small: &[u8] = include_bytes!("testdata/palette.png");
        let (w, h, p) = decode(small, 64).unwrap();
        assert_eq!((w, h), (4, 2));
        assert_eq!(p[..16], [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 255, 0, 0, 255]);
        let (w, h, p) = decode(include_bytes!("testdata/rgba.png"), 64).unwrap();
        assert_eq!((w, h), (64, 48));
        for y in 0..48usize {
            for x in 0..64usize {
                let o = (y * 64 + x) * 4;
                assert_eq!(p[o..o + 4], [(x * 4) as u8, (y * 5) as u8, (x * y % 251) as u8, 255 - x as u8], "at {x} {y}");
            }
        }
        assert!(decode(&small[..40], 64).is_none());
        assert!(decode(b"nothing", 64).is_none());
    }
}
