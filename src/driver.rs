//! The platform-independent half of the render thread: layers, scrolling, animation and frame timing.
//! A platform feeds it input and refreshes and asks when to draw. It never waits for app code,
//! except for a moment when rows are missing from the screen or a window was resized.

use crate::{app::{AppEvent, Wake}, base::*, clock::now, input::*, motion::{Moves, resized, targets}, render::*, scene::*, scrolling::Scroll};
use reuse::{Around, Marks, Part, View};
use rustc_hash::FxHashMap;
use std::{
    sync::{Arc, mpsc::{Receiver, Sender, TryRecvError}},
    time::{Duration, Instant},
};

pub(crate) mod renderers;
mod reuse;
#[cfg(test)]
mod tests;

struct Layer {
    props: Props,
    moves: Moves,
    children: Vec<LayerId>,
    content: Option<Stored>,
    scroll: Scroll,
    /// Where it was on screen in the last frame, for finding what the pointer is over.
    screen: [f32; 4],
    fresh: bool,
    awake: bool,
    /// Of what never stops: some of it was in view when it was last looked at.
    seen: bool,
    /// It moved in the last frame.
    moving: bool,
    part: Part,
}

struct Stored {
    id: Option<ContentId>,
    /// Kept until the final renderer has it.
    cpu: Option<Content>,
    runs: Vec<Run>,
    bounds: [f32; 4],
    /// Parts may lie on top of each other, so fading it needs a group.
    overlaps: bool,
    /// Has a shader that reads the time.
    live: bool,
    /// The layer's own box, for when it changes its size.
    own: Vec<Shape>,
}

/// Counters for the profiler. Times in seconds.
#[derive(Clone, Copy, Default, Debug)]
pub struct FrameStats {
    /// Drawn since the window opened.
    pub frames: u64,
    /// What the last one took on the processor.
    pub cpu: f32,
    /// What the last one took on the graphics card, where that is known.
    pub gpu: f32,
    /// How many came later than they should have.
    pub late: u64,
    /// How long before the screen's refresh a frame is meant to be done.
    pub margin: f32,
}

struct Win {
    id: WindowId,
    raw: RawWindow,
    attached: bool,
    root: Option<LayerId>,
    over: Option<LayerId>,
    clear: [f32; 4],
    size: (f32, f32),
    physical: (u32, u32),
    scale: f32,
    serial: u32,
    laid_out: u32,
    /// Answers of the app to anything before this are too old: the renderer had nothing yet.
    least: u32,
    /// What the app's lengths were multiplied with, for those physical pixels.
    laid_scale: f32,
    dirty: bool,
    animating: bool,
    /// A frame is with the desktop and it has not asked for another.
    waiting: bool,
    asked: Instant,
    /// Nothing was shown since, so `asked` is only where that refresh must have been.
    guessed: bool,
    last_draw: Instant,
    period: f32,
    /// What drawing a frame takes, CPU and GPU together.
    cost: f32,
    margin: f32,
    pointer: Option<(f32, f32)>,
    /// Scrollbar being dragged: layer, axis, where it was grabbed.
    thumb: Option<(LayerId, usize, f32)>,
    /// The layer a touchpad gesture belongs to until the fingers lift.
    gesture: Option<LayerId>,
    last_finger: Instant,
    /// The area the wheel moves, until it pauses.
    wheel: Option<(LayerId, Instant)>,
    /// Content held by the pressed pointer.
    grab: Option<LayerId>,
    /// The app handles this touchpad gesture itself.
    forwards: bool,
    down: bool,
    mods: Mods,
    /// Areas whose scrollbars know that the pointer is there.
    pointed: Vec<LayerId>,
    /// When something changes although nothing moves now.
    later: Option<Instant>,
    /// How many frames there were when another renderer took over and its first was still to come.
    replaced_at: Option<u64>,
    stats: FrameStats,
    /// How many frames were put together, also those that were not drawn because they looked like the one before.
    made: u64,
    resized: Instant,
    /// The picture is bigger than the window until resizing stops.
    roomy: bool,
    /// The last frame, and whether parts of it can go into the next one.
    frame: Frame,
    known: bool,
    lcd: bool,
}

/// How a test drives everything from one thread.
pub(crate) struct ByHand {
    /// Seconds the next frame moves animations.
    pub step: f32,
    /// Lets the app do what it has to do now.
    pub app: Box<dyn FnMut()>,
}

pub struct Driver {
    renderer: Option<Box<dyn Renderer>>,
    by: renderers::Renderers,
    /// What went wrong in it, until `repair` looks.
    broken: Option<String>,
    /// The stand-in, until its successor's first frame has had time to replace what it showed.
    retired: Option<Box<dyn Renderer>>,
    /// A stand-in is drawing: keep everything, so the real renderer can take over.
    temporary: bool,
    kept_atlas: Vec<AtlasUpload>,
    kept_textures: FxHashMap<TextureId, Texture>,
    kept_shaders: FxHashMap<ShaderId, Arc<str>>,
    layers: Vec<Option<Box<Layer>>>,
    awake: Vec<LayerId>,
    /// Those of them that are somewhere else in the next frame.
    stirred: Vec<LayerId>,
    /// Some of these were removed, and their numbers may come back.
    outdated: bool,
    windows: Vec<Win>,
    commits: Receiver<Commit>,
    app: Sender<AppEvent>,
    requests: Vec<Request>,
    /// The app wants to hear about the next refresh.
    tell: bool,
    /// Memory for the next frame, and while that is being made, the last one.
    frame: Frame,
    last: Frame,
    /// What the group being collected covers, x0 y0 x1 y1.
    touched: [f32; 4],
    /// Something visible changes by itself.
    live: bool,
    /// How many groups are being collected right now.
    groups: u32,
    /// Layers on their way to another place, drawn last.
    flying: Vec<(LayerId, Place)>,
    /// The platform's touchpad glides by itself after the fingers lift.
    pub system_momentum: bool,
    /// Pixels of the largest screen, if the platform knows: windows seldom grow beyond that.
    pub screen: (u32, u32),
    /// Where the pointer is in the window being drawn.
    pointer: [f32; 2],
    drawing: u64,
    /// Up to where the frame being collected is the same as the last one. None: it is another one.
    same: Option<Marks>,
    /// Elements with a shared name that went away in the commit being applied, and where they were.
    gone: Vec<(u64, [f32; 4])>,
    calm: bool,
    started: Instant,
    /// Set by tests, which control time.
    pub(crate) by_hand: Option<ByHand>,
    dev: crate::dev::Frames,
    pub trace: bool,
}

#[cfg_attr(target_os = "macos", allow(dead_code))] // parts of it are for Wayland and Windows
impl Driver {
    pub(crate) fn new(commits: Receiver<Commit>, app: Sender<AppEvent>, started: Instant) -> Driver {
        Driver {
            renderer: None, by: Default::default(), broken: None, retired: None, temporary: true, kept_atlas: vec![], kept_textures: Default::default(), kept_shaders: Default::default(),
            layers: vec![], awake: vec![], outdated: false, stirred: vec![], windows: vec![], commits, app, requests: vec![], tell: false, frame: Frame::default(), last: Frame::default(), touched: NOTHING, live: false, groups: 0, flying: vec![], system_momentum: false, screen: (0, 0), pointer: [0.0; 2], drawing: 1, same: None, gone: vec![], calm: false, started, by_hand: None,
            dev: Default::default(),
            trace: std::env::var_os("HAYAI_TRACE").is_some(),
        }
    }

    pub fn step(&self, what: &str) {
        crate::clock::mark(what);
    }

    // ---- Windows ----

    pub fn open(&mut self, id: WindowId, raw: RawWindow, background: Color) {
        let now = now();
        self.windows.push(Win {
            id, raw, attached: false, root: None, over: None, clear: clear_color(raw, background), size: (0.0, 0.0), physical: (0, 0), scale: 1.0,
            serial: 0, laid_out: 0, least: 0, laid_scale: 1.0, dirty: true, animating: false, waiting: false, asked: now, guessed: false, last_draw: now, period: 1.0 / 240.0, cost: 0.0005,
            margin: 0.0017, pointer: None, thumb: None, gesture: None, last_finger: now, replaced_at: None, wheel: None, grab: None, forwards: false, down: false,
            mods: Mods::default(), pointed: vec![], later: None, stats: FrameStats::default(), made: 0, resized: now, roomy: false, frame: Frame::default(), known: false, lcd: false,
        });
    }

