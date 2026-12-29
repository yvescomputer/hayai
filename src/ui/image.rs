//! Pictures: `image()` as an element, `picture()` as a handle to load ahead or draw on a canvas.
//!
//! Files are read and decoded on worker threads, in the size they are shown. All uses of one picture share
//! its texture, which goes away a few seconds after the last use.

use super::{
    decode::{Data, Decoded, Draw, Want, decode, premultiply, probe},
    res::TextureRef,
    *,
};
use crate::task::{Ticket, ticket};
use rustc_hash::{FxHashMap, FxHasher};
use std::{
    cell::Cell,
    hash::{Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::Weak,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

/// How a picture fills a box of another shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fit {
    /// Fills the box and cuts off what does not fit.
    #[default]
    Cover,
    /// Shows all of it and leaves room free.
    Contain,
    /// Stretches it.
    Fill,
}

/// Where a picture comes from: the bytes of a png, jpeg, webp or svg file, the path of one, svg text, pixels, or
/// something that draws them.
pub struct ImageSource(From_);

enum From_ {
    Data(Data, u64),
    Pixels(u32, u32, Arc<[u8]>),
    Drawn(u32, u32, Draw),
    Ready(Picture),
}

fn number(of: impl Hash) -> u64 {
    let mut h = FxHasher::default();
    of.hash(&mut h);
    h.finish()
}
impl ImageSource {
    /// Pixels as they are: red, green, blue and alpha, one byte each, colours not multiplied by alpha.
    /// Many of them (more than 512 x 512) are prepared in the background, like files.
    pub fn rgba(w: u32, h: u32, pixels: impl Into<Arc<[u8]>>) -> ImageSource {
        ImageSource(From_::Pixels(w, h, pixels.into()))
    }
    /// A drawing of your own, such as the page of a document: `draw` is asked for its pixels (as for `rgba`) in exactly
    /// the size it is shown, on another thread, and again when that size changes. The last ones are shown until then.
    /// `w` and `h` are its own size, for an `image` that has none.
    pub fn drawn(w: u32, h: u32, draw: impl Fn(u32, u32) -> Vec<u8> + Send + Sync + 'static) -> ImageSource {
        ImageSource(From_::Drawn(w.max(1), h.max(1), Arc::new(draw)))
    }
}
impl From<&'static [u8]> for ImageSource {
    fn from(b: &'static [u8]) -> Self {
        ImageSource(From_::Data(Data::Static(b), number((b.as_ptr(), b.len()))))
    }
}
impl<const N: usize> From<&'static [u8; N]> for ImageSource {
    fn from(b: &'static [u8; N]) -> Self {
        b[..].into()
    }
}
impl From<Arc<[u8]>> for ImageSource {
    fn from(b: Arc<[u8]>) -> Self {
        let n = number(&b);
        ImageSource(From_::Data(Data::Shared(b), n))
    }
}
impl From<Vec<u8>> for ImageSource {
    fn from(b: Vec<u8>) -> Self {
        Arc::<[u8]>::from(b).into()
    }
}
impl From<PathBuf> for ImageSource {
    fn from(p: PathBuf) -> Self {
        let n = number(&p);
        ImageSource(From_::Data(Data::File(p), n))
    }
}
impl From<&std::path::Path> for ImageSource {
    fn from(p: &std::path::Path) -> Self {
        p.to_path_buf().into()
    }
}
/// The path of a file, or the text of an svg.
impl From<&str> for ImageSource {
    fn from(s: &str) -> Self {
        if s.trim_start().starts_with('<') { s.as_bytes().to_vec().into() } else { PathBuf::from(s).into() }
    }
}
impl From<String> for ImageSource {
    fn from(s: String) -> Self {
        s.as_str().into()
    }
}
impl From<Picture> for ImageSource {
    fn from(p: Picture) -> Self {
        ImageSource(From_::Ready(p))
    }
}

/// A picture that is loading or loaded. Clones are the same picture.
pub struct Picture(Rc<Source>);

