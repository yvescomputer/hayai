//! Pictures of a window: looking at pixels, PNG files, and comparing with one from before.

use super::*;
use std::path::{Path, PathBuf};

/// Straight RGBA, eight bits each.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Pixels across.
    pub w: u32,
    /// Pixels down.
    pub h: u32,
    /// Four bytes per pixel, row by row from the top.
    pub rgba: Vec<u8>,
}

/// How far two pictures are apart. Colour differences count per channel, 0 to 255.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Difference {
    /// The biggest difference of any pixel, 0 to 255.
    pub max: u8,
    /// The average over all pixels.
    pub mean: f64,
    /// Share of pixels, 0 to 1, that differ by more than 2.
    pub visible: f64,
}

/// What `Picture::assert_like` accepts.
#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// Smaller differences in a channel do not count.
    pub channel: u8,
    /// Share of pixels, 0 to 1, that may differ more.
    pub pixels: f64,
}

impl Default for Tolerance {
    fn default() -> Self {
        Tolerance { channel: 3, pixels: 0.0005 }
    }
}

impl TestApp {
    /// What the window looks like now, in physical pixels.
    pub fn picture(&mut self) -> Picture {
        self.wait_fonts();
        self.driver.redraw(self.window);
        self.update();
        let (w, h, mut rgba) = self.driver.read(self.window).expect("the window has not been drawn");
        for p in rgba.as_chunks_mut::<4>().0 {
            if p[3] != 255 && p[3] != 0 {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Picture { w, h, rgba }
    }
    /// Only the part an element covers.
    pub fn picture_of(&mut self, el: El) -> Picture {
        let p = self.picture();
        let (b, s) = (self.on_screen(el), ui(|u| u.win(self.window).unwrap().scale));
        let [x0, y0, x1, y1] = [b.x * s, b.y * s, (b.x + b.w) * s, (b.y + b.h) * s].map(|v| v.round().max(0.0) as u32);
        p.crop(x0, y0, x1.min(p.w).saturating_sub(x0), y1.min(p.h).saturating_sub(y0))
    }
}

impl Picture {
    /// Red, green, blue and alpha of one pixel.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y * self.w + x) as usize * 4;
        self.rgba[i..i + 4].try_into().unwrap()
    }

    /// A part of it.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Picture {
        assert!(x + w <= self.w && y + h <= self.h, "{x},{y} {w}x{h} is not inside {}x{}", self.w, self.h);
        let row = |r: u32| ((r * self.w + x) as usize * 4, w as usize * 4);
        Picture { w, h, rgba: (y..y + h).flat_map(|r| { let (at, n) = row(r); self.rgba[at..at + n].iter().copied() }).collect() }
    }

