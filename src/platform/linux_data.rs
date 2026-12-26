//! What can be copied and dragged, and in which forms. How it gets from one app to another is up to the desktop.

use super::linux_portal::{path_from_uri, uri_from_path};
use crate::{input::Input, scene::DragData};
use std::{
    io::{Read, Write},
    os::fd::{AsRawFd, OwnedFd},
    sync::{Arc, OnceLock},
    time::UNIX_EPOCH,
};

pub const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];
pub const IMAGE: [&str; 5] = ["image/png", "image/webp", "image/jpeg", "image/gif", "image/bmp"];
pub const FILES: &str = "text/uri-list";

/// Offered with everything this app copies, so it knows its own things when it sees them.
pub fn mark() -> &'static str {
    static MARK: OnceLock<String> = OnceLock::new();
    MARK.get_or_init(|| format!("application/x-hayai-{}-{}", std::process::id(), UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos())))
}

/// What this app offers to others, with the names of its forms.
pub struct Payload(pub Vec<(Vec<&'static str>, Arc<[u8]>)>);
impl Payload {
    pub fn text(s: &str) -> Payload {
        Payload(vec![(TEXT.into(), s.as_bytes().into())])
    }
    pub fn image(png: Arc<[u8]>) -> Payload {
        Payload(vec![(vec![IMAGE[0]], png)])
    }
    pub fn dragged(d: &DragData) -> Payload {
        let mut p = vec![];
        if !d.files.is_empty() {
            let list: String = d.files.iter().map(|f| uri_from_path(f) + "\r\n").collect();
            p.push((vec![FILES], list.as_bytes().into()));
        }
        if let Some(t) = &d.text {
            p.push((TEXT.into(), t.as_bytes().into()));
        }
        Payload(p)
    }
    pub fn get(&self, kinds: &[&str]) -> Option<Arc<[u8]>> {
        self.0.iter().find(|p| p.0.iter().any(|k| kinds.contains(k))).map(|p| p.1.clone())
    }
    /// The first of these kinds it has.
    pub fn pick(&self, kinds: &[&'static str]) -> Option<(&'static str, Arc<[u8]>)> {
        kinds.iter().find_map(|k| Some((*k, self.get(&[k])?)))
    }
    pub fn send(&self, kind: &str, to: OwnedFd) {
        let Some(data) = self.get(&[kind]) else { return };
        helper(move || _ = std::fs::File::from(to).write_all(&data));
    }
}

pub fn helper(f: impl FnOnce() + Send + 'static) {
    _ = std::thread::Builder::new().name("data".into()).stack_size(128 << 10).spawn(f);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Want {
    Text,
    Image,
    /// Files, else text, else an image.
    Any,
}

impl Want {
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Want::Text => &TEXT,
            Want::Image => &IMAGE,
            Want::Any => &[FILES, TEXT[0], TEXT[1], TEXT[2], TEXT[3], TEXT[4], IMAGE[0], IMAGE[1], IMAGE[2], IMAGE[3], IMAGE[4]],
        }
    }
}

/// What was pasted, from its bytes and what kind they are.
pub fn pasted(kind: &str, b: Vec<u8>) -> Input {
    if IMAGE.contains(&kind) {
        return Input::PasteImage(b.into());
    }
    let s = string(b);
    let paths: Vec<_> = if kind == FILES { s.lines().filter_map(path_from_uri).collect() } else { vec![] };
    // A list of links to pages is text, too.
    if paths.is_empty() { Input::Paste(s) } else { Input::PasteFiles(paths) }
}

/// What was dropped, from its bytes.
pub fn dropped(files: bool, b: Vec<u8>) -> Input {
    let s = string(b);
    let paths: Vec<_> = if files { s.lines().filter_map(path_from_uri).collect() } else { vec![] };
    // A list of links to pages is text, too.
    if paths.is_empty() { Input::DropText(s.trim_end().into()) } else { Input::Drop(paths) }
}

/// Data others send can be large, but not endless.
pub const MOST: u64 = 1 << 30;

pub fn read(from: OwnedFd) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut f = std::fs::File::from(from).take(MOST);
    loop {
        // An app that hangs must not keep a thread waiting for ever.
        let mut poll = libc::pollfd { fd: f.get_ref().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut poll, 1, 10_000) } <= 0 {
            return None;
        }
        let at = out.len();
        out.resize(at + (64 << 10), 0);
        let n = f.read(&mut out[at..]).ok()?;
        out.truncate(at + n);
        if n == 0 {
            return Some(out);
        }
    }
}

pub fn string(b: Vec<u8>) -> String {
    String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// The picture for things being dragged: a sheet of paper, or a small pile of them for several files.
/// Drawn 40 logical pixels wide and high. ARGB, premultiplied.
pub fn card(scale: u32, files: usize) -> (u32, Vec<u8>) {
    let side = 40 * scale;
    let mut out = vec![0u8; (side * side * 4) as usize];
    let mut rect = |x: f32, y: f32, w: f32, h: f32, r: f32, c: [f32; 4], soft: f32| {
        let s = scale as f32;
        for py in 0..side {
            for px in 0..side {
                let (dx, dy) = (((px as f32 + 0.5) / s - x - w / 2.0).abs() - w / 2.0 + r, ((py as f32 + 0.5) / s - y - h / 2.0).abs() - h / 2.0 + r);
                let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let a = (0.5 - d * s / (1.0 + soft * s)).clamp(0.0, 1.0) * c[3];
                let i = ((py * side + px) * 4) as usize;
                for (k, v) in [c[2], c[1], c[0], 1.0].into_iter().enumerate() {
                    out[i + k] = (v * a * 255.0 + out[i + k] as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
    };
    for i in (0..files.clamp(1, 3)).rev() {
        let o = i as f32 * 3.0;
        rect(5.0 + o, 5.0 + o, 24.0, 30.0, 4.0, [0.0, 0.0, 0.0, 0.28], 4.0);
        rect(4.0 + o, 3.0 + o, 24.0, 30.0, 4.0, [0.80, 0.82, 0.86, 1.0], 0.0);
        rect(4.5 + o, 3.5 + o, 23.0, 29.0, 3.5, [0.98, 0.98, 0.99, 1.0], 0.0);
    }
    for (i, w) in [14.0, 16.0, 10.0].into_iter().enumerate() {
        rect(8.0, 10.0 + i as f32 * 5.0, w, 2.0, 1.0, [0.62, 0.65, 0.71, 1.0], 0.0);
    }
    (side, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_pasted_follows_from_its_kind() {
        let kind = |k: &str, b: &str| pasted(k, b.as_bytes().to_vec());
        assert_eq!(kind(FILES, "# copied\r\nfile:///tmp/a%20b\r\nfile:///tmp/c\r\n"), Input::PasteFiles(vec!["/tmp/a b".into(), "/tmp/c".into()]));
        assert_eq!(kind(FILES, "https://example.com\n"), Input::Paste("https://example.com\n".into()));
        assert_eq!(kind("text/plain", "file:///tmp/c"), Input::Paste("file:///tmp/c".into()));
        assert_eq!(kind("image/webp", "RIFF"), Input::PasteImage((*b"RIFF").into()));
        // Files first, and a picture only if there are no words.
        let p = Payload(vec![(vec![IMAGE[0]], [1].into()), (TEXT.into(), [2].into())]);
        assert_eq!(p.pick(Want::Any.kinds()).unwrap().0, TEXT[0]);
        assert_eq!(p.pick(Want::Image.kinds()).unwrap().1[..], [1]);
    }
}