struct Source {
    number: u64,
    /// None for a few pixels, which are uploaded right away.
    data: Option<Data>,
    state: RefCell<State>,
    /// Set when nobody wants it any more, so waiting work is skipped.
    gone: Arc<AtomicBool>,
}

impl Source {
    // A hash selects a cache slot. Compare the source before sharing its texture.
    fn matches(&self, data: &Data) -> bool {
        match (&self.data, data) {
            (Some(Data::Static(a)), Data::Static(b)) => std::ptr::eq(*a, *b),
            (Some(Data::Shared(a)), Data::Shared(b)) => Arc::ptr_eq(a, b) || a == b,
            (Some(Data::File(a)), Data::File(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Default)]
struct State {
    natural: Option<(u32, u32)>,
    vector: bool,
    error: Option<String>,
    copies: Vec<Copy_>,
    asked: Option<Want>,
    /// Memory was short: what is there has to do.
    limited: bool,
    /// Who drew or measured it since the last change, and how large.
    users: Vec<(El, Want)>,
}

struct Copy_ {
    size: (u32, u32),
    texture: TextureRef,
    /// A few pixels that cannot be loaded again are kept.
    pixels: Option<Arc<[u8]>>,
}

struct Shared {
    all: FxHashMap<u64, Weak<Source>>,
    /// Not used any more. They stay for a moment, because scrolling back is common.
    idle: Vec<Rc<Source>>,
    sweeping: bool,
    bytes: u64,
    most: u64,
}

thread_local!(static SHARED: RefCell<Shared> = RefCell::new(Shared { all: Default::default(), idle: vec![], sweeping: false, bytes: 0, most: 512 << 20 }));

/// Bytes of pixels that are quicker prepared here than sent to a thread and back.
const AT_ONCE: usize = 1 << 20;
const IDLE_FOR: Duration = Duration::from_secs(5);
const IDLE_BYTES: u64 = 96 << 20;

/// How much memory pictures may use on the GPU, in bytes. When it runs short, new ones are loaded in lower
/// resolution. The default is 512 MB.
pub fn set_image_memory(bytes: u64) {
    SHARED.with(|s| s.borrow_mut().most = bytes);
}

/// Bytes of GPU memory pictures use now.
pub fn image_memory() -> u64 {
    SHARED.with(|s| s.borrow().bytes)
}

impl Clone for Picture {
    fn clone(&self) -> Self {
        Picture(self.0.clone())
    }
}
impl PartialEq for Picture {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if Rc::strong_count(&self.0) == 1 && self.0.data.is_some() && !self.0.state.borrow().copies.is_empty() {
            _ = SHARED.try_with(|s| s.borrow_mut().idle.push(self.0.clone()));
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
        let bytes: u64 = self.state.get_mut().copies.iter().map(Copy_::bytes).sum();
        // While `SHARED` is being changed it does this itself.
        _ = SHARED.try_with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                s.bytes = s.bytes.saturating_sub(bytes);
                if s.all.get(&self.number).is_some_and(|w| w.strong_count() == 0) {
                    s.all.remove(&self.number);
                }
            }
        });
    }
}

impl Copy_ {
    fn bytes(&self) -> u64 {
        // The smaller copies the GPU makes take another third.
        self.size.0 as u64 * self.size.1 as u64 * 16 / 3
    }
}

/// Frees what has not been used for a while. Called before every commit; costs nothing without pictures.
pub(crate) fn tidy() {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        if s.idle.is_empty() {
            return;
        }
        let bytes = |i: &Rc<Source>| i.state.borrow().copies.iter().map(Copy_::bytes).sum::<u64>();
        // Oldest first, and never more than a fixed amount.
        let mut total: u64 = s.idle.iter().map(bytes).sum();
        let mut gone = vec![];
        while total > IDLE_BYTES && !s.idle.is_empty() {
            let i = s.idle.remove(0);
            total -= bytes(&i);
            gone.push(i);
        }
        let start = !std::mem::replace(&mut s.sweeping, true);
        drop(s);
        drop(gone);
        if start {
            crate::task::after(IDLE_FOR, sweep);
        }
    });
}

