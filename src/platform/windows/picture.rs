//! Pictures for icons. Also used by tools/winres when a program is built.

/// A square picture in another size. Every new pixel is the mean of the old ones under it.
pub fn shrink(size: u32, px: &[u8], to: u32) -> Vec<u8> {
    let k = size as f32 / to.max(1) as f32;
    // For one new pixel along one side: the old ones it covers, and how much of each.
    let spans: Vec<Vec<(usize, f32)>> = (0..to).map(|i| {
        let (a, b) = (i as f32 * k, ((i + 1) as f32 * k).max(i as f32 * k + 1e-3));
        (a as usize..(b.ceil() as usize).min(size as usize)).map(|j| (j, (b.min(j as f32 + 1.0) - a.max(j as f32)).max(0.0))).collect()
    }).collect();
    let mut out = Vec::with_capacity((to * to * 4) as usize);
    for ys in &spans {
        for xs in &spans {
            let (mut sum, mut all) = ([0.0f32; 4], 0.0);
            for &(y, wy) in ys {
                for &(x, wx) in xs {
                    let p = &px[(y * size as usize + x) * 4..][..4];
                    let (w, a) = (wx * wy, p[3] as f32);
                    all += w;
                    (0..3).for_each(|i| sum[i] += p[i] as f32 * a * w);
                    sum[3] += a * w;
                }
            }
            let a = sum[3].max(1e-6);
            out.extend([sum[0] / a, sum[1] / a, sum[2] / a, sum[3] / all.max(1e-6)].map(|v| (v + 0.5) as u8));
        }
    }
    out
}

/// One picture of an icon as Windows stores it, from straight RGBA.
pub fn to_icon(size: u32, px: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 40];
    let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 40);
    put(4, size);
    put(8, size * 2); // the picture, and after it a mask that nobody needs any more
    put(12, 1 | 32 << 16);
    for row in px.chunks_exact((size as usize * 4).max(1)).rev() {
        b.extend(row.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    b.resize(b.len() + (size.div_ceil(32) * 4 * size) as usize, 0);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons() {
        let red = [255, 0, 0, 255].repeat(16 * 16);
        assert_eq!(shrink(16, &red, 5), [255, 0, 0, 255].repeat(25));
        // Half red, half nothing: the colour stays, only the alpha is halved.
        let half: Vec<u8> = (0..4).flat_map(|i| if i % 2 == 0 { [200, 10, 0, 255] } else { [0, 0, 0, 0] }).collect();
        assert_eq!(shrink(2, &half, 1), [200, 10, 0, 128]);
        assert_eq!(shrink(1, &[1, 2, 3, 255], 2), [1, 2, 3, 255].repeat(4), "larger works, too");
        let b = to_icon(2, &[1, 2, 3, 4, 0, 0, 0, 0, 9, 8, 7, 6, 0, 0, 0, 0]);
        assert_eq!((b.len(), &b[40..44], &b[48..52]), (40 + 16 + 8, &[7u8, 8, 9, 6][..], &[3u8, 2, 1, 4][..]));
    }
}
