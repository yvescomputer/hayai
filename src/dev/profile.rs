//! The profiler: what every frame cost, what caused it, and how long input took to show.
//!
//! The app thread notes what a cycle did and hands a number over with the commit; the render thread
//! notes when that commit was drawn. Nothing is written down unless the panel shows it or a
//! recording runs. Work of the tools themselves is left out where it can be told apart.

use super::{Site, as_tool, inspect, kit::*, notice};
use crate::{
    app::post,
    base::*,
    driver::FrameStats,
    reactive::{Signal, signal},
    render::Frame,
    scene::*,
    task::after,
    ui::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    fmt::Write as _,
    panic::Location,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Place = Option<&'static Location<'static>>;

/// Someone wants to know: the panel or a recording.
static ON: AtomicBool = AtomicBool::new(false);
static VISIBLE: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Option<Log>> = Mutex::new(None);
/// When input reached the render thread, for what is on its way to the app: number and time.
static INPUTS: Mutex<VecDeque<(u64, Instant)>> = Mutex::new(VecDeque::new());

#[derive(Clone, Default, Debug)]
struct Shot {
    /// Seconds.
    app: f32,
    render: f32,
    gpu: f32,
    period: f32,
    late: bool,
    latency: Option<f32>,
    draws: usize,
    layers: usize,
    instances: u32,
}

#[derive(Clone, Default, Debug)]
struct Cause {
    signal: Place,
    set: Place,
}

/// One turn of the app thread that changed something.
#[derive(Clone, Default, Debug)]
struct Turn {
    causes: Vec<Cause>,
    effects: u32,
    laid_out: u32,
    painted: u32,
    patched: u32,
    took: f32,
}

struct Log {
    shots: VecDeque<Shot>,
    turns: VecDeque<Turn>,
    late: u64,
    frames: u64,
    bytes: u64,
    record: Option<Record>,
}
const SHOTS: usize = 160;

fn log<R>(f: impl FnOnce(&mut Log) -> R) -> R {
    let mut l = LOG.lock().unwrap_or_else(|e| e.into_inner());
    f(l.get_or_insert_with(|| Log { shots: VecDeque::new(), turns: VecDeque::new(), late: 0, frames: 0, bytes: 0, record: None }))
}

// ---- App thread ----

/// What a layer went through so far.
#[derive(Clone, Copy, Default)]
pub struct LayerStats {
    layer: LayerId,
    pub paints: u32,
    pub patches: u32,
    pub shapes: usize,
    pub glyphs: usize,
}

#[derive(Default)]
struct Cycle {
    turn: Turn,
    spans: Vec<(&'static str, Instant, Duration)>,
    /// Layers painted, and whether they belong to the tools.
    layers: Vec<(LayerId, bool)>,
    input: Option<Instant>,
}

thread_local! {
    static CYCLE: RefCell<Cycle> = RefCell::default();
    static LAYERS: RefCell<HashMap<NodeId, LayerStats>> = RefCell::default();
    /// Inputs handled so far; the render thread counts those it sent.
    static HANDLED: Cell<u64> = const { Cell::new(0) };
    static SAVED: Cell<(u64, &'static str)> = const { Cell::new((0, "")) };
}

fn cycle<R>(f: impl FnOnce(&mut Cycle) -> R) -> R {
    CYCLE.with(|c| f(&mut c.borrow_mut()))
}

pub fn layer(id: NodeId) -> LayerStats {
    LAYERS.with(|l| l.borrow().get(&id).copied().unwrap_or_default())
}

pub fn effect_ran(_: Site) {
    if ON.load(Relaxed) {
        cycle(|c| c.turn.effects += 1);
    }
}
pub fn cause(signal: Site, by: Site) {
    if ON.load(Relaxed) {
        cycle(|c| if c.turn.causes.len() < 8 {
            c.turn.causes.push(Cause { signal: signal.at, set: by.at });
        });
    }
}
pub fn laid_out(id: NodeId, site: Site) {
    if !site.tool {
        cycle(|c| c.turn.laid_out += 1);
        inspect::laid_out(id);
    }
}
pub fn painted(id: NodeId, layer: LayerId, site: Site, content: &Content) {
    cycle(|c| {
        c.layers.push((layer, site.tool));
        c.turn.painted += !site.tool as u32;
    });
    if !site.tool {
        LAYERS.with(|l| {
            let mut l = l.borrow_mut();
            let e = l.entry(id).or_default();
            if e.layer != layer {
                *e = LayerStats { layer, ..Default::default() };
            }
            e.paints += 1;
            (e.shapes, e.glyphs) = (content.shapes.len(), content.glyphs.len());
        });
        inspect::painted(id);
    }
}
/// A single element was painted again inside its layer.
pub fn patched(id: NodeId, layer: NodeId, site: Site) {
    if !site.tool {
        cycle(|c| c.turn.patched += 1);
        LAYERS.with(|l| if let Some(e) = l.borrow_mut().get_mut(&layer) { e.patches += 1 });
        inspect::painted(id);
    }
}
/// The app got one more input.
pub fn handled() {
    let n = HANDLED.get() + 1;
    HANDLED.set(n);
    if ON.load(Relaxed) {
        let mut q = INPUTS.lock().unwrap();
        while let Some((_, t)) = q.pop_front_if(|i| i.0 <= n) {
            cycle(|c| c.input = c.input.or(Some(t)));
        }
    }
}
pub fn span<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    if !ON.load(Relaxed) {
        return f();
    }
    let start = Instant::now();
    let out = f();
    let took = start.elapsed();
    // Most steps have nothing to do and are over at once.
    if took > Duration::from_micros(2) {
        cycle(|c| c.spans.push((name, start, took)));
    }
    out
}

/// What travels with a commit.
#[derive(Default)]
pub struct CommitInfo {
    input: Option<Instant>,
    saved: (u64, &'static str),
    layers: Vec<(LayerId, bool)>,
    took: f32,
    tools: bool,
}

pub fn commit(c: &mut Commit) {
    let mut now = cycle(std::mem::take);
    let t = &now.turn;
    let idle = t.laid_out + t.painted + t.patched + t.effects == 0 && t.causes.is_empty();
    now.turn.took = now.spans.iter().map(|s| s.2.as_secs_f32()).sum();
    c.dev = CommitInfo { input: now.input, saved: SAVED.take(), layers: now.layers, took: now.turn.took, tools: idle && now.input.is_none() };
    if !ON.load(Relaxed) || idle {
        return;
    }
    log(|l| {
        if let Some(r) = &mut l.record {
            let why = why(&now.turn);
            for (name, at, took) in &now.spans {
                r.add(name, 1, *at, *took, if *name == "paint" { why.clone() } else { String::new() });
            }
        }
        if !c.is_empty() {
            l.turns.push_back(now.turn);
            if l.turns.len() > 40 {
                l.turns.pop_front();
            }
        }
    });
}

/// The next commit shows a change of the source from this time (microseconds since 1970).
pub fn saved_at(us: u64, what: &'static str) {
    SAVED.set((us, what));
}

// ---- Render thread ----

#[derive(Default)]
pub struct Frames {
    sent: u64,
    /// Scrolling, which the render thread does alone.
    direct: Option<Instant>,
    input: Option<Instant>,
    saved: (u64, &'static str),
    tools: HashSet<LayerId>,
    took: f32,
    /// Why the next frame is drawn: the app, or only the tools.
    by_app: bool,
    by_tools: bool,
    late: u64,
}

impl Frames {
    pub fn input(&mut self, to_app: bool) {
        self.sent += to_app as u64;
        if ON.load(Relaxed) {
            let now = Instant::now();
            if to_app {
                INPUTS.lock().unwrap().push_back((self.sent, now));
            } else {
                self.direct = self.direct.or(Some(now));
            }
            log(|l| if let Some(r) = &mut l.record { r.point("input", now) });
        }
    }
    pub fn applied(&mut self, c: CommitInfo) {
        for (l, tool) in c.layers {
            if tool { self.tools.insert(l); } else { self.tools.remove(&l); }
        }
        if c.saved.0 != 0 {
            self.saved = c.saved;
        }
        self.input = self.input.or(c.input);
        self.took += c.took;
        (self.by_app, self.by_tools) = (self.by_app || !c.tools, self.by_tools || c.tools);
    }
    pub fn moves(&mut self, l: LayerId) {
        let tool = self.tools.contains(&l);
        (self.by_app, self.by_tools) = (self.by_app || !tool, self.by_tools || tool);
    }
    pub fn on(&self) -> bool {
        ON.load(Relaxed)
    }
    pub fn drew(&mut self, start: Instant, period: f32, stats: FrameStats, bytes: u64, f: &Frame) {
        if self.saved.0 != 0 {
            let (at, what) = std::mem::take(&mut self.saved);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
            let ms = now.saturating_sub(at).div_ceil(1000);
            eprintln!("{what:>10}  {ms} ms from save to pixels");
            post(move || notice::toast(format!("{what} in {ms} ms")));
        }
        let (input, direct, took) = (self.input.take(), self.direct.take(), std::mem::take(&mut self.took));
        let only_tools = self.by_tools && !self.by_app && direct.is_none();
        (self.by_app, self.by_tools) = (false, false);
        if !ON.load(Relaxed) {
            self.late = stats.late;
            return;
        }
        let late = stats.late.saturating_sub(self.late);
        self.late = stats.late;
        let end = Instant::now();
        let latency = input.into_iter().chain(direct).min().map(|i| end.duration_since(i).as_secs_f32());
        log(|l| {
            // Whether a frame came too late is only known once the next one is due.
            if let Some(s) = l.shots.back_mut().filter(|_| late > 0) {
                s.late = true;
                l.late += late;
            }
            if let Some(r) = &mut l.record {
                r.add(if only_tools { "frame (tools)" } else { "frame" }, 2, start, end - start, latency.map_or(String::new(), |v| format!("\"input to frame ms\":{:.2}", v * 1e3)));
                r.add("gpu", 3, end, Duration::from_secs_f32(stats.gpu), String::new());
                if late > 0 {
                    r.point("late frame", start);
                }
            }
            if only_tools {
                return;
            }
            (l.frames, l.bytes) = (l.frames + 1, bytes);
            l.shots.push_back(Shot { app: took, render: stats.cpu, gpu: stats.gpu, period, late: false, latency, draws: f.draws.len(), layers: f.layers.len(), instances: f.runs.iter().map(|r| r.count).sum() });
            if l.shots.len() > SHOTS {
                l.shots.pop_front();
            }
        });
        if !only_tools && VISIBLE.load(Relaxed) && !ASKED.swap(true, Relaxed) {
            post(|| as_tool(|| _ = after(Duration::from_millis(100), refresh)));
        }
    }
}
/// The panel is going to update itself.
static ASKED: AtomicBool = AtomicBool::new(false);

// ---- Recording ----

/// Events for chrome://tracing, ui.perfetto.dev and friends.
struct Record {
    start: Instant,
    events: String,
    count: u64,
}
/// Where the recording from `HAYAI_RECORD` goes when the app ends.
static TO_FILE: Mutex<Option<String>> = Mutex::new(None);

impl Record {
    fn new() -> Record {
        let names = [(1, "App thread"), (2, "Render thread"), (3, "GPU")];
        let events = names.map(|(t, n)| format!("{{\"ph\":\"M\",\"pid\":1,\"tid\":{t},\"name\":\"thread_name\",\"args\":{{\"name\":\"{n}\"}}}},\n")).concat();
        Record { start: Instant::now(), events, count: 0 }
    }
    fn at(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.start).as_secs_f64() * 1e6
    }
    fn add(&mut self, name: &str, tid: u32, at: Instant, took: Duration, args: String) {
        let ts = self.at(at);
        self.count += 1;
        _ = writeln!(self.events, "{{\"ph\":\"X\",\"pid\":1,\"tid\":{tid},\"name\":\"{name}\",\"ts\":{ts:.1},\"dur\":{:.1},\"args\":{{{args}}}}},", took.as_secs_f64() * 1e6);
    }
    fn point(&mut self, name: &str, at: Instant) {
        let ts = self.at(at);
        _ = writeln!(self.events, "{{\"ph\":\"i\",\"s\":\"t\",\"pid\":1,\"tid\":2,\"name\":\"{name}\",\"ts\":{ts:.1}}},");
    }
    fn save(self, path: &str) -> std::io::Result<()> {
        let list = self.events.trim_end().trim_end_matches(',');
        std::fs::write(path, format!("{{\"traceEvents\":[\n{list}\n]}}\n"))
    }
}

fn place(at: Place) -> String {
    at.map_or("?".into(), |a| format!("{}:{}", a.file().rsplit(['/', '\\']).next().unwrap_or(""), a.line()))
}
fn why(t: &Turn) -> String {
    let causes: Vec<String> = t.causes.iter().map(|c| format!("\"signal {} set at {}\"", place(c.signal), place(c.set))).collect();
    format!(
        "\"causes\":[{}],\"effects\":{},\"laid out\":{},\"layers painted\":{},\"elements patched\":{}",
        causes.join(","), t.effects, t.laid_out, t.painted, t.patched
    )
}

fn update_on() {
    ON.store(VISIBLE.load(Relaxed) || log(|l| l.record.is_some()), Relaxed);
}

/// `HAYAI_RECORD=file.json` records from launch to the end.
pub fn started() {
    if let Ok(p) = std::env::var("HAYAI_RECORD") {
        *TO_FILE.lock().unwrap() = Some(p);
        log(|l| l.record = Some(Record::new()));
        update_on();
    }
}
pub fn ended() {
    let Some(path) = TO_FILE.lock().unwrap().take() else { return };
    if let Some(r) = log(|l| l.record.take()) {
        match r.save(&path) {
            Ok(()) => eprintln!("hayai: recording saved to {path}"),
            Err(e) => eprintln!("hayai: cannot write {path}: {e}"),
        }
    }
}

fn toggle_recording(s: Signal<bool>) {
    let Some(r) = log(|l| if s.peek() { l.record.take() } else { l.record = Some(Record::new()); None }) else {
        s.set(true);
        return update_on();
    };
    s.set(false);
    update_on();
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let path = std::env::temp_dir().join(format!("hayai-{n}.json")).to_string_lossy().into_owned();
    let count = r.count;
    notice::toast(match r.save(&path) {
        Ok(()) => format!("{count} events saved to {path}"),
        Err(e) => format!("Cannot write {path}: {e}"),
    });
    super::edit::copy(path);
}

// ---- The panel ----

#[derive(Clone, Default, PartialEq)]
struct Numbers {
    app: [f32; 2],
    render: [f32; 2],
    gpu: [f32; 2],
    latency: [f32; 2],
    late: u64,
    frames: u64,
    draws: usize,
    layers: usize,
    instances: u32,
    bytes: u64,
}

thread_local! {
    static VIEW: Cell<Option<(Signal<Numbers>, Signal<Vec<String>>, El)>> = const { Cell::new(None) };
}

pub fn show(on: bool) {
    VISIBLE.store(on, Relaxed);
    if on {
        INPUTS.lock().unwrap().clear();
    }
    update_on();
    if on {
        refresh();
    }
}

/// The render thread asks for this after frames, at most ten times a second.
fn refresh() {
    ASKED.store(false, Relaxed);
    let Some((numbers, turns, graph)) = VIEW.get().filter(|v| v.0.alive() && VISIBLE.load(Relaxed)) else { return };
    let (n, t, shots) = log(|l| {
        let part = |f: &dyn Fn(&Shot) -> Option<f32>| {
            let v: Vec<f32> = l.shots.iter().filter_map(f).collect();
            [v.iter().sum::<f32>() / v.len().max(1) as f32 * 1e3, v.iter().fold(0.0, |a: f32, b| a.max(*b)) * 1e3]
        };
        let last = l.shots.back().cloned().unwrap_or_default();
        let n = Numbers {
            app: part(&|s| Some(s.app).filter(|v| *v > 0.0)), render: part(&|s| Some(s.render)), gpu: part(&|s| Some(s.gpu)), latency: part(&|s| s.latency),
            late: l.late, frames: l.frames, draws: last.draws, layers: last.layers, instances: last.instances, bytes: l.bytes,
        };
        (n, l.turns.iter().rev().take(6).cloned().collect::<Vec<_>>(), l.shots.iter().cloned().collect::<Vec<_>>())
    });
    numbers.set(n);
    turns.set(t.iter().map(|t| {
        let mut why: Vec<String> = t.causes.iter().map(|c| format!("signal {}, set at {}", place(c.signal), place(c.set))).collect();
        why.dedup();
        let first = match why.len() {
            0 => "Scrolling, input or a direct change".into(),
            1 => why.remove(0),
            n => format!("{} and {} more", why[0], n - 1),
        };
        let did = [(t.effects, "effect", "s"), (t.laid_out, "laid out", ""), (t.painted, "layer", "s"), (t.patched, "single paint", "s")];
        let did = did.iter().filter(|d| d.0 > 0).map(|&(n, what, s)| format!("{n} {what}{}, ", if n == 1 { "" } else { s })).collect::<String>();
        format!("{first}\n{did}{:.2} ms", t.took * 1e3)
    }).collect());
    graph.with_widget(|g: &mut Graph| {
        g.0 = shots;
        (Redo::Paint, ())
    });
}

const APP: Color = ACCENT;
const RENDER: Color = GREEN;
const GPU: Color = AMBER;

/// One bar per frame, newest on the right, all three parts on top of each other.
struct Graph(Vec<Shot>);
impl Widget for Graph {
    fn measure(&mut self, _: &mut MeasureCx, w: f32) -> (f32, f32) {
        (w, 112.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        let (r, s) = (cx.rect, cx.scale);
        let period = self.0.last().map_or(1.0 / 60.0, |s| s.period);
        // The whole height is one and a half refreshes, or more if frames need more.
        let worst = self.0.iter().map(|s| s.app + s.render + s.gpu).fold(0.0, f32::max);
        let full = (period * 1.5).max(worst * 1.05).min(period * 6.0);
        let step = r.w / SHOTS as f32;
        let mut bar = |x: f32, y: f32, w: f32, h: f32, c: Color| cx.out.shape(Shape { rect: [x, y, w, h], colors: [c.0; 4], ..Default::default() });
        let line = (r.y + r.h * (1.0 - period / full)).round();
        bar(r.x, line, r.w, s.round().max(1.0), rgb(0xFFFFFF).a(0.16));
        for (i, shot) in self.0.iter().rev().enumerate() {
            let x = r.x + r.w - (i + 1) as f32 * step;
            let mut y = r.y + r.h;
            if shot.late {
                bar(x, r.y, step, r.h, RED.a(0.28));
            }
            for (v, c) in [(shot.app, APP), (shot.render, RENDER), (shot.gpu, GPU)] {
                let h = (v / full * r.h).min(y - r.y);
                if h > 0.0 {
                    bar(x, y - h, (step - s * 0.5).max(1.0), h.max(1.0), c);
                    y -= h;
                }
            }
        }
    }
}

fn tile(name: &'static str, color: Color, n: Signal<Numbers>, f: fn(&Numbers) -> [f32; 2]) -> El {
    col().w(Len::Px(0.0)).grow().pad(12.0, 10.0).gap(2.0).radius(11.0).smooth(0.6).bg(rgb(0xFFFFFF).a(0.045)).children([
        row().align(Align::Center).gap(6.0).children([col().size(7.0, 7.0).radius(2.5).bg(color), label(name, 12.0, 480.0, DIM)]),
        text(move || { let v = n.with(f); if v[1] == 0.0 { "\u{2013}".into() } else { format!("{:.2} ms", v[0]) } }).font(18.0, 640.0).color(INK).tabular(),
        text(move || format!("worst {:.2} ms", n.with(f)[1])).font(11.5, 460.0).color(FAINT).tabular(),
    ])
}

/// Memory of the whole program in bytes, where the system tells cheaply.
fn memory() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/statm").ok()?;
    Some(s.split(' ').nth(1)?.parse::<u64>().ok()? * 4096)
}
fn megabytes(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1048576.0)
}

pub fn view() -> El {
    let (n, turns, recording) = (signal(Numbers::default()), signal(vec![]), signal(log(|l| l.record.is_some())));
    let graph = widget(Graph(vec![]));
    VIEW.set(Some((n, turns, graph)));
    let fact = |name: &'static str, f: Box<dyn Fn(&Numbers) -> String>| {
        row().align(Align::Center).children([label(name, 12.0, 440.0, DIM).grow(), text(move || n.with(&f)).font(12.0, 520.0).color(INK).tabular().one_line()])
    };
    let record = button("", move || as_tool(|| toggle_recording(recording))).keep_focus();
    record.clear().children([
        col().size(8.0, 8.0).radius(4.0).bg(move || if recording.get() { RED } else { FAINT }),
        col().w(7.0),
        text(move || if recording.get() { "Stop and save" } else { "Record" }.to_string()).font(12.0, 560.0).color(INK),
    ]);
    col().scroll().pad(16.0, 4.0).gap(14.0).children([
        row().gap(8.0).children([record, button("Clear", || {
            log(|l| { l.shots.clear(); l.turns.clear(); (l.late, l.frames) = (0, 0) });
            as_tool(refresh);
        }).keep_focus()]),
        col().pad(10.0, 10.0).radius(12.0).smooth(0.6).bg(rgb(0x000000).a(0.28)).child(graph.w(Len::Part(1.0))),
        row().gap(8.0).children([tile("App thread", APP, n, |n| n.app), tile("Render thread", RENDER, n, |n| n.render)]),
        row().gap(8.0).children([tile("GPU", GPU, n, |n| n.gpu), tile("Input to frame", INK, n, |n| n.latency)]),
        col().gap(7.0).children([
            fact("late frames", Box::new(|n| format!("{} of {}", n.late, n.frames))),
            fact("drawn in the last frame", Box::new(|n| format!("{} layers, {} draws", n.layers, n.draws))),
            fact("instances in it", Box::new(|n| n.instances.to_string())),
            fact("glyph atlas in use", Box::new(|_| format!("{:.0}%", ui(|u| u.text.atlas.in_use()) * 100.0))),
            fact("layers on the GPU", Box::new(|n| megabytes(n.bytes))),
            fact("memory", Box::new(|_| memory().map_or("\u{2013}".into(), megabytes))),
        ]),
        label("LATEST CHANGES", 11.5, 640.0, FAINT),
        col().gap(10.0).dynamic(move || turns.get().into_iter().map(|t| {
            let (a, b) = t.split_once('\n').unwrap();
            col().gap(1.0).children([text(a).font(12.5, 540.0).color(INK), text(b).font(12.0, 440.0).color(DIM)])
        }).collect()),
        col().h(8.0),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestApp;

    #[test]
    fn a_change_is_traced_back_to_its_signal() {
        let n = signal(1);
        let mut app = TestApp::new(200.0, 100.0, move || col().children([text(move || format!("{}", n.get())), text("still")]));
        app.settle();
        show(true);
        let line = line!() + 1;
        n.set(2);
        app.update();
        // Other tests write into the same log.
        let own = |t: &&Turn| t.causes.iter().any(|c| c.set.is_some_and(|s| s.file() == file!() && s.line() == line));
        let (turn, trace) = log(|l| l.turns.iter().rev().find(own).map(|t| (t.clone(), why(t)))).expect("no turn with that signal");
        assert_eq!(turn.causes.len(), 1);
        assert_eq!((turn.effects, turn.painted + turn.patched), (1, 1), "{trace}");
        show(false);
        n.set(3);
        app.update();
        assert_eq!(cycle(|c| c.turn.causes.len()), 0, "nothing is written down when nobody asks");

        let mut r = Record::new();
        r.add("paint", 1, Instant::now(), Duration::from_micros(5), trace);
        let path = std::env::temp_dir().join(format!("hayai-trace-{}.json", std::process::id()));
        r.save(path.to_str().unwrap()).unwrap();
        let s = std::fs::read_to_string(&path).unwrap();
        _ = std::fs::remove_file(path);
        assert!(s.starts_with("{\"traceEvents\":[") && s.ends_with("}\n]}\n") && s.contains("set at profile.rs:"), "{s}");
    }
}