fn sweep() {
    let old = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.sweeping = false;
        std::mem::take(&mut s.idle)
    });
    drop(old);
}

/// Prepares a picture for `image()` or a canvas. Loading starts when it is first shown.
pub fn picture(from: impl Into<ImageSource>) -> Picture {
    let new = |number, data| {
        Picture(Rc::new(Source { number, data, state: RefCell::default(), gone: Arc::default() }))
    };
    match from.into().0 {
        From_::Ready(p) => p,
        From_::Data(data, number) => {
            let old = SHARED.with(|s| {
                let mut s = s.borrow_mut();
                let old = s.all.get(&number).and_then(Weak::upgrade).filter(|i| i.matches(&data))?;
                s.idle.retain(|i| !Rc::ptr_eq(i, &old));
                Some(old)
            });
            if let Some(s) = old {
                return Picture(s);
            }
            let known = match &data {
                Data::Static(b) => probe(b),
                Data::Shared(b) => probe(b),
                _ => None,
            };
            let p = new(number, Some(data));
            if let Some((size, vector)) = known {
                let mut s = p.0.state.borrow_mut();
                (s.natural, s.vector) = (Some(size), vector);
            }
            SHARED.with(|s| s.borrow_mut().all.insert(number, Rc::downgrade(&p.0)));
            p
        }
        From_::Drawn(w, h, draw) => {
            let p = new(0, Some(Data::Drawn(w, h, draw)));
            let mut s = p.0.state.borrow_mut();
            (s.natural, s.vector) = (Some((w, h)), true);
            drop(s);
            p
        }
        From_::Pixels(w, h, px) => {
            let later = px.len() > AT_ONCE;
            let p = new(0, later.then(|| Data::Pixels(w, h, px.clone())));
            let mut s = p.0.state.borrow_mut();
            if w == 0 || h == 0 || w.max(h) > 8192 || px.len() as u64 != w as u64 * h as u64 * 4 {
                s.error = Some(format!("{} bytes are not {w} x {h} pixels, or that is more than 8192 a side", px.len()));
            } else {
                s.natural = Some((w, h));
                if later {
                    drop(s);
                    return p;
                }
                let px = if px.chunks_exact(4).all(|p| p[3] == 255) {
                    px
                } else {
                    let mut own = px.to_vec();
                    premultiply(&mut own);
                    own.into()
                };
                s.add((w, h), px, true);
            }
            drop(s);
            p
        }
    }
}

impl State {
    /// Lets go of copies that the renderer lost.
    fn renew(&mut self) {
        for c in self.copies.extract_if(.., |c| c.texture.lost()).collect::<Vec<_>>() {
            SHARED.with(|s| s.borrow_mut().bytes -= c.bytes());
            if let Some(px) = c.pixels {
                self.add(c.size, px, true);
            }
        }
    }
    fn add(&mut self, (w, h): (u32, u32), pixels: Arc<[u8]>, keep: bool) {
        let c = Copy_ { size: (w, h), pixels: keep.then(|| pixels.clone()), texture: TextureRef::new(Texture { w, h, format: PixelFormat::Rgba8, pixels, mips: true }) };
        SHARED.with(|s| s.borrow_mut().bytes += c.bytes());
        self.copies.push(c);
    }
}

