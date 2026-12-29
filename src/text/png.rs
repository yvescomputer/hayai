//! Just enough PNG for the pictures inside emoji fonts and those of tests.

/// Width, height and RGBA with straight alpha, of up to `most` pixels a side.
pub(crate) fn decode(d: &[u8], most: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut rest = d.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (mut w, mut h, mut depth, mut kind) = (0u32, 0u32, 0u8, 0u8);
    let (mut palette, mut clear): (&[u8], &[u8]) = (&[], &[]);
    let (mut first_idat, mut packed): (Option<&[u8]>, Vec<u8>) = (None, vec![]);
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
            b"IDAT" => match first_idat {
                None => first_idat = Some(body),
                Some(first) => {
                    if packed.is_empty() {
                        packed.reserve(first.len() + body.len());
                        packed.extend_from_slice(first);
                    }
                    packed.extend_from_slice(body);
                }
            },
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
    let idat = if packed.is_empty() { first_idat.unwrap_or(&[]) } else { &packed };
    let (mut raw, _) = yazi::decompress(idat, yazi::Format::Zlib).ok()?;
    let stride = row + 1;
    if raw.len() < stride * h {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let (prev, cur) = raw.split_at_mut(y * stride);
        let filter = cur[0];
        let line = &mut cur[1..stride];
        if y == 0 {
            match filter {
                0 | 2 => {}
                // With an all-zero row above, Paeth always picks the left pixel.
                1 | 4 => {
                    for i in step..row {
                        line[i] = line[i].wrapping_add(line[i - step]);
                    }
                }
                3 => {
                    for i in step..row {
                        line[i] = line[i].wrapping_add(line[i - step] >> 1);
                    }
                }
                _ => return None,
            }
        } else {
            let above = &prev[(y - 1) * stride + 1..y * stride];
            match filter {
                0 => {}
                1 => {
                    for i in step..row {
                        line[i] = line[i].wrapping_add(line[i - step]);
                    }
                }
                2 => {
                    for (d, &b) in line.iter_mut().zip(above) {
                        *d = d.wrapping_add(b);
                    }
                }
                3 => {
                    for i in 0..step.min(row) {
                        line[i] = line[i].wrapping_add(above[i] >> 1);
                    }
                    for i in step..row {
                        line[i] = line[i].wrapping_add(((line[i - step] as u16 + above[i] as u16) >> 1) as u8);
                    }
                }
                4 => {
                    for i in 0..step.min(row) {
                        line[i] = line[i].wrapping_add(above[i]);
                    }
                    for i in step..row {
                        let (a, b, c) = (line[i - step], above[i], above[i - step]);
                        let p = a as i16 + b as i16 - c as i16;
                        let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                        let guess = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
                        line[i] = line[i].wrapping_add(guess);
                    }
                }
                _ => return None,
            }
        }
        if depth == 8 {
            match kind {
                6 => out.extend_from_slice(&line[..w * 4]),
                2 => {
                    for c in line[..w * 3].chunks_exact(3) {
                        out.extend_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                }
                3 => {
                    for &idx in &line[..w] {
                        let i = idx as usize;
                        let c = palette.get(i * 3..i * 3 + 3)?;
                        out.extend_from_slice(&[c[0], c[1], c[2], clear.get(i).copied().unwrap_or(255)]);
                    }
                }
                4 => {
                    for c in line[..w * 2].chunks_exact(2) {
                        out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
                    }
                }
                _ => {
                    for &v in &line[..w] {
                        out.extend_from_slice(&[v, v, v, 255]);
                    }
                }
            }
            continue;
        }
        // Sample `i` of the row, not yet scaled to 8 bits.
        let sample = |i: usize| match depth {
            16 => line[i * 2],
            d => line[i * d as usize / 8] >> (8 - d as usize - i * d as usize % 8) & ((1 << d) - 1),
        };
        let full = |i: usize| if depth < 8 { (sample(i) as u16 * 255 / ((1 << depth) - 1)) as u8 } else { sample(i) };
        for x in 0..w {
            out.extend(match kind {
                3 => {
                    let i = sample(x) as usize;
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

    #[test]
    fn handles_all_filters_on_first_and_later_rows_and_split_idat() {
        // Test every PNG filter mode (0..=4) on row 0 and rows > 0, and split IDAT chunks.
        let (w, h) = (5usize, 6usize);
        let pixels: Vec<u8> = (0..w * h * 4).map(|i| ((i * 37 + 13) & 255) as u8).collect();
        let row_bytes = w * 4;
        let encode_with = |first_filter: u8, split: bool| -> Vec<u8> {
            let mut raw = Vec::new();
            let zero = vec![0u8; row_bytes];
            for y in 0..h {
                let f = if y == 0 { first_filter } else { (y % 5) as u8 };
                let cur = &pixels[y * row_bytes..(y + 1) * row_bytes];
                let prev = if y == 0 { &zero[..] } else { &pixels[(y - 1) * row_bytes..y * row_bytes] };
                raw.push(f);
                for i in 0..row_bytes {
                    let a = if i >= 4 { cur[i - 4] } else { 0 };
                    let b = prev[i];
                    let c = if i >= 4 { prev[i - 4] } else { 0 };
                    let guess = match f {
                        0 => 0,
                        1 => a,
                        2 => b,
                        3 => ((a as u16 + b as u16) / 2) as u8,
                        _ => {
                            let p = a as i16 + b as i16 - c as i16;
                            let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                            if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                        }
                    };
                    raw.push(cur[i].wrapping_sub(guess));
                }
            }
            let z = yazi::compress(&raw, yazi::Format::Zlib, yazi::CompressionLevel::Default).unwrap();
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut chunk = |tag: &[u8; 4], body: &[u8]| {
                out.extend_from_slice(&(body.len() as u32).to_be_bytes());
                out.extend_from_slice(tag);
                out.extend_from_slice(body);
                out.extend_from_slice(&[0; 4]);
            };
            let mut ihdr = [0u8; 13];
            ihdr[..4].copy_from_slice(&(w as u32).to_be_bytes());
            ihdr[4..8].copy_from_slice(&(h as u32).to_be_bytes());
            ihdr[8] = 8;
            ihdr[9] = 6;
            chunk(b"IHDR", &ihdr);
            if split {
                let mid = z.len() / 2;
                chunk(b"IDAT", &z[..mid]);
                chunk(b"IDAT", &z[mid..]);
            } else {
                chunk(b"IDAT", &z);
            }
            chunk(b"IEND", &[]);
            out
        };
        for f in 0..=4 {
            for split in [false, true] {
                let png = encode_with(f, split);
                let (dw, dh, got) = decode(&png, 64).unwrap();
                assert_eq!((dw, dh), (w as u32, h as u32));
                assert_eq!(got, pixels, "filter {f} split {split}");
            }
        }
    }
}