    /// How far apart two pictures of the same size are.
    pub fn difference(&self, other: &Picture) -> Difference {
        assert_eq!((self.w, self.h), (other.w, other.h), "the pictures have different sizes");
        let (mut max, mut sum, mut seen) = (0, 0u64, 0u64);
        for (a, b) in self.rgba.as_chunks::<4>().0.iter().zip(other.rgba.as_chunks::<4>().0) {
            let d = (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap();
            sum += (0..4).map(|i| a[i].abs_diff(b[i]) as u64).sum::<u64>();
            max = max.max(d);
            seen += (d > 2) as u64;
        }
        Difference { max, mean: sum as f64 / self.rgba.len().max(1) as f64, visible: seen as f64 / (self.rgba.len() / 4).max(1) as f64 }
    }

    /// Grey where both are alike, bright where they differ.
    pub fn marked(&self, other: &Picture) -> Picture {
        let px = self.rgba.as_chunks::<4>().0.iter().zip(other.rgba.as_chunks::<4>().0);
        let rgba = px.flat_map(|(a, b)| {
            let d = (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap();
            let grey = ((a[0] as u32 + a[1] as u32 + a[2] as u32) / 9) as u8;
            if d == 0 { [grey, grey, grey, 255] } else { [d.saturating_mul(8).max(90), grey / 2, grey / 2, 255] }
        });
        Picture { w: self.w, h: self.h, rgba: rgba.collect() }
    }

    /// Compares with the PNG at `path` (relative to the crate being tested). To accept a new look, run the test
    /// with `HAYAI_BLESS=1`, look at the file and check it in. On failure the new picture and a map of the
    /// differences are written next to each other in `target/pictures`.
    #[track_caller]
    pub fn assert_like(&self, path: impl AsRef<Path>, t: Tolerance) {
        let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
        let path = root.join(path);
        if std::env::var_os("HAYAI_BLESS").is_some() {
            return self.save(&path).unwrap();
        }
        let out = root.join("target/pictures").join(path.file_stem().unwrap());
        let write = |what: &str, p: &Picture| {
            let to = out.with_extension(format!("{what}.png"));
            p.save(&to).unwrap();
            to.display().to_string()
        };
        let old = match Picture::load(&path) {
            Ok(p) => p,
            Err(e) => panic!("{}: {e}. The picture now is {}. Run with HAYAI_BLESS=1 to accept it.", path.display(), write("new", self)),
        };
        assert_eq!((self.w, self.h), (old.w, old.h), "{} has another size; the picture now is {}", path.display(), write("new", self));
        let px = self.rgba.as_chunks::<4>().0.iter().zip(old.rgba.as_chunks::<4>().0);
        let off = px.filter(|(a, b)| (0..4).any(|i| a[i].abs_diff(b[i]) > t.channel)).count();
        let share = off as f64 / (old.w * old.h).max(1) as f64;
        assert!(
            share <= t.pixels,
            "{off} pixels ({:.3}%) differ from {}: {:?}\nnow: {}\ndifferences: {}\nRun with HAYAI_BLESS=1 to accept it.",
            share * 100.0, path.display(), self.difference(&old), write("new", self), write("diff", &self.marked(&old))
        );
    }

    // ---- PNG ----

    /// Writes a PNG file.
    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        if let Some(d) = path.as_ref().parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, self.png())
    }
    /// Reads a PNG file.
    pub fn load(path: impl AsRef<Path>) -> Result<Picture, String> {
        Self::from_png(&std::fs::read(path).map_err(|e| e.to_string())?)
    }

    /// The bytes of a PNG file.
    pub fn png(&self) -> Vec<u8> {
        let row = self.w as usize * 4;
        let mut raw = Vec::with_capacity(self.rgba.len() + self.h as usize);
        for y in 0..self.h as usize {
            raw.push(2); // each row as the difference to the one above
            let at = |y: usize, x: usize| self.rgba[y * row + x];
            raw.extend((0..row).map(|x| if y == 0 { at(y, x) } else { at(y, x).wrapping_sub(at(y - 1, x)) }));
        }
        let data = yazi::compress(&raw, yazi::Format::Zlib, yazi::CompressionLevel::Default).unwrap();
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8; 4], d: &[u8]| {
            out.extend((d.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(d);
            let crc = crc(&out[out.len() - d.len() - 4..]);
            out.extend(crc.to_be_bytes());
        };
        let mut head = [self.w.to_be_bytes(), self.h.to_be_bytes()].concat();
        head.extend([8, 6, 0, 0, 0]);
        chunk(b"IHDR", &head);
        chunk(b"IDAT", &data);
        chunk(b"IEND", &[]);
        out
    }

    /// Reads the PNGs that `png` and screenshot tools write.
    pub fn from_png(b: &[u8]) -> Result<Picture, String> {
        let (w, h, rgba) = crate::text::png::decode(b, 1 << 15).ok_or("not a PNG this can read")?;
        Ok(Picture { w, h, rgba })
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.w, self.h)
    }
}

fn crc(b: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 }));
    !b.iter().fold(!0, |c, v| table[((c ^ *v as u32) & 255) as usize] ^ c >> 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn png_there_and_back() {
        let p = Picture { w: 37, h: 21, rgba: (0..37 * 21 * 4).map(|i| (i * i / 7) as u8).collect() };
        let q = Picture::from_png(&p.png()).unwrap();
        assert!(p == q);
        assert_eq!(p.difference(&q), Difference { max: 0, mean: 0.0, visible: 0.0 });
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
    }
}