impl Picture {
    /// Its own size in pixels, once that is known. For bytes that is right away.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.0.state.borrow().natural
    }
    /// Why it could not be loaded.
    pub fn error(&self) -> Option<String> {
        self.0.state.borrow().error.clone()
    }
    /// Whether it can be shown.
    pub fn loaded(&self) -> bool {
        !self.0.state.borrow().copies.is_empty()
    }

    /// Makes sure there is a copy good enough for `want`, now or later. True if there is.
    fn ask(&self, el: El, want: Want) -> bool {
        let mut s = self.0.state.borrow_mut();
        s.renew();
        let Some(data) = self.0.data.as_ref().filter(|_| s.error.is_none()) else { return true };
        if !s.users.contains(&(el, want)) {
            s.users.push((el, want));
        }
        if let Some(n) = s.natural {
            let (need, vector) = (want.size(n, s.vector, 0), s.vector);
            if s.copies.iter().any(|c| if vector { c.size == need } else { c.size.0 >= need.0 && c.size.1 >= need.1 }) {
                return true;
            }
        }
        if s.limited {
            // Try again only once all of it fits.
            let full = s.natural.map_or(0, |n| Copy_::bytes_of(want.size(n, s.vector, 0)));
            if SHARED.with(|s| s.borrow().bytes + full > s.borrow().most) {
                return true;
            }
        }
        if s.asked.is_none() {
            s.asked = Some(want);
            // Under pressure, everything new comes in at half the size or less.
            let (used, most) = SHARED.with(|s| (s.borrow().bytes, s.borrow().most));
            let mut halvings = 0;
            if let Some(n) = s.natural {
                let size = |l| Copy_::bytes_of(want.size(n, s.vector, l));
                while used + size(halvings) > most && halvings < 8 {
                    halvings += 1;
                }
            } else if used > most / 4 * 3 {
                halvings = 1;
            }
            let source = Rc::downgrade(&self.0);
            let reply = ticket(move |r: Option<Result<Decoded, String>>| {
                if let (Some(s), Some(r)) = (source.upgrade(), r) {
                    arrived(&Picture(s), r, halvings > 0);
                }
            });
            work(Job { data: data.clone(), want, halvings, gone: self.0.gone.clone(), reply });
        }
        false
    }

    /// Draws it into `rect` (x y w h, physical pixels). Returns whether something could be drawn, and whether that is final.
    pub(crate) fn show(&self, el: El, rect: [f32; 4], fit: Fit, radii: [f32; 4], smoothing: f32, tint: Color, out: &mut Content) -> (bool, bool) {
        let [x, y, w, h] = rect;
        if w < 1.0 || h < 1.0 {
            return (true, true);
        }
        let want = Want::Box(w as u32, h as u32, fit);
        let done = self.ask(el, want);
        let s = self.0.state.borrow();
        let Some(n) = s.natural else { return (false, done) };
        let need = want.size(n, s.vector, 0);
        // The smallest that is large enough, or else the largest.
        let best = s.copies.iter().filter(|c| c.size.0 >= need.0).min_by_key(|c| c.size.0).or(s.copies.iter().max_by_key(|c| c.size.0));
        let Some(c) = best else { return (false, done) };
        let shown = want.shown(n);
        let (mut rect, mut uv) = (rect, [0.0, 0.0, 1.0, 1.0]);
        match fit {
            Fit::Fill => {}
            Fit::Cover => {
                let (u, v) = ((w / shown.0).min(1.0), (h / shown.1).min(1.0));
                uv = [(1.0 - u) / 2.0, (1.0 - v) / 2.0, (1.0 + u) / 2.0, (1.0 + v) / 2.0];
            }
            Fit::Contain => {
                let (sw, sh) = (shown.0.round().clamp(1.0, w), shown.1.round().clamp(1.0, h));
                rect = [x + ((w - sw) / 2.0).round(), y + ((h - sh) / 2.0).round(), sw, sh];
            }
        }
        let max = rect[2].min(rect[3]) / 2.0;
        out.sprite(c.texture.id(), Sprite { rect, uv, radii: radii.map(|r| r.min(max)), smoothing, tint: tint.0, ..Default::default() });
        (true, done)
    }
}

impl Copy_ {
    fn bytes_of(size: (u32, u32)) -> u64 {
        size.0 as u64 * size.1 as u64 * 16 / 3
    }
}