    pub fn close(&mut self, id: WindowId) {
        for r in [&mut self.renderer, &mut self.retired].into_iter().flatten() {
            r.detach(id);
        }
        if self.trace {
            if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                let kb = self.renderer.as_ref().map_or(0, |r| r.content_bytes()) / 1024;
                eprintln!("window {}: {:?}, content on GPU: {kb} KB", id.0, w.stats);
            }
        }
        self.windows.retain(|w| w.id != id);
        _ = self.app.send(AppEvent::Closed(id));
    }

    /// Where to tell the app what happened.
    #[cfg(target_os = "linux")]
    pub(crate) fn app(&self) -> Sender<AppEvent> {
        self.app.clone()
    }

    /// Counts until the window gets its first size.
    #[cfg(target_os = "linux")]
    pub fn set_raw(&mut self, id: WindowId, raw: RawWindow) {
        if let Some(w) = self.win(id) {
            w.raw = raw;
        }
    }

    /// Whether the window has a dark background.
    #[cfg(windows)]
    pub fn is_dark(&self, id: WindowId) -> bool {
        self.brightness(id).unwrap_or(true)
    }
    /// Whether what is in the window is dark. None if nothing is painted behind it.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn brightness(&self, id: WindowId) -> Option<bool> {
        let [r, g, b, a] = self.windows.iter().find(|w| w.id == id)?.clear;
        (a > 0.0).then(|| r * 0.3 + g * 0.59 + b * 0.11 <= 0.5 * a)
    }
    /// Nothing behind the window can be seen through it.
    #[cfg(target_os = "linux")]
    pub fn is_solid(&self, id: WindowId) -> bool {
        self.windows.iter().any(|w| w.id == id && w.clear[3] >= 1.0)
    }

    fn win(&mut self, id: WindowId) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    /// `w` and `h` in logical pixels. Waits a moment for the app, so resizing does not flicker.
    pub fn set_size(&mut self, id: WindowId, w: f32, h: f32, scale: f32) -> R<()> {
        let physical = ((w * scale).round() as u32, (h * scale).round() as u32);
        let Some(win) = self.windows.iter_mut().find(|x| x.id == id) else { return Ok(()) };
        win.dirty = true;
        if (win.physical, win.scale) == (physical, scale) {
            return Ok(());
        }
        (win.size, win.physical, win.scale, win.known) = ((w, h), physical, scale, false);
        win.serial += 1;
        let (serial, raw, had_ui) = (win.serial, win.raw, win.laid_out > 0);
        _ = self.app.send(AppEvent::Resize { window: id, w, h, scale, serial });
        if let Some(r) = &mut self.renderer {
            if std::mem::replace(&mut win.attached, true) {
                // The second size in a row: more will come.
                let at = now();
                let more = at.duration_since(std::mem::replace(&mut win.resized, at)) < SETTLED;
                let within = if matches!(raw, RawWindow::Wayland { crops: true, .. }) { r.resize_within(id, physical.0, physical.1, more.then_some(self.screen)) } else { Ok(false) };
                win.roomy = matches!(within, Ok(true));
                Self::or_broken(&mut self.broken, within);
                if !win.roomy {
                    Self::or_broken(&mut self.broken, r.resize(id, physical.0, physical.1));
                }
            } else {
                Self::or_broken(&mut self.broken, r.attach(id, raw, physical.0, physical.1));
            }
        }
        if had_ui {
            self.wait_for(Duration::from_millis(12), |d| d.windows.iter().any(|w| w.id == id && w.laid_out < w.serial));
        }
        self.repair()
    }

    /// Applies commits until `missing` is false or time is up.
    fn wait_for(&mut self, max: Duration, missing: impl Fn(&Driver) -> bool) {
        if let Some(mut h) = self.by_hand.take() {
            // The app is on this very thread: let it answer instead of waiting for it.
            if missing(self) {
                (h.app)();
            }
            self.by_hand = Some(h);
            while let Ok(c) = self.commits.try_recv() {
                self.apply(c);
            }
            return;
        }
        let until = Instant::now() + max;
        while missing(self) {
            match self.commits.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(c) => self.apply(c),
                Err(_) => break,
            }
        }
    }

    // ---- Timing ----

    /// The desktop is ready for the next frame of this window.
    pub fn vsync(&mut self, id: WindowId, at: Instant) {
        if self.retired.is_some() {
            if let Some(w) = self.win(id).filter(|w| w.replaced_at.is_some_and(|f| w.stats.frames > f)) {
                w.replaced_at = None;
            }
            if self.windows.iter().all(|w| w.replaced_at.is_none()) {
                self.retire();
            }
        }
        let Some(w) = self.win(id) else { return };
        w.waiting = false;
        // A frame drawn in time is on screen one refresh later. If it took two, it was too late:
        // start clearly earlier from now on, then creep back towards the latest safe moment.
        if !std::mem::take(&mut w.guessed) && w.last_draw.saturating_duration_since(w.asked).as_secs_f32() < w.period {
            if at.saturating_duration_since(w.asked).as_secs_f32() > 1.45 * w.period {
                w.margin = (w.margin + 0.12 * w.period).min(0.6 * w.period);
                w.stats.late += 1;
            } else {
                w.margin = (w.margin - 0.0001 * w.period).max(0.18 * w.period);
            }
        }
        w.asked = at;
        if std::mem::take(&mut self.tell) {
            _ = self.app.send(AppEvent::Refresh);
        }
    }

    pub fn set_period(&mut self, id: WindowId, p: Duration) {
        if let Some(w) = self.win(id) {
            w.period = p.as_secs_f32().clamp(0.0005, 0.1);
        }
    }

    /// When this window next wants to be drawn: as late as the refresh allows, so it shows the newest
    /// input. The first picture comes at once. None means there is nothing to draw, or the desktop is not ready for more.
    pub fn due(&self, id: WindowId) -> Option<Instant> {
        let w = self.windows.iter().find(|w| w.id == id)?;
        let ready = self.renderer.is_some() && w.attached && w.root.is_some() && w.laid_out > 0;
        if !ready || w.waiting {
            return None;
        }
        let early = if w.stats.frames == 0 { 0.0 } else { w.period - w.cost - w.margin };
        let next = w.asked + Duration::from_secs_f32(early.max(0.0));
        if w.dirty || w.animating { Some(next) } else { w.later.map(|l| l.max(next)) }
    }

    pub fn ids(&self) -> Vec<WindowId> {
        self.windows.iter().map(|w| w.id).collect()
    }

    // ---- Input ----

    pub fn input(&mut self, id: WindowId, ev: Input) {
        let momentum = self.system_momentum;
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id) else { return };
        let scale = w.scale;
        match &ev {
            Input::Mods(m) => w.mods = *m,
            Input::Pointer(p) => {
                let old = std::mem::replace(&mut w.pointer, p.map(|p| (p.0 * scale, p.1 * scale)));
                // Scrollbars are handled here, so they work even while app code is busy.
                if let (Some((lid, axis, grab)), Some(p)) = (w.thumb, w.pointer) {
                    w.dirty = true;
                    self.drag_thumb(lid, axis, grab, p, scale);
                    return;
                }
                if let (Some(l), Some(a), Some(b)) = (w.grab, old, w.pointer) {
                    let now = now();
                    let dt = now.duration_since(std::mem::replace(&mut w.last_finger, now)).as_secs_f32().clamp(0.004, 0.1);
                    w.dirty = true;
                    self.scroll(l, |s, p| s.finger(p, [a.0 - b.0, a.1 - b.1], dt, 9000.0 * scale));
                }
                self.point_bars(id);
                let follows = self.awake.iter().filter_map(|l| self.layer(*l)).any(|l| l.props.window == id && l.props.follow.is_some());
                self.win(id).unwrap().dirty |= follows;
            }
            Input::Button { button: PointerButton::Left, down: true } => {
                w.down = true;
                if let Some((x, y)) = w.pointer {
                    for (l, axis) in self.scrollers(id, x, y).into_iter().flat_map(|l| [(l, 1), (l, 0)]) {
                        let Layer { props, scroll, screen: s, .. } = self.layer(l).unwrap();
                        if let Some(grab) = scroll.grab(props, axis, [x - s[0], y - s[1]], [s[2] - s[0], s[3] - s[1]], scale) {
                            let w = self.win(id).unwrap();
                            (w.thumb, w.dirty) = (Some((l, axis, grab)), true);
                            self.layer_mut(l).unwrap().scroll.grabbed = Some(axis);
                            self.drag_thumb(l, axis, grab, (x, y), scale);
                            return;
                        }
                    }
                }
            }
            Input::Button { button: PointerButton::Left, down: false } => {
                w.down = false;
                let (thumb, grab) = (w.thumb.take(), w.grab.take());
                // A frame for nothing would hold up the one with the app's answer.
                w.dirty |= thumb.is_some() || grab.is_some();
                let paused = now().duration_since(w.last_finger).as_secs_f32() > 0.06;
                if let Some(l) = grab {
                    self.scroll(l, |s, p| s.lift(p, paused));
                }
                if let Some((l, ..)) = thumb {
                    self.scroll(l, |s, _| s.grabbed = None);
                    self.point_bars(id);
                    return;
                }
            }
            Input::Pinch(z) => {
                if self.zoom(id, *z, false) {
                    return;
                }
            }
            Input::Wheel { dy, .. } if w.mods.ctrl && *dy != 0.0 => {
                let by = (-dy / 260.0).exp();
                if self.zoom(id, by, true) {
                    return;
                }
                if self.wants_pinch(id) {
                    _ = self.app.send(AppEvent::Input(id, Input::Pinch(by)));
                    return;
                }
            }
            Input::PointerCancel => {
                w.down = false;
                let (thumb, grab) = (w.thumb.take(), w.grab.take());
                // A frame for nothing would hold up the one with the app's answer.
                w.dirty |= thumb.is_some() || grab.is_some();
                if let Some(l) = grab {
                    self.scroll(l, |s, p| s.lift(p, true));
                }
                if let Some((l, ..)) = thumb {
                    self.scroll(l, |s, _| s.grabbed = None);
                }
            }
            Input::Wheel { dx, dy } | Input::Finger { dx, dy } => {
                let finger = matches!(ev, Input::Finger { .. });
                let (mut d, now) = ([dx * scale, dy * scale], now());
                if w.mods.shift && d[0] == 0.0 {
                    d = [d[1], 0.0];
                }
                // A hand never moves exactly straight.
                let main = (d[1].abs() < d[0].abs()) as usize ^ 1;
                if d[main].abs() > 3.0 * d[1 - main].abs() {
                    d[1 - main] = 0.0;
                }
                let dt = now.duration_since(w.last_finger).as_secs_f32().clamp(0.004, 0.1);
                let (x, y) = w.pointer.unwrap_or((w.physical.0 as f32 / 2.0, w.physical.1 as f32 / 2.0));
                // Once an area moves it keeps the gesture, so reaching its end does not move what is around it.
                let held = if finger && w.gesture.is_some() {
                    w.gesture
                } else { w.wheel.filter(|(_, t)| (!finger || momentum) && now.duration_since(*t) < Duration::from_millis(250)).map(|w| w.0)
                };
                if finger {
                    w.last_finger = now;
                }
                self.dev.input(false);
                if finger && w.forwards {
                    _ = self.app.send(AppEvent::Input(id, ev));
                    return;
                }
                let under = self.scrollers(id, x, y);
                let l = match held.filter(|l| under.contains(l) || (finger && self.layer(*l).is_some())) {
                    Some(l) => l,
                    None => match self.pick(&under, d, main, finger) {
                        Some(l) => l,
                        None => {
                            let wanted = under.iter().any(|l| self.layer(*l).is_some_and(|l| l.props.wants_scroll[main]));
                            self.win(id).unwrap().forwards = finger && wanted;
                            _ = self.app.send(AppEvent::Input(id, ev));
                            return;
                        }
                    },
                };
                self.scroll(l, |s, p| if finger { s.finger(p, d, dt, 9000.0 * scale) } else { s.wheel(p, d) });
                let w = self.win(id).unwrap();
                w.dirty = true;
                if finger {
                    w.gesture = Some(l);
                } else {
                    w.wheel = Some((l, now));
                }
                return;
            }
            Input::FingerEnd => {
                // The system's own steps follow, for the same area.
                let paused = momentum || now().duration_since(w.last_finger).as_secs_f32() > 0.08;
                (w.dirty, w.forwards) = (true, false);
                if let Some(l) = w.gesture.take() {
                    w.wheel = Some((l, now()));
                    self.scroll(l, |s, p| s.lift(p, paused));
                    return;
                }
            }
            _ => {}
        }
        self.dev.input(true);
        _ = self.app.send(AppEvent::Input(id, ev));
    }

    /// Which of the areas under the pointer, innermost first, takes a movement along `axis`.
    fn pick(&self, under: &[LayerId], d: [f32; 2], axis: usize, finger: bool) -> Option<LayerId> {
        let mut soft = None;
        for &id in under {
            let l = self.layer(id)?;
            if l.props.wants_scroll[axis] {
                return None;
            }
            if l.scroll.can(&l.props, axis, d[axis]) {
                return Some(id);
            }
            let long = l.scroll.max(&l.props, axis) > 0.0;
            if finger && l.props.rubber && long && soft.is_none() {
                soft = Some(id);
            }
            if l.props.contain && long {
                return Some(id);
            }
        }
        soft
    }

    fn scroll(&mut self, id: LayerId, f: impl FnOnce(&mut Scroll, &Props)) {
        if let Some(l) = self.layer_mut(id) {
            f(&mut l.scroll, &l.props);
            l.scroll.wake_bars(now());
            self.wake(id);
        }
    }

    /// Zooms what is under the pointer, if it can be zoomed.
    fn zoom(&mut self, id: WindowId, by: f32, glide: bool) -> bool {
        let Some((x, y)) = self.win(id).and_then(|w| w.pointer) else { return false };
        let nearest = self.scrollers(id, x, y).into_iter().find(|l| self.layer(*l).is_some_and(|l| l.props.zoom.is_some() || l.props.wants_pinch));
        let Some(l) = nearest.filter(|l| self.layer(*l).unwrap().props.zoom.is_some()) else { return false };
        let at = self.layer(l).unwrap().screen;
        self.scroll(l, |s, p| s.zoom_by(p, by, [x - at[0], y - at[1]], glide));
        self.win(id).unwrap().dirty = true;
        true
    }

    /// Whether the app itself does something with a pinch where the pointer is.
    fn wants_pinch(&self, id: WindowId) -> bool {
        let at = self.windows.iter().find(|w| w.id == id).and_then(|w| w.pointer);
        at.is_some_and(|(x, y)| self.scrollers(id, x, y).into_iter().any(|l| self.layer(l).is_some_and(|l| l.props.wants_pinch)))
    }

    fn drag_thumb(&mut self, id: LayerId, axis: usize, grab: f32, p: (f32, f32), scale: f32) {
        let Some(at) = self.layer(id).map(|l| l.screen) else { return };
        let on = if axis == 0 { p.0 - at[0] } else { p.1 - at[1] };
        self.scroll(id, |s, p| s.drag_thumb(p, axis, on - grab, at[axis + 2] - at[axis], scale));
    }

    /// Shows the scrollbars of the areas under the pointer.
    fn point_bars(&mut self, id: WindowId) {
        let Some(w) = self.win(id) else { return };
        let (at, scale, down) = (w.pointer, w.scale, w.down);
        let old = std::mem::take(&mut w.pointed);
        if down {
            w.pointed = old;
            return;
        }
        let new = at.map_or(vec![], |(x, y)| self.scrollers(id, x, y));
        let (mut dirty, now) = (false, now());
        for &l in old.iter().filter(|l| !new.contains(l)).chain(&new) {
            let Some(layer) = self.layer_mut(l) else { continue };
            let s = layer.screen;
            let on = at.filter(|_| new.contains(&l)).map(|(x, y)| [x - s[0], y - s[1]]);
            if layer.scroll.point(&layer.props, on, scale, now) {
                dirty = true;
                self.wake(l);
            }
        }
        let w = self.win(id).unwrap();
        w.dirty |= dirty;
        w.pointed = new;
    }

    /// Scrolling layers under a point, innermost first.
    fn scrollers(&self, id: WindowId, x: f32, y: f32) -> Vec<LayerId> {
        let mut out = vec![];
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return out };
        if let Some(over) = w.over {
            self.scrollers_in(over, x, y, &mut out);
        }
        if let Some(root) = w.root.filter(|_| out.is_empty()) {
            self.scrollers_in(root, x, y, &mut out);
        }
        out
    }
    fn scrollers_in(&self, root: LayerId, x: f32, y: f32, out: &mut Vec<LayerId>) {
        // Depth first, front to back, so inner and later layers come first.
        fn walk(d: &Driver, id: LayerId, x: f32, y: f32, out: &mut Vec<LayerId>) -> bool {
            let Some(l) = d.layer(id) else { return false };
            let [x0, y0, x1, y1] = l.screen;
            let inside = x >= x0 && x < x1 && y >= y0 && y < y1;
            if (inside || !l.props.clip) && l.children.iter().rev().any(|k| walk(d, *k, x, y, out)) {
                return true;
            }
            if inside && (l.props.scroll.is_some() || l.props.wants_scroll != [false; 2] || l.props.wants_pinch) {
                out.push(id);
            }
            inside && l.props.shield
        }
        walk(self, root, x, y, out);
    }

    /// Whether something under a point (logical) can scroll by `dx`, `dy`. Tells a swipe from a drag.
    /// Nothing does while a scrollbar is held.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn scrolls(&self, id: WindowId, at: (f32, f32), dx: f32, dy: f32) -> bool {
        let Some(s) = self.windows.iter().find(|w| w.id == id && w.thumb.is_none()).map(|w| w.scale) else { return false };
        self.scrollers(id, at.0 * s, at.1 * s).into_iter().filter_map(|l| self.layer(l)).any(|l| {
            [dx, dy].into_iter().enumerate().any(|(i, d)| l.scroll.can(&l.props, i, d))
        })
    }

    // ---- Commits ----

    fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.get(id.0 as usize)?.as_deref()
    }
    fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.get_mut(id.0 as usize)?.as_deref_mut()
    }
    fn make(&mut self, id: LayerId) -> &mut Layer {
        let i = id.0 as usize;
        if self.layers.len() <= i {
            self.layers.resize_with(i + 1, || None);
        }
        self.layers[i].get_or_insert_with(|| {
            Box::new(Layer {
                props: Props::default(), moves: Moves::default(), children: vec![], content: None,
                scroll: Scroll::default(), screen: [0.0; 4], fresh: true, awake: false, seen: false, moving: false, part: Part::default(),
            })
        })
    }
    /// Puts a layer on the short list of those that may move by themselves.
    fn wake(&mut self, id: LayerId) {
        self.changed(id);
        if let Some(l) = self.layer_mut(id) {
            if !std::mem::replace(&mut l.awake, true) {
                self.awake.push(id);
            }
        }
    }

    /// Applies everything the app sent. Returns what only the platform can do.
    pub fn pump(&mut self) -> R<Vec<Request>> {
        loop {
            match self.commits.try_recv() {
                Ok(c) => self.apply(c),
                Err(TryRecvError::Empty) => {
                    self.repair()?;
                    return Ok(std::mem::take(&mut self.requests));
                }
                Err(TryRecvError::Disconnected) => return Err("the app's code has crashed".into()),
            }
        }
    }

    fn apply(&mut self, c: Commit) {
        self.dev.applied(c.dev);
        // Only windows in which something changed are drawn again.
        let all = c.refresh || !(c.sizes.is_empty() && c.roots.is_empty() && c.overs.is_empty() && c.uploads.is_empty());
        for (w, l) in c.overs {
            if let Some(w) = self.win(w) {
                w.over = Some(l);
            }
        }
        for (w, l) in c.roots {
            if let Some(w) = self.win(w) {
                w.root = Some(l);
            }
        }
        if !c.uploads.is_empty() {
            if self.temporary {
                add_uploads(&mut self.kept_atlas, c.uploads.clone());
            }
            if let Some(r) = &mut self.renderer {
                r.atlas(c.uploads);
            }
        }
        let resized = !c.sizes.is_empty();
        for &(id, _, scale) in &c.sizes {
            let old = self.win(id).map_or(scale, |w| std::mem::replace(&mut w.laid_scale, scale));
            if old != scale {
                // On another screen the same place is another number of pixels away.
                self.layers.iter_mut().flatten().filter(|l| l.props.window == id).for_each(|l| l.scroll.rescale(scale / old));
            }
        }
        let mut appeared = vec![];
        let mut relative = c.relative_scroll.into_iter().peekable();
        for (i, op) in c.ops.into_iter().enumerate() {
            if self.outdated && !matches!(op, Op::Remove(_)) {
                self.forget_removed();
            }
            if !all {
                let of = self.window_of(&op);
                self.windows.iter_mut().filter(|w| of.is_none_or(|o| o == w.id)).for_each(|w| w.dirty = true);
            }
            match op {
                Op::Props(id, p) => {
                    self.set_props(id, *p, resized);
                }
                Op::Content(id, content) => {
                    let (runs, bounds) = (content.runs.clone(), content.bounds());
                    let gpu = match &mut self.renderer {
                        Some(r) if !runs.is_empty() => Self::or_broken(&mut self.broken, r.upload(&content)),
                        _ => None,
                    };
                    let overlaps = runs.len() > 1 || content.shapes.len() + content.sprites.len() > 1;
                    let keep = self.temporary || content.changing && self.renderer.as_ref().is_some_and(|r| !r.patches());
                    let live = content.quads.iter().any(|q| q.flags & 1 != 0);
                    let own = content.shapes[..content.own as usize].to_vec();
                    let new = Stored { id: gpu, own, cpu: keep.then_some(content), runs, bounds, overlaps, live };
                    let old = self.make(id).content.replace(new);
                    self.release(old);
                    self.changed(id);
                }
                Op::Patch(id, p) => {
                    self.changed(id);
                    let Some(c) = self.layers.get_mut(id.0 as usize).and_then(|l| l.as_mut()?.content.as_mut()) else { continue };
                    let b = shapes_and_glyphs(&p.shapes, &p.glyphs);
                    c.bounds = [c.bounds[0].min(b[0]), c.bounds[1].min(b[1]), c.bounds[2].max(b[2]), c.bounds[3].max(b[3])];
                    if let Some(cpu) = &mut c.cpu {
                        p.apply(cpu);
                    }
                    Patch::pieces(&p.shapes_at, &p.shapes, |i, v| c.own.iter_mut().skip(i).zip(v).for_each(|(o, n)| *o = *n));
                    if let (Some(r), Some(gpu)) = (&mut self.renderer, c.id) {
                        if r.patches() {
                            Self::or_broken(&mut self.broken, r.patch(gpu, p));
                        } else if let Some(cpu) = &c.cpu {
                            let new = Self::or_broken(&mut self.broken, r.upload(cpu));
                            let old = std::mem::replace(&mut c.id, new);
                            old.into_iter().for_each(|o| r.release(o));
                        }
                    }
                }
                Op::Children(id, kids) => {
                    for &k in &kids {
                        self.make(k).part.parent = Some(id);
                    }
                    self.make(id).children = kids;
                    self.changed(id);
                }
                Op::Remove(id) => {
                    if self.layer(id).is_some_and(|l| l.props.shared != 0) {
                        self.all_changed();
                    }
                    if let Some(p) = self.layer(id).and_then(|l| l.part.parent) {
                        self.changed(p);
                    }
                    let shown = self.shown(id);
                    let old = self.layers.get_mut(id.0 as usize).and_then(Option::take);
                    self.outdated |= old.is_some();
                    if let Some(l) = old.as_ref().filter(|l| l.props.shared != 0 && l.screen != [0.0; 4] && shown) {
                        self.gone.push((l.props.shared, l.screen));
                    }
                    self.release(old.and_then(|l| l.content));
                }
                Op::Background(id, c) => {
                    if let Some(w) = self.win(id) {
                        w.clear = clear_color(w.raw, c);
                    }
                }
                Op::ScrollTo { layer, x, y, animate } => {
                    self.make(layer);
                    let animate = animate && !self.calm;
                    let aim = if relative.next_if_eq(&i).is_some() { ScrollAim::Step } else { ScrollAim::Position };
                    self.scroll(layer, |s, p| s.go(p, [x, y], animate.then_some(aim)));
                }
                Op::ScrollShift(id, by) => {
                    let prepended = relative.next_if_eq(&i).is_some();
                    self.make(id).scroll.shift(by, prepended);
                    self.changed(id);
                }
                Op::Drift(id, v) => {
                    self.make(id);
                    self.scroll(id, |s, _| s.drift = v);
                }
                Op::Grab(id) => {
                    let w = self.layer(id).map(|l| l.props.window);
                    if let Some(w) = w.and_then(|w| self.win(w)).filter(|w| w.down) {
                        (w.grab, w.last_finger) = (Some(id), now());
                    }
                }
                Op::Appear(id) => {
                    let mut todo = vec![id];
                    while let Some(id) = todo.pop() {
                        if let Some(l) = self.layer_mut(id) {
                            todo.extend(&l.children);
                            let p = l.props.clone();
                            l.fresh = true;
                            self.set_props(id, p, false);
                            // The place it had before means nothing now.
                            self.layer_mut(id).unwrap().fresh = true;
                        }
                        appeared.push(id);
                    }
                }
                Op::Play(id, keys) => {
                    self.make(id).moves.play = keys.map(crate::motion::Play::new);
                    self.wake(id);
                }
                Op::ReduceMotion(on) => {
                    self.calm = on;
                    self.all_changed();
                }
                Op::Texture(id, t) => {
                    if let Some(r) = &mut self.renderer {
                        if let Err(e) = r.texture(id, &t) {
                            eprintln!("hayai: a picture of {} x {} cannot be shown: {e}", t.w, t.h);
                        }
                    }
                    if self.temporary {
                        self.kept_textures.insert(id, t);
                    }
                }
                Op::DropTexture(id) => {
                    self.kept_textures.remove(&id);
                    if let Some(r) = &mut self.renderer {
                        r.drop_texture(id);
                    }
                }
                Op::Shader(id, s) => {
                    if let Some(r) = &mut self.renderer {
                        if let Err(e) = r.shader(id, &s) {
                            eprintln!("hayai: shader: {e}"); // live editing makes broken shaders normal
                        }
                    }
                    if self.temporary {
                        self.kept_shaders.insert(id, s);
                    }
                }
                Op::DropShader(id) => {
                    self.kept_shaders.remove(&id);
                    if let Some(r) = &mut self.renderer {
                        r.drop_shader(id);
                    }
                }
            }
        }
        self.forget_removed();
        for id in appeared {
            if let Some(l) = self.layer_mut(id) {
                l.fresh = false;
            }
        }
        self.gone.clear();
        for (id, a, b) in c.ready {
            // It may be gone since.
            if let Some(l) = self.layer_mut(id) {
                l.scroll.ready = Some((a, b));
            }
        }
        self.requests.extend(c.requests);
        self.tell |= c.refresh;
        for w in self.windows.iter_mut().filter(|_| all) {
            w.dirty = true;
        }
        for (id, serial, _) in c.sizes {
            if let Some(w) = self.win(id).filter(|w| serial >= w.least) {
                let first = w.laid_out == 0;
                w.laid_out = serial;
                if first {
                    self.step("first content from the app");
                }
            }
        }
    }

    /// The window an operation changes, or None if it can be any.
    fn window_of(&self, op: &Op) -> Option<WindowId> {
        match op {
            Op::Props(_, p) => Some(p.window),
            Op::Content(id, _) | Op::Patch(id, _) | Op::Children(id, _) | Op::Remove(id) | Op::ScrollShift(id, ..) | Op::Drift(id, _) | Op::Grab(id) | Op::Appear(id) | Op::Play(id, _) => {
                self.layer(*id).map(|l| l.props.window)
            }
            Op::ScrollTo { layer, .. } => self.layer(*layer).map(|l| l.props.window),
            Op::Background(id, _) => Some(*id),
            _ => None,
        }
    }

    /// Lets go of layers that were removed, before their numbers stand for others.
    fn forget_removed(&mut self) {
        if !std::mem::take(&mut self.outdated) {
            return;
        }
        let there = |l: &LayerId| self.layers.get(l.0 as usize).is_some_and(Option::is_some);
        self.awake.retain(there);
        for w in &mut self.windows {
            w.thumb = w.thumb.filter(|t| there(&t.0));
            w.gesture = w.gesture.filter(there);
            w.wheel = w.wheel.filter(|l| there(&l.0));
            w.grab = w.grab.filter(there);
            w.pointed.retain(there);
        }
    }

    fn set_props(&mut self, id: LayerId, p: Props, resized: bool) {
        let scale = self.win(p.window).map_or(1.0, |w| w.scale);
        let calm = self.calm;
        self.make(id);
        self.changed(id);
        if p.shared != 0 || self.layer(id).unwrap().props.shared != 0 {
            // What leaves elsewhere under the same name may be hidden by this.
            self.all_changed();
        }
        // Something with the same name that is, or just was, somewhere else on screen. What was never drawn is nowhere.
        let l = self.make(id);
        let (fresh, leaves) = (std::mem::take(&mut l.fresh), p.leaving.is_some() && l.props.leaving.is_none());
        let twin = if p.shared != 0 && (fresh || leaves) && !calm {
            let gone = self.gone.iter().find(|g| g.0 == p.shared).map(|g| g.1).filter(|_| fresh);
            gone.or_else(|| {
                self.layers.iter().enumerate().filter(|(i, _)| *i != id.0 as usize).filter_map(|(i, l)| Some((i, l.as_deref()?)))
                    .find(|(i, l)| l.props.shared == p.shared && l.screen != [0.0; 4] && (fresh || l.props.leaving.is_none()) && self.shown(LayerId(*i as u32))).map(|(_, l)| l.screen)
            })
        } else {
            None
        };
        let l = self.make(id);
        let old = std::mem::replace(&mut l.props, p);
        let p = &l.props;
        let m = &mut l.moves;
        if fresh {
            m.rest(p);
            m.glide = None;
            if twin.is_some() {
                m.from = twin;
            } else if let Some(e) = p.enter {
                let mut from = e.over(targets(p), scale);
                if calm {
                    from = [p.dx, p.dy, p.scale, p.rotate, from[4]];
                }
                m.anim = from.map(crate::motion::Anim::at);
                if e.swift {
                    m.anim.iter_mut().zip(targets(p)).for_each(|(a, t)| a.vel = e.spring.rush(t - a.now));
                }
                (m.how, m.hold) = (Some(e.spring), e.delay);
            }
        } else {
            if p.glide.is_some() && !resized && old.leaving.is_none() {
                m.moved([old.x - p.x, old.y - p.y, old.w - p.w, old.h - p.h]);
            }
            if old.follow.is_some() && p.follow.is_none() {
                // Let go: from where it is now it moves on by itself.
                let by = std::mem::take(&mut m.pulled);
                (m.anim[0].now, m.anim[1].now, m.held) = (m.anim[0].now + by[0], m.anim[1].now + by[1], None);
                m.how = m.how.or(p.spring).or(Some(Spring::SNAPPY));
            }
            if old.leaving.is_some() && p.leaving.is_none() {
                m.how = old.leaving; // back again
                m.to = None;
                if let Some(g) = &mut m.glide {
                    g.to = [0.0; 4];
                }
            }
            if leaves {
                m.how = p.leaving;
                m.hold = 0.0;
                if twin.is_some() {
                    m.to = twin;
                    let p = &mut l.props;
                    (p.dx, p.dy, p.scale, p.rotate, p.opacity) = (old.dx, old.dy, old.scale, old.rotate, old.opacity);
                }
            }
            if l.props.spring.is_none() && l.moves.how.is_none() {
                l.moves.rest(&l.props);
            }
        }
        l.scroll.clamp(&l.props);
        let p = &l.props;
        let m = &l.moves;
        if p.spring.is_some() || m.how.is_some() || m.glide.is_some() || m.from.is_some() || m.to.is_some() || p.looping.is_some() || p.scroll.is_some() || p.follow.is_some() {
            self.wake(id);
        }
    }

    fn release(&mut self, s: Option<Stored>) {
        if let (Some(id), Some(r)) = (s.and_then(|s| s.id), &mut self.renderer) {
            r.release(id);
        }
    }

    // ---- Drawing ----

    /// How much of the picture is to be seen in the window, if it is bigger than that at the moment.
    /// Makes one of the right size when resizing is over. Call it before every `draw`.
    #[cfg(target_os = "linux")]
    pub fn roomy(&mut self, id: WindowId) -> R<Option<(u32, u32)>> {
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id && w.roomy) else { return Ok(None) };
        if let Some(r) = self.renderer.as_mut().filter(|_| now().duration_since(w.resized) >= SETTLED) {
            Self::or_broken(&mut self.broken, r.resize(id, w.physical.0, w.physical.1));
            (w.roomy, w.dirty) = (false, true);
        }
        let part = w.roomy.then_some(w.physical);
        self.repair()?;
        Ok(part)
    }

    /// Draws the window if it is time. Returns whether it did.
    pub fn draw(&mut self, id: WindowId, before_present: &mut dyn FnMut()) -> R<bool> {
        let (now, by_hand) = (now(), self.by_hand.is_some());
        let due = self.due(id);
        let Some(w) = self.win(id) else { return Ok(false) };
        // Frames made by hand come when they are asked for, but not for something that is to happen later.
        let by_hand = by_hand && (w.dirty || w.animating);
        if due.is_none_or(|t| t > now + Duration::from_micros(200) && !by_hand) {
            return Ok(false);
        }
        // After a pause, animations continue from now instead of jumping ahead.
        let mut dt = if w.animating { now.duration_since(w.last_draw).as_secs_f32().min(0.05) } else { w.period };
        w.last_draw = now;
        let scale = w.scale;
        if let Some(h) = &self.by_hand {
            dt = h.step;
        }
        let laid_scale = self.win(id).unwrap().laid_scale;
        let (moving, later) = self.advance(id, dt, laid_scale, now);
        let w = self.win(id).unwrap();
        let settled = w.roomy.then(|| w.resized + SETTLED);
        (w.animating, w.later) = (moving, later.into_iter().chain(settled).min());
        // New rows usually arrive within a fraction of a millisecond. Wait that long, but no longer.
        self.wait_for(Duration::from_micros(1500), |d| d.missing_rows(id));

        let mut f = std::mem::take(&mut self.frame);
        f.layers.clear();
        f.runs.clear();
        f.draws.clear();
        f.shapes.clear();
        f.system.clear();
        let w = self.windows.iter().find(|w| w.id == id).unwrap();
        let (pw, ph, physical, first) = (w.physical.0 as f32, w.physical.1 as f32, w.physical, w.stats.frames == 0);
        let time = now.duration_since(self.started).as_secs_f64();
        // Starts over every two hours: later on, the steps between two numbers would be too large for calm motion.
        (f.clear, f.time) = (w.clear, (time % 7200.0) as f32);
        // Subpixel text needs to know what it is drawn on.
        let solid = w.clear[3] >= 1.0 && !matches!(w.raw, RawWindow::Win32 { behind: Behind::Backdrop, .. });
        let place = Place {
            m: [1.0, 0.0, 0.0, 1.0], t: [0.0, 0.0], opacity: 1.0, clip: Clip::NONE,
            scissor: [0, 0, physical.0 as i32, physical.1 as i32], flat: true, lcd: solid, view: None, leaves: false,
        };
        let (root, over) = (w.root.unwrap(), w.over);
        (self.live, self.groups) = (false, 0);
        self.drawing = w.made + 1;
        self.pointer = w.pointer.map_or(self.pointer, |p| [p.0, p.1]);
        let w = self.win(id).unwrap();
        // Another tree above it or a different background for its text: look at everything.
        let known = std::mem::take(&mut w.known) && w.lcd == solid;
        w.lcd = solid;
        self.last = std::mem::take(&mut w.frame);
        self.same = Some([0; 5]).filter(|_| known && f.clear == self.last.clear);
        let view = View { vp: [pw, ph], time, scale };
        let everything = |d: &mut Driver, f: &mut Frame, known: bool| {
            d.collect_root(root, place, f, view, known);
            while let Some((l, at)) = d.flying.pop() {
                d.collect_root(l, at, f, view, false);
            }
            if let Some(over) = over {
                d.collect_root(over, place, f, view, known);
            }
        };
        everything(self, &mut f, known);
        let same = self.same_as_last(&f);
        #[cfg(test)]
        self.compare(&f, same, everything);
        let r = self.renderer.as_mut().unwrap();
        // What moves by less than can be seen, or shoots a little past fully visible, changes nothing on the screen.
        let idle = same && !self.live && !self.tell && self.retired.is_none() && !r.busy();
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id && idle && !w.dirty) {
            (w.frame, w.known, w.guessed) = (f, true, true);
            w.made += 1;
            // Goes on at the pace of the refreshes, although the desktop has nothing to answer.
            let passed = now.saturating_duration_since(w.asked).as_secs_f32() / w.period;
            w.asked += Duration::from_secs_f32(passed.floor().max(1.0) * w.period);
            self.frame = std::mem::take(&mut self.last);
            return Ok(false);
        }
        let mut drawn = r.draw(id, &f, before_present);
        if let Ok(false) = drawn {
            // Out of date. A part of the new picture as big as the window is all of it.
            drawn = r.resize(id, physical.0, physical.1).and_then(|_| r.draw(id, &f, before_present));
        }
        let Some(ok) = Self::or_broken(&mut self.broken, drawn) else {
            self.frame = std::mem::take(&mut self.last);
            return self.repair().map(|_| false);
        };
        let (gpu, busy) = (r.gpu_time(), r.busy() || self.live);
        let w = self.win(id).unwrap();
        (w.frame, w.known) = (f, true);
        self.frame = std::mem::take(&mut self.last);
        if first {
            self.step("first frame shown");
        }
        self.by.shown = None;
        let w = self.win(id).unwrap();
        (w.dirty, w.waiting) = (!ok, ok);
        if !ok {
            w.asked = now; // not again before the next refresh
        }
        w.animating |= busy;
        let cpu = crate::clock::now().duration_since(now).as_secs_f32();
        // Follow slow frames at once and relax slowly.
        let took = cpu + gpu;
        w.cost = if took > w.cost { took } else { w.cost * 0.98 + took * 0.02 };
        w.made += 1;
        w.stats = FrameStats { frames: w.stats.frames + 1, cpu, gpu, margin: w.margin, ..w.stats };
        let (stats, period) = (w.stats, w.period);
        let bytes = if self.dev.on() { self.renderer.as_ref().map_or(0, |r| r.content_bytes()) } else { 0 };
        self.dev.drew(now, period, stats, bytes, self.windows.iter().find(|w| w.id == id).map_or(&self.frame, |w| &w.frame));
        Ok(ok)
    }

    /// Where a layer was in the last frame: x0 y0 x1 y1 in physical pixels.
    pub(crate) fn on_screen(&self, id: LayerId) -> Option<[f32; 4]> {
        self.layer(id).map(|l| l.screen)
    }
    /// Has the window drawn again even if nothing changed.
    pub(crate) fn redraw(&mut self, id: WindowId) {
        if let Some(w) = self.win(id) {
            w.dirty = true;
        }
    }
    /// Whether the window has something new to show.
    pub(crate) fn unsettled(&self, id: WindowId) -> bool {
        self.windows.iter().any(|w| w.id == id && (w.dirty || w.animating))
    }
    /// How many frames the window has drawn.
    pub(crate) fn frames(&self, id: WindowId) -> u64 {
        self.windows.iter().find(|w| w.id == id).map_or(0, |w| w.stats.frames as u64)
    }
    /// The last frame of a window without a screen, as premultiplied RGBA.
    pub(crate) fn read(&mut self, id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
        self.renderer.as_mut()?.read(id)
    }

    pub fn finish(&mut self) {
        if let Some(mut r) = self.renderer.take() {
            r.finish();
            // The process ends, which frees everything faster.
            std::mem::forget(r);
        }
    }

    fn missing_rows(&self, id: WindowId) -> bool {
        self.awake.iter().filter_map(|l| self.layer(*l)).any(|l| {
            l.props.window == id && missing(&l.scroll, &l.props)
        })
    }

    /// Moves everything that moves by itself. Returns whether anything still does, and when something will again.
    fn advance(&mut self, id: WindowId, dt: f32, scale: f32, now: Instant) -> (bool, Option<Instant>) {
        let (mut moving, mut later) = (false, None::<Instant>);
        let mut awake = std::mem::take(&mut self.awake);
        awake.retain(|lid| {
            let Some(l) = self.layer(*lid) else { return false };
            if l.props.window != id {
                return true;
            }
            let endless = l.moves.endless(&l.props);
            let seen = endless && l.seen && self.shown(*lid);
            let Some(l) = &mut self.layers[lid.0 as usize] else { return false };
            let rested = l.moves.unseen;
            let (mut stays, next) = l.moves.advance(&l.props, dt, self.calm, seen, now);
            let mut waits = next.is_some() || endless;
            later = later.into_iter().chain(next).min();
            if l.props.scroll.is_some() {
                let s = &mut l.scroll;
                if s.advance(&l.props, dt) {
                    s.wake_bars(now);
                    stays = true;
                }
                let (fading, next) = s.advance_bars(&l.props, dt, now);
                stays |= fading;
                if let Some(t) = next {
                    waits = true;
                    later = Some(later.map_or(t, |l| l.min(t)));
                }
                if let Some((at, zoom)) = s.news() {
                    _ = self.app.send(AppEvent::Scrolled { layer: *lid, at: at.map(|v| v / scale as f64), zoom });
                }
            }
            moving |= stays;
            if stays {
                self.dev.moves(*lid);
            }
            // Only what still moves or just stopped is anywhere else than in the last frame. What the pointer moves may
            // be, too, and what flies is in no other layer's part of it, even once it has arrived.
            let held = l.props.follow.is_some() || l.moves.flies();
            let moves = stays || held;
            if std::mem::replace(&mut l.moving, moves) || moves || rested && !l.moves.unseen {
                self.stirred.push(*lid);
            }
            // Lists stay on the short list, so missing rows are noticed.
            l.awake = stays || waits || held || l.scroll.ready.is_some();
            l.awake
        });
        // Whatever woke up meanwhile is behind the others.
        awake.append(&mut self.awake);
        self.awake = awake;
        while let Some(l) = self.stirred.pop() {
            self.changed(l);
        }
        (moving, later)
    }

    /// Whether the system draws a part of this layer. Such parts cannot be in a group.
    fn has_system(&self, id: LayerId) -> bool {
        self.layer(id).is_some_and(|l| l.props.system.is_some() || l.children.iter().any(|k| self.has_system(*k)))
    }

    /// Lists what to draw of one layer, and has `collect` go on with its children. Returns whether that is a group.
    fn look(&mut self, id: LayerId, inside: Around, parent: Place, f: &mut Frame, view: View) -> bool {
        let View { vp, time, scale: ui_scale } = view;
        let apart = SYSTEM && self.layer(id).is_some_and(|l| l.moves.anim[4].now < 0.999) && self.has_system(id);
        // It went on in another place, and what it was in is still fading out here.
        if parent.leaves && let Some(name) = self.layer(id).map(|l| l.props.shared).filter(|s| *s != 0) {
            if self.layers.iter().enumerate().any(|(i, l)| i != id.0 as usize && l.as_ref().is_some_and(|l| l.props.shared == name && l.props.leaving.is_none())) {
                return false;
            }
        }
        let Some(l) = self.layers.get_mut(id.0 as usize).and_then(|l| l.as_deref_mut()) else { return false };
        let (p, moves) = (&l.props, &mut l.moves);
        let [mut dx, mut dy, mut scale, mut rot, mut opacity] = moves.anim.map(|a| a.now);
        if let Some(m) = moves.play.as_ref().and_then(|p| p.keys.at(p.at)) {
            let calm = if self.calm { crate::motion::Motion { opacity: m.opacity, ..crate::motion::Motion::NONE } } else { m };
            [dx, dy, scale, rot, opacity] = calm.over([dx, dy, scale, rot, opacity], ui_scale);
        }
        if moves.from.is_some() {
            take_off(moves, p, &parent, scale, [dx, dy]);
            // It may be there with the next step, and then belongs into its own place again.
            l.moving = true;
            if !std::mem::replace(&mut l.awake, true) {
                self.awake.push(id);
            }
            self.live = true;
        }
        let [gx, gy, gw, gh] = moves.missing();
        (dx, dy) = (dx + gx, dy + gy);
        let (pw, ph) = ((p.w + gw).max(0.0), (p.h + gh).max(0.0));
        if moves.endless(p) {
            // What only turns or pulses can rest while it is out of view, wherever in its round it is. Keyframes may
            // bring it back by themselves.
            let most = scale.abs() * if let Some(Loop::Pulse { scale, .. }) = p.looping { scale.abs().max(1.0) } else { 1.0 };
            // Shadows and overflowing content reach further than the box.
            let c = l.content.as_ref().map_or([0.0; 4], |c| c.bounds);
            let far = |size: f32, a: f32, b: f32| (size / 2.0).max(size / 2.0 - a).max(b - size / 2.0);
            let reach = (far(pw, c[0], c[2]) + far(ph, c[1], c[3]) + p.shadow.map_or(0.0, |s| s.reach())) * most * parent.scale() + 2.0;
            let ((x, y), s) = (parent.at(p.x + dx + pw / 2.0, p.y + dy + ph / 2.0), parent.scissor.map(|v| v as f32));
            let near = x - reach <= s[2] && y - reach <= s[3] && x + reach >= s[0] && y + reach >= s[1];
            let more = moves.play.is_some() || p.sticky.is_some() || p.follow.is_some() || !p.clip && !l.children.is_empty();
            l.seen = parent.opacity * moves.anim[4].now > 0.001 && (near || more);
            self.live |= l.seen && moves.unseen;
        }
        match p.looping {
            Some(Loop::Spin { period }) => rot += part(time, period) * std::f32::consts::TAU,
            Some(Loop::Pulse { .. }) if self.calm => {}
            Some(Loop::Pulse { period, scale: s, opacity: o }) => {
                let k = 0.5 - 0.5 * (part(time, period) * std::f32::consts::TAU).cos();
                scale *= 1.0 + (s - 1.0) * k;
                opacity *= 1.0 + (o - 1.0) * k;
            }
            None => {}
        }
        let mut here = parent;
        here.leaves |= p.leaving.is_some();
        here.opacity *= opacity.clamp(0.0, 1.0);
        // Not a number is not visible, either.
        if !(here.opacity > 0.001) || scale == 0.0 {
            return false;
        }
        here.flat &= scale == 1.0 && rot == 0.0;
        let (mut x, mut y) = parent.at(p.x + dx, p.y + dy);
        if here.flat {
            (x, y) = (x.round(), y.round());
        } else {
            let (s, c) = (rot.sin() * scale, rot.cos() * scale);
            let m = parent.m;
            here.m = [m[0] * c + m[2] * s, m[1] * c + m[3] * s, m[2] * c - m[0] * s, m[3] * c - m[1] * s];
            let (cx, cy) = parent.at(p.x + dx + pw / 2.0, p.y + dy + ph / 2.0);
            x = cx - here.m[0] * pw / 2.0 - here.m[2] * ph / 2.0;
            y = cy - here.m[1] * pw / 2.0 - here.m[3] * ph / 2.0;
        }
        if let Some((from, axes)) = p.follow {
            // Stays under the pointer even when what it is in scrolls.
            let mid = [x + (here.m[0] * pw + here.m[2] * ph) / 2.0, y + (here.m[1] * pw + here.m[3] * ph) / 2.0];
            let held = *moves.held.get_or_insert(mid);
            moves.pulled = std::array::from_fn(|i| if axes[i] { held[i] + self.pointer[i] - from[i] - mid[i] } else { 0.0 });
            if let Some([least, most]) = p.follow_room.filter(|_| axes[0]) {
                moves.pulled[0] = moves.pulled[0].clamp(least - dx, most.max(least) - dx);
            }
            (x, y) = (x + moves.pulled[0], y + moves.pulled[1]);
        }
        if let (Some(s), Some(v)) = (p.sticky, parent.view) {
            for (at, size, i) in [(&mut x, pw, 0), (&mut y, ph, 1)] {
                if let Some(e) = s.edge[i] {
                    *at += (v[i] + e - *at).clamp(0.0, s.room[i].max(0.0));
                }
                if let Some(e) = s.edge[i + 2] {
                    *at -= (*at + size + e - v[i + 2]).clamp(0.0, s.room[i + 2].max(0.0));
                }
            }
            (x, y) = if here.flat { (x.round(), y.round()) } else { (x, y) };
        }
        here.t = [x, y];
        let b = here.bounds([0.0, 0.0, pw, ph]);
        let way = |r: [f32; 4]| [r[0] - b[0], r[1] - b[1], r[2] - r[0] - (b[2] - b[0]), r[3] - r[1] - (b[3] - b[1])];
        if let Some(d) = moves.to.map(way) {
            let g = moves.glide.get_or_insert_default();
            g.to = std::array::from_fn(|i| g.off[i].now + d[i]);
            if d.iter().any(|d| d.abs() > 0.05) {
                // It may have been at rest until now.
                (self.live, l.moving) = (true, true);
                if !std::mem::replace(&mut l.awake, true) {
                    self.awake.push(id);
                }
            }
        }
        l.screen = b;
        let grown = [moves.missing()[2], moves.missing()[3]];
        let around = here.scissor;
        let overlaps = p.material.is_some() || !l.children.is_empty() || l.content.as_ref().is_some_and(|c| c.overlaps);
        let group = (p.needs_group() || opacity < 0.999 && overlaps && !apart).then(|| {
            self.groups += 1;
            let isolated = p.blend != Blend::Normal || p.blur > 0.0;
            let k = here.scale();
            let g = Group {
                bounds: around, scissor: around, isolated, opacity: here.opacity, blend: p.blend, blur: p.blur * k, rect: b,
                fade: p.fade.map(|v| v * k), clip: if isolated { here.clip } else { Clip::NONE },
            };
            here.opacity = 1.0;
            if isolated {
                // Clipped once it is blurred, not before. On nothing, subpixel text would have coloured edges.
                let e = (g.blur * 3.0).ceil() as i32;
                here.scissor = [(around[0] - e).max(0), (around[1] - e).max(0), (around[2] + e).min(vp[0] as i32), (around[3] + e).min(vp[1] as i32)];
                (here.clip, here.lcd) = (Clip::NONE, false);
            }
            f.draws.push(Draw::BeginGroup { bounds: around, isolated });
            (g, f.draws.len() - 1, std::mem::replace(&mut self.touched, NOTHING))
        });
        // The system can move and scale its things, but not turn them or put them in a group.
        if let Some(kind) = p.system.filter(|k| SYSTEM && (matches!(k, System::View(_)) || self.groups == 0 && rot == 0.0)) {
            let dark = p.material.filter(|m| m.tint.0 >> 24 != 0).map(|m| m.tint.luma() < 0.5);
            f.system.push(SystemItem { at: f.draws.len() as u32, layer: id, kind, rect: b, radius: p.radius * here.scale(), opacity: here.opacity, scissor: here.scissor, dark });
        }
        if let Some(m) = p.material {
            let k = here.scale();
            let sh = p.shadow.unwrap_or(Shadow { color: Color::CLEAR, x: 0.0, y: 0.0, blur: 0.0, spread: 0.0 });
            let grown = |e: f32| [b[0] - e, b[1] - e, b[2] + e, b[3] + e];
            if !empty(cut(here.scissor, grown(sh.reach() * k + 1.0).map(|v| v as i32))) {
                f.draws.push(Draw::Glass {
                    glass: Glass {
                        rect: [b[0], b[1], b[2] - b[0], b[3] - b[1]], viewport: vp, radius: p.radius * k, smoothing: p.smoothing,
                        refraction: m.refraction, saturation: m.saturation, tint: m.tint.0, rim: m.rim, opacity: here.opacity,
                        shadow_color: sh.color.0, shadow: [sh.x, sh.y, sh.blur, sh.spread].map(|v| v * k),
                        clip: here.clip,
                    },
                    blur: m.blur,
                    scissor: here.scissor,
                    layer: id,
                });
                // It also needs what is around it, for the blur.
                let e = (m.blur.max(2.0) * 3.0 + m.refraction).max(sh.reach() * k) + 2.0;
                touch(&mut self.touched, grown(e), [0, 0, vp[0] as i32, vp[1] as i32]);
            }
        }
        // The layer's own box is drawn from here instead of its stored content while its size changes, and when it casts a
        // shadow: what cuts off its content must not cut that.
        let scaled = p.picture && grown != [0.0; 2] && p.w > 0.0 && p.h > 0.0;
        let own = l.content.as_ref().map_or(&[][..], |c| &c.own);
        let apart = !scaled && (grown != [0.0; 2] || p.clip && own.iter().any(|s| s.shadow_color >> 24 != 0));
        let own = if apart { own } else { &[] };
        if !own.is_empty() {
            let (first, layer, start) = (f.runs.len() as u32, f.layers.len() as u32, f.shapes.len());
            f.shapes.extend(own.iter().map(|s| resized(s, grown)));
            let box_ = here.bounds(shapes_and_glyphs(&f.shapes[start..], &[]));
            if empty(cut(here.scissor, [box_[0].floor(), box_[1].floor(), box_[2].ceil(), box_[3].ceil()].map(|v| v as i32))) {
                f.shapes.truncate(start);
            } else {
                f.runs.push(Run { kind: RunKind::Shapes, start: start as u32, count: own.len() as u32 });
                f.layers.push(LayerData { m: here.m, t: here.t, opacity: here.opacity, lcd: 0.0, clip: here.clip });
                f.draws.push(Draw::Runs { content: None, first, count: 1, layer, scissor: here.scissor, box_ });
                touch(&mut self.touched, box_, here.scissor);
            }
        }
        let own = own.len();
        let mut visible = true;
        if p.clip {
            here.scissor = cut(here.scissor, b.map(|v| v.round() as i32));
            visible = !empty(here.scissor);
            if let Some(c) = here.clip_to([pw, ph], p) {
                here.clip = c;
            }
        }
        if visible {
            let mut data = LayerData { m: here.m, t: here.t, opacity: here.opacity, lcd: (here.flat && here.lcd) as u32 as f32, clip: here.clip };
            let mut content = (here, here.scissor);
            if scaled {
                // A picture grows as a whole, and what does not fit the shape of the box is cut off.
                let k = (pw / p.w).max(ph / p.h);
                let at = here.at((pw - p.w * k) / 2.0, (ph - p.h * k) / 2.0);
                (content.0.m, content.0.t) = (here.m.map(|v| v * k), [at.0, at.1]);
                content.1 = cut(here.scissor, b.map(|v| v.round() as i32));
                (data.m, data.t, data.lcd) = (content.0.m, content.0.t, 0.0);
                data.clip = here.clip_to([pw, ph], p).unwrap_or(Clip::NONE);
            }
            if let Some(c) = l.content.as_ref().filter(|c| c.id.is_some()) {
                let (b, s) = (content.0.bounds(c.bounds), content.1);
                if b[0] < s[2] as f32 && b[1] < s[3] as f32 && b[2] > s[0] as f32 && b[3] > s[1] as f32 {
                    f.draws.push(Draw::Runs { content: c.id, first: f.runs.len() as u32, count: c.runs.len() as u32, layer: f.layers.len() as u32, scissor: s, box_: b });
                    f.runs.extend_from_slice(&c.runs);
                    if own > 0 {
                        let at = f.runs.len() - c.runs.len();
                        f.runs[at].start += own as u32;
                        f.runs[at].count -= own as u32;
                    }
                    f.layers.push(data);
                    touch(&mut self.touched, b, s);
                    self.live |= c.live;
                }
            }
            let mut inner = here;
            let mut bars = [None; 2];
            if p.scroll.is_some() {
                let s = &l.scroll;
                let k = s.zoom / p.density;
                let off = [0, 1].map(|i| ((s.margin(p, i) - s.at[i]).round() + (p.origin[i] * k as f64).round()) as f32);
                inner.t = [inner.t[0] + here.m[0] * off[0] + here.m[2] * off[1], inner.t[1] + here.m[1] * off[0] + here.m[3] * off[1]];
                if (k - 1.0).abs() > 0.0005 {
                    inner.m = inner.m.map(|v| v * k);
                    inner.flat = false;
                }
                inner.view = Some(b);
                bars = [0, 1].map(|i| s.bar(p, i, b, ui_scale));
            }
            let kids = std::mem::take(&mut l.children);
            let same = kids.is_empty() || self.same_inside(id, inner);
            let inside = Around { was: inside.was.filter(|_| same), ..inside };
            for (nth, &k) in kids.iter().enumerate() {
                if self.groups == 0 && self.layer(k).is_some_and(|l| l.moves.flies()) {
                    self.flying.push((k, inner));
                } else {
                    self.collect(k, Around { nth: nth as u32, ..inside }, inner, f, view);
                }
            }
            if let Some(l) = self.layer_mut(id) {
                l.children = kids;
            }
            for bar in bars.into_iter().flatten() {
                let r = bar.rect;
                let box_ = [r[0], r[1], r[0] + r[2], r[1] + r[3]];
                f.draws.push(Draw::Runs { content: None, first: f.runs.len() as u32, count: 1, layer: f.layers.len() as u32, scissor: here.scissor, box_ });
                f.runs.push(Run { kind: RunKind::Shapes, start: f.shapes.len() as u32, count: 1 });
                f.layers.push(LayerData { m: [1.0, 0.0, 0.0, 1.0], t: [0.0, 0.0], clip: Clip::NONE, ..data });
                touch(&mut self.touched, box_, here.scissor);
                f.shapes.push(bar);
            }
        }
        let Some((mut g, at, outer)) = group else { return false };
        {
            self.groups -= 1;
            // Its start changes now, so that has to be compared again.
            self.same.iter_mut().for_each(|s| s[2] = s[2].min(at as u32));
            let inside = std::mem::replace(&mut self.touched, outer);
            if inside[0] >= inside[2] || inside[1] >= inside[3] {
                f.draws.truncate(at);
                self.layer_mut(id).unwrap().part.forget_kids();
                return true;
            }
            let (e, w) = (g.blur * 3.0, vp.map(|v| v as i32));
            g.bounds = [
                ((inside[0] - e).floor() as i32).max(0), ((inside[1] - e).floor() as i32).max(0),
                ((inside[2] + e).ceil() as i32).min(w[0]), ((inside[3] + e).ceil() as i32).min(w[1]),
            ];
            f.draws[at] = Draw::BeginGroup { bounds: g.bounds, isolated: g.isolated };
            f.draws.push(Draw::EndGroup(g));
            touch(&mut self.touched, g.bounds.map(|v| v as f32), [0, 0, w[0], w[1]]);
        }
        true
    }
}