/// A decoded picture is back on the app thread.
fn arrived(p: &Picture, r: Result<Decoded, String>, reduced: bool) {
    let mut redo = Redo::Layout;
    let users = {
        let mut s = p.0.state.borrow_mut();
        if s.natural.is_some() {
            redo = Redo::Paint;
        }
        s.asked = None;
        match r {
            Ok(d) => {
                (s.natural, s.vector) = (Some(d.natural), d.vector);
                let size = (d.w, d.h);
                // Keep what somebody still needs, drop the rest.
                let needs: Vec<(u32, u32)> = s.users.iter().map(|u| u.1.size(d.natural, d.vector, 0)).collect();
                let (old, mut freed) = (std::mem::take(&mut s.copies), 0);
                for c in old {
                    if d.vector && needs.contains(&c.size) && c.size != size { s.copies.push(c) } else { freed += c.bytes() }
                }
                SHARED.with(|s| s.borrow_mut().bytes -= freed);
                s.add(size, d.pixels, false);
                s.limited = reduced;
            }
            Err(e) => {
                let what = match &p.0.data {
                    Some(Data::File(f)) => f.display().to_string(),
                    _ => "picture".into(),
                };
                eprintln!("hayai: {what}: {e}");
                s.error = Some(e);
            }
        }
        std::mem::take(&mut s.users)
    };
    for (el, _) in users {
        if ui(|u| !u.n(el.0).live) {
            continue;
        }
        let call = el.with_widget(|w: &mut Shown| {
            let same = w.pic.as_ref() == Some(p);
            (redo, if same { w.news(el) } else { None })
        });
        match call {
            Some(call) => {
                if let Some((f, r)) = call {
                    f(&r)
                }
            }
            None => _ = el.repaint(),
        }
    }
}

// ---- Workers ----

struct Job {
    data: Data,
    want: Want,
    halvings: u32,
    gone: Arc<AtomicBool>,
    reply: Ticket<Option<Result<Decoded, String>>>,
}

static JOBS: Mutex<(Vec<Job>, usize)> = Mutex::new((vec![], 0));
/// Held while the last picture is on its way to the GPU: some milliseconds for one as large as a screen. Several at
/// once would hold up a frame.
static SENDING: Mutex<()> = Mutex::new(());

fn work(j: Job) {
    let most = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4);
    let start = {
        let mut q = JOBS.lock().unwrap();
        q.0.push(j);
        let start = q.1 < most;
        q.1 += start as usize;
        start
    };
    if start {
        std::thread::Builder::new().name("pictures".into()).spawn(|| {
            loop {
                let mut q = JOBS.lock().unwrap();
                // The newest first: that is what is on screen now.
                let Some(j) = q.0.pop() else {
                    q.1 -= 1;
                    return;
                };
                drop(q);
                let r = (!j.gone.load(Ordering::Relaxed)).then(|| {
                    catch_unwind(AssertUnwindSafe(|| decode(&j.data, j.want, j.halvings))).unwrap_or_else(|_| Err("the file is broken".into()))
                });
                let bytes = r.iter().flatten().map(|d| d.pixels.len()).sum::<usize>();
                if bytes > 0 {
                    let sending = SENDING.lock();
                    j.reply.send(r);
                    std::thread::sleep(Duration::from_micros(bytes as u64 / 4000));
                    drop(sending);
                } else {
                    j.reply.send(r);
                }
            }
        }).expect("could not start a thread");
    }
}

// ---- The element ----

type Loaded = Rc<dyn Fn(&Result<(u32, u32), String>)>;

struct Shown {
    pic: Option<Picture>,
    /// Shown until the new one is there.
    old: Option<Picture>,
    fit: Fit,
    tint: Color,
    placeholder: Fill,
    /// The shape of the element follows the picture.
    shapes: bool,
    loaded: Option<Loaded>,
    told: Cell<bool>,
    el: El,
}

impl Shown {
    /// What to call now that something is known about the picture.
    fn news(&mut self, el: El) -> Option<(Loaded, Result<(u32, u32), String>)> {
        let p = self.pic.as_ref()?;
        let (size, error, ready) = (p.size(), p.error(), p.loaded());
        if let Some(s) = size {
            self.shape(el, s);
        }
        let r = match error {
            Some(e) => Err(e),
            None if ready => Ok(size?),
            None => return None,
        };
        let f = self.loaded.clone().filter(|_| !self.told.get())?;
        self.told.set(true);
        Some((f, r))
    }
    fn shape(&mut self, el: El, s: (u32, u32)) {
        ui(|u| {
            let st = &mut u.nodes[el.0 as usize].st;
            if self.shapes || st.aspect.is_none() {
                self.shapes = true;
                st.aspect = Some(s.0 as f32 / s.1 as f32);
            }
        });
    }
}

impl Widget for Shown {
    fn scales(&self) -> bool {
        true
    }
    fn semantics(&mut self, s: &mut Semantics) {
        if s.role == Role::None {
            s.role = Role::Image;
        }
    }
    fn measure(&mut self, cx: &mut MeasureCx, width: f32) -> (f32, f32) {
        let Some(p) = &self.pic else { return (0.0, 0.0) };
        let Some((w, h)) = p.size() else {
            // Pass the available width so files are never decoded larger than they will be shown.
            p.ask(self.el, Want::Natural(cx.scale, if width > 0.0 { width } else { f32::INFINITY }));
            return (0.0, 0.0);
        };
        let k = (width / w as f32).min(1.0);
        (w as f32 * k, h as f32 * k)
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect;
        let rect = [r.x, r.y, r.w, r.h];
        let mut there = false;
        if let Some(p) = &self.pic {
            let done;
            (there, done) = p.show(self.el, rect, self.fit, cx.radii, cx.smoothing, self.tint, cx.out);
            if there || done {
                self.old = None;
            }
        }
        if let Some(old) = &self.old {
            there = old.show(self.el, rect, self.fit, cx.radii, cx.smoothing, self.tint, cx.out).0;
        }
        if !there && !self.placeholder.invisible() && r.w > 0.0 && r.h > 0.0 {
            let f = self.placeholder;
            cx.out.shape(Shape { rect, radii: cx.radii, smoothing: cx.smoothing, colors: f.colors, stops: f.stops, fill_kind: f.kind, geo: f.geo, ..Default::default() });
        }
        // The picture covers the element's own border.
        if let Some((w, a, b)) = cx.border {
            cx.out.shape(Shape { rect, radii: cx.radii, smoothing: cx.smoothing, border: [a.0, b.0], border_width: w, ..Default::default() });
        }
    }
}

/// Shows a picture. Without a size it takes its own, one logical pixel for each of its pixels, but never more
/// width than there is; with only a width or height, the other follows.
/// `radius` rounds the picture itself.
#[cfg_attr(feature = "dev", track_caller)]
pub fn image<M>(from: impl Prop<ImageSource, M>) -> El {
    let el = new_node(|_| ());
    let shown = Shown {
        pic: None, old: None, fit: Fit::default(), tint: rgb(0xFFFFFF), placeholder: rgb(0x808080).a(0.14).into(), shapes: false, loaded: None,
        told: Cell::new(false), el,
    };
    el.ext(|e| e.widget = Some(Rc::new(RefCell::new(shown))));
    from.bind(move |s| {
        let p = picture(s);
        let (gone, call) = shown_in(el, |w| {
            if w.pic.as_ref() == Some(&p) {
                return (Some(p), None);
            }
            let had = w.pic.replace(p);
            w.told.set(false);
            // Keep showing the last one that was there.
            let gone = if had.as_ref().is_some_and(Picture::loaded) { std::mem::replace(&mut w.old, had) } else { had };
            (gone, w.news(el))
        });
        drop(gone);
        if let Some((f, r)) = call {
            f(&r)
        }
    });
    el
}