/// A layer starts exactly on top of what it replaces, and glides from there. `scale` and `at`: its own and its offset.
#[cold]
fn take_off(moves: &mut Moves, p: &Props, parent: &Place, scale: f32, at: [f32; 2]) {
    let Some(r) = moves.from.take() else { return };
    let ([gx, gy, gw, gh], k) = (moves.missing(), (parent.scale() * scale.abs()).max(1e-3));
    let (w, h) = (p.w + gw, p.h + gh);
    let (cx, cy) = parent.at(p.x + at[0] + gx + w / 2.0, p.y + at[1] + gy + h / 2.0);
    let (w, h) = ((r[2] - r[0]) / k - w, (r[3] - r[1]) / k - h);
    let [x, y] = parent.back((r[0] + r[2]) / 2.0 - cx, (r[1] + r[3]) / 2.0 - cy);
    moves.moved([x - w / 2.0, y - h / 2.0, w, h]);
    moves.glide.get_or_insert_default().flying = true;
}

/// When no new size came for this long, resizing is over.
const SETTLED: Duration = Duration::from_millis(250);
/// Whether this platform can draw `Props::system` itself.
const SYSTEM: bool = cfg!(target_os = "macos");
const NOTHING: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

/// Which part of the current round has passed at a time.
fn part(time: f64, period: f32) -> f32 {
    if period.abs() > 0.001 { (time / period as f64).fract() as f32 } else { 0.0 }
}