/// The files pictures come from right now.
#[cfg(feature = "dev")]
pub(crate) fn files() -> Vec<PathBuf> {
    SHARED.with(|s| {
        s.borrow().all.values().filter_map(Weak::upgrade).filter_map(|p| if let Some(Data::File(f)) = &p.data { Some(f.clone()) } else { None }).collect()
    })
}
/// Reads a file again and shows what is in it now; until that is ready, what was there before.
#[cfg(feature = "dev")]
pub(crate) fn reload(file: PathBuf) {
    let ImageSource(From_::Data(data, number)) = file.clone().into() else { return };
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        if s.all.get(&number).and_then(Weak::upgrade).is_some_and(|p| p.matches(&data)) {
            s.all.remove(&number);
        }
    });
    let all: Vec<NodeId> = ui(|u| u.nodes.iter().filter(|(_, n)| n.ext.as_ref().is_some_and(|e| e.widget.is_some())).map(|(i, _)| i).collect());
    for i in all {
        let gone = El(i).with_widget(|w: &mut Shown| {
            if w.pic.as_ref().is_none_or(|p| !p.0.matches(&data)) {
                return (Redo::Nothing, None);
            }
            let had = w.pic.replace(picture(file.clone()));
            (Redo::Layout, if had.as_ref().is_some_and(Picture::loaded) { std::mem::replace(&mut w.old, had) } else { had })
        });
        drop(gone);
    }
}

#[track_caller]
fn shown_in<T>(el: El, f: impl FnOnce(&mut Shown) -> T) -> T {
    el.with_widget(|w: &mut Shown| (Redo::Layout, f(w))).expect("this is only for `image`")
}

impl El {
    /// How an image fills its box.
    #[track_caller]
    pub fn fit(self, f: Fit) -> El {
        shown_in(self, |w| w.fit = f);
        self
    }
    /// Shown while an image loads, and when it cannot be shown.
    #[track_caller]
    pub fn placeholder(self, f: impl Into<Fill>) -> El {
        shown_in(self, |w| w.placeholder = f.into());
        self
    }
    /// Multiplies an image with a colour.
    #[track_caller]
    pub fn tint<M>(self, c: impl Prop<Color, M>) -> El {
        c.bind(move |c| shown_in(self, |w| w.tint = c));
        self
    }
    /// Called once an image is there, with its size, or cannot be shown, with the reason.
    #[track_caller]
    pub fn on_load(self, f: impl Fn(&Result<(u32, u32), String>) + 'static) -> El {
        let call = shown_in(self, |w| {
            w.loaded = Some(Rc::new(f));
            w.news(self)
        });
        if let Some((f, r)) = call {
            f(&r)
        }
        self
    }
}

#[cfg(all(test, feature = "images"))]
mod tests {
    use super::*;
    use crate::testing::TestApp;

    #[test]
    fn different_sources_with_the_same_hash_do_not_share_a_picture() {
        let make = |bytes: &[u8]| picture(ImageSource(From_::Data(Data::Shared(bytes.into()), 42)));
        let a = make(b"first");
        assert!(a == make(b"first"));
        let b = make(b"other");
        assert!(a != b);
        drop(a);
        assert!(b == make(b"other"));
        assert!(b != picture(ImageSource(From_::Data(Data::File("other".into()), 42))));
    }

    #[test]
    fn width_constrained_file_image_decodes_only_what_is_shown() {
        let dir = std::env::temp_dir().join(format!("hayai_img_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("wide.png");
        let (w, h) = (1600u32, 1200u32);
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(png::ColorType::Rgb);
            e.set_compression(png::Compression::Fast);
            e.write_header().unwrap().write_image_data(&vec![128u8; (w * h * 3) as usize]).unwrap();
        }
        std::fs::write(&path, &out).unwrap();
        let mut app = TestApp::new(800.0, 600.0, {
            let path = path.clone();
            move || col().align(Align::Start).child(image(path.clone()).w(200.0))
        });
        app.wait_background();
        let mem = image_memory();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(mem, 200 * 150 * 16 / 3, "expected 200x150 texture, got {mem} bytes");
    }
}