fn join(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Grows `t` by the part of `b` that is inside `s`.
fn touch(t: &mut [f32; 4], b: [f32; 4], s: Scissor) {
    let c = [b[0].max(s[0] as f32), b[1].max(s[1] as f32), b[2].min(s[2] as f32), b[3].min(s[3] as f32)];
    if c[0] < c[2] && c[1] < c[3] {
        *t = [t[0].min(c[0]), t[1].min(c[1]), t[2].max(c[2]), t[3].max(c[3])];
    }
}

fn clear_color(raw: RawWindow, c: Color) -> [f32; 4] {
    let c = if matches!(raw, RawWindow::Wayland { frosted: true, .. } | RawWindow::Xcb { frosted: true, .. }) && c.f()[3] >= 1.0 { c.a(0.72) } else { c };
    let c = c.f();
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// Whether the view reaches beyond the rows that exist so far.
fn missing(s: &Scroll, p: &Props) -> bool {
    s.ready.is_some_and(|(a, b)| s.at[1] < a - 0.5 || s.at[1] + p.h as f64 > b + 0.5)
}

#[derive(Clone, Copy, PartialEq)]
struct Place {
    /// Inside of something on its way out.
    leaves: bool,
    m: [f32; 4],
    t: [f32; 2],
    opacity: f32,
    clip: Clip,
    scissor: Scissor,
    /// Only moved, not scaled or turned: can sit on whole pixels.
    flat: bool,
    /// What is behind is opaque, or at least known: subpixel text works.
    lcd: bool,
    /// Where the scrolling area around it is on screen.
    view: Option<[f32; 4]>,
}

impl Place {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.m[0] * x + self.m[2] * y + self.t[0], self.m[1] * x + self.m[3] * y + self.t[1])
    }
    /// How far that is in this space, for a distance on screen.
    fn back(&self, x: f32, y: f32) -> [f32; 2] {
        let [a, b, c, d] = self.m;
        let whole = a * d - b * c;
        if whole.abs() < 1e-6 { [0.0; 2] } else { [(d * x - c * y) / whole, (a * y - b * x) / whole] }
    }
    /// Cuts off what is outside of a layer of this size, where a box of whole pixels cannot.
    fn clip_to(&self, [w, h]: [f32; 2], p: &Props) -> Option<Clip> {
        let k = self.scale();
        let turned = self.m[1].abs() > 1e-4 * k || self.m[0] < 0.0;
        // Straight edges become soft ones with the smallest of corners.
        let radius = if turned { (p.radius * k).max(0.01) } else { p.radius * k };
        let ((x, y), hw, hh) = (self.at(w / 2.0, h / 2.0), w * k / 2.0, h * k / 2.0);
        (radius > 0.0).then(|| Clip { rect: [x - hw, y - hh, x + hw, y + hh], turn: if turned { [self.m[0] / k, self.m[1] / k] } else { [1.0, 0.0] }, radius, smoothing: p.smoothing })
    }
    fn scale(&self) -> f32 {
        self.m[0].hypot(self.m[1])
    }
    /// Screen box around a rectangle in this space.
    fn bounds(&self, r: [f32; 4]) -> [f32; 4] {
        let p = [self.at(r[0], r[1]), self.at(r[2], r[1]), self.at(r[0], r[3]), self.at(r[2], r[3])];
        p.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
    }
}
