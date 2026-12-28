//! Charts: lines, areas, bars, a ring, and small ones for a line of text. They grow when they appear, change when their
//! numbers do, and tell the exact ones under the pointer. Any number of points: no more is drawn than there are pixels.

use super::*;
use crate::{clock::now as clock_now, input::*, scene::Cursor, task::on_frame, text::TextStyle};
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, time::Instant};

/// Numbers of one kind in a chart. Made with [`series`].
#[derive(Clone)]
pub struct Series {
    name: String,
    values: Rc<Vec<f64>>,
    color: Option<Color>,
}
/// Numbers and what they are: `series("Visitors", vec![12.0, 18.0, 9.0])`. `f64::NAN` leaves a gap.
pub fn series(name: impl Into<String>, values: impl Into<Vec<f64>>) -> Series {
    Series { name: name.into(), values: Rc::new(values.into()), color: None }
}
impl Series {
    /// Instead of the one the look has for its place in the chart.
    pub fn color(self, c: Color) -> Series {
        Series { color: Some(c), ..self }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Line,
    Area,
    Bars,
}
type Tell<T> = Rc<dyn Fn(T) -> String>;

/// A chart being put together. Made by [`line_chart`], [`area_chart`] and [`bar_chart`], ends with `build`.
#[must_use = "call `build` to get the element"]
pub struct Chart {
    data: Signal<Rc<Vec<Series>>>,
    shape: Shape,
    stacked: bool,
    zero: bool,
    names: Tell<usize>,
    values: Tell<f64>,
}
fn chart<M>(data: impl Prop<Vec<Series>, M>, shape: Shape) -> Chart {
    let all = signal(Rc::new(vec![]));
    data.bind(move |d| all.update(|a| *a = Rc::new(d)));
    Chart { data: all, shape, stacked: false, zero: shape != Shape::Line, names: Rc::new(|i| (i + 1).to_string()), values: Rc::new(short) }
}
/// How something changes. The scale fits the numbers and need not begin at zero.
///
/// ```no_run
/// # use hayai::{*, kit::*};
/// # let days = signal(vec![1.0, 2.0]);
/// line_chart(move || vec![series("Visitors", days.get())]).names(|i| format!("Day {}", i + 1)).build().label("Visitors").h(220.0);
/// ```
pub fn line_chart<M>(data: impl Prop<Vec<Series>, M>) -> Chart {
    chart(data, Shape::Line)
}
/// Like a line chart, with the area down to zero filled. With `stacked` it shows what a sum is made of.
pub fn area_chart<M>(data: impl Prop<Vec<Series>, M>) -> Chart {
    chart(data, Shape::Area)
}
/// How much of something there is, side by side or `stacked`.
pub fn bar_chart<M>(data: impl Prop<Vec<Series>, M>) -> Chart {
    chart(data, Shape::Bars)
}

/// "1.2M" for 1234567: as much as is needed next to an axis.
fn short(v: f64) -> String {
    let (k, unit) = match v.abs() {
        a if a >= 1e9 => (1e9, "B"),
        a if a >= 1e6 => (1e6, "M"),
        a if a >= 1e4 => (1e3, "K"),
        _ => (1.0, ""),
    };
    let v = v / k;
    let s = format!("{:.*}", if v.abs() >= 100.0 || v.fract().abs() < 1e-9 { 0 } else if v.abs() >= 1.0 { 1 } else { 2 }, v);
    format!("{}{unit}", if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s })
}

/// Where the numbers are, in the canvas: the area for them, and what its lower and upper edge stand for.
#[derive(Clone, PartialEq, Default)]
struct Plan {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    low: f64,
    high: f64,
    ticks: Vec<f64>,
    /// Points along the bottom.
    n: usize,
}
impl Plan {
    /// Where point `i` is: on the edges for lines, in the middle of its share for bars.
    fn at(&self, i: usize, shape: Shape) -> f32 {
        let n = self.n.max(1) as f32;
        self.x + if shape == Shape::Bars { (i as f32 + 0.5) / n * self.w } else if self.n < 2 { self.w / 2.0 } else { i as f32 / (n - 1.0) * self.w }
    }
    /// The point that is nearest.
    fn near(&self, x: f32, shape: Shape) -> Option<usize> {
        let (f, n) = ((x - self.x) / self.w.max(1.0), self.n);
        let i = if shape == Shape::Bars { (f * n as f32).floor() } else { (f * (n.max(1) - 1) as f32).round() };
        (n > 0).then(|| (i.max(0.0) as usize).min(n - 1))
    }
    fn up(&self, v: f64) -> f32 {
        ((v - self.low) / (self.high - self.low)) as f32
    }
}

/// Round numbers around `low..high`, about as many as fit.
fn ticks(low: f64, high: f64, room: f32) -> (f64, f64, Vec<f64>) {
    let (low, high) = if !(low.is_finite() && high.is_finite()) { (0.0, 1.0) } else if high > low { (low, high) } else { (low - low.abs().max(1.0) * 0.5, low + low.abs().max(1.0) * 0.5) };
    let raw = (high - low) / (room / 46.0).clamp(2.0, 8.0) as f64;
    let ten = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().find(|m| m * ten >= raw * 0.999).unwrap_or(10.0) * ten;
    let (first, last) = ((low / step + 1e-9).floor(), (high / step - 1e-9).ceil());
    (first * step, last * step, (0..=(last - first) as i64).map(|i| (first + i as f64) * step).collect())
}

/// For every series, from where to where each point reaches, as shares of the height.
type Spans = Rc<Vec<Vec<[f32; 2]>>>;
/// Numbers on their way from where they were to where they belong.
#[derive(Clone)]
struct Moving {
    from: Spans,
    to: Spans,
}
impl Moving {
    fn at(&self, s: usize, i: usize, k: f32) -> [f32; 2] {
        // Not every series has as many points as the longest.
        let Some(&to) = self.to[s].get(i) else { return [f32::NAN; 2] };
        if k >= 1.0 {
            return to;
        }
        // Another number of points before: what was at the same place.
        let old = self.from.get(s).filter(|o| !o.is_empty()).map_or([0.0; 2], |o| {
            let n = self.to[s].len();
            if o.len() == n { o[i] } else { o[((i as f32 / (n.max(2) - 1) as f32) * (o.len() - 1) as f32).round() as usize] }
        });
        let mix = |a: f32, b: f32| if a.is_nan() || b.is_nan() { b } else { a + (b - a) * k };
        [mix(old[0], to[0]), mix(old[1], to[1])]
    }
}
/// Moves to `to` whenever that changes: what is moving, and how far it is.
fn follow(to: impl Fn() -> Spans + 'static) -> (Signal<Moving>, Signal<f32>) {
    let (now, k) = (signal(Moving { from: Rc::default(), to: Rc::default() }), signal(1.0f32));
    let timer: Rc<RefCell<Option<crate::Timer>>> = Rc::default();
    effect(move || {
        let new = to();
        untrack(|| {
            let old = now.with(|m| {
                let k = k.peek();
                if k >= 1.0 { m.to.clone() } else { Rc::new((0..m.to.len()).map(|s| (0..m.to[s].len()).map(|i| m.at(s, i, k)).collect()).collect()) }
            });
            now.update(|m| *m = Moving { from: old, to: new });
            if let Some(t) = timer.take() {
                t.stop();
            }
            if progress::calm() || now.with(|m| m.to.iter().all(|s| s.is_empty())) {
                k.set(1.0);
                return;
            }
            k.set(0.0);
            let start: Instant = clock_now();
            let slot = timer.clone();
            *timer.borrow_mut() = Some(on_frame(move |_| {
                let t = (clock_now() - start).as_secs_f32() / 0.55;
                // Fast first, then ever slower.
                k.set(1.0 - (1.0 - t.min(1.0)).powi(4));
                if t >= 1.0 {
                    if let Some(t) = slot.take() {
                        t.stop();
                    }
                }
            }));
        });
    });
    (now, k)
}

/// The points of a line on screen, at most a few for each pixel along the way: where it goes in, the lowest, the highest,
/// and where it goes out. Each piece between two gaps comes by itself.
fn thin(n: usize, x: impl Fn(usize) -> f32, y: impl Fn(usize) -> f32) -> Vec<Vec<(f32, f32)>> {
    let mut out = vec![vec![]];
    let dense = n > 2 && (x(n - 1) - x(0)) / (n as f32) < 0.4;
    let mut i = 0;
    while i < n {
        let (px, first) = (x(i), y(i));
        if first.is_nan() {
            if !out.last().unwrap().is_empty() {
                out.push(vec![]);
            }
            i += 1;
            continue;
        }
        let line: &mut Vec<(f32, f32)> = out.last_mut().unwrap();
        line.push((px, first));
        i += 1;
        if !dense {
            continue;
        }
        let (mut low, mut high, mut last) = ((i, first), (i, first), first);
        while i < n && x(i) < px + 1.0 {
            let v = y(i);
            if v.is_nan() {
                break;
            }
            if v < low.1 { low = (i, v) }
            if v > high.1 { high = (i, v) }
            last = v;
            i += 1;
        }
        let (a, b) = if low.0 < high.0 { (low, high) } else { (high, low) };
        for p in [a.1, b.1, last] {
            if line.last().unwrap().1 != p {
                line.push((px + 0.5, p));
            }
        }
    }
    out.retain(|l| !l.is_empty());
    out
}
/// Lines of very many points while they are on their way: the lowest and the highest for each pixel, looked up once, move
/// instead of all of them.
#[derive(Default)]
struct Rough {
    of: Option<Spans>,
    wide: usize,
    lines: BTreeMap<usize, Vec<[f32; 2]>>,
}
impl Rough {
    /// Two points per pixel, each with where it comes from and where it goes.
    fn line(&mut self, m: &Moving, s: usize, w: f32) -> &[[f32; 2]] {
        let wide = w as usize * 2;
        if self.wide != wide || !self.of.as_ref().is_some_and(|o| Rc::ptr_eq(o, &m.to)) {
            *self = Rough { of: Some(m.to.clone()), wide, lines: BTreeMap::new() };
        }
        self.lines.entry(s).or_insert_with(|| {
            let n = m.to[s].len();
            let ends = |i: usize, k: f32| (i * n / (wide / 2)..(i + 1) * n / (wide / 2)).map(|i| m.at(s, i, k)[1]).fold((f32::NAN, f32::NAN), |(l, h), v| (l.min(v), h.max(v)));
            (0..wide / 2).flat_map(|i| {
                let (a, b) = (ends(i, 0.0), ends(i, 1.0));
                [[a.0, b.0], [a.1, b.1]]
            }).collect()
        })
    }
}
/// Goes on through these points. A few are joined by curves that never go beyond them, so no value is made up.
fn through(path: Path, p: &[(f32, f32)]) -> Path {
    let n = p.len();
    if n < 3 || n > 160 {
        return p.iter().skip(1).fold(path, |l, p| l.line_to(p.0, p.1));
    }
    let slope: Vec<f32> = p.windows(2).map(|w| if w[1].0 == w[0].0 { 0.0 } else { (w[1].1 - w[0].1) / (w[1].0 - w[0].0) }).collect();
    let turn = |i: usize| match i {
        0 => slope[0],
        i if i == n - 1 => slope[n - 2],
        i if slope[i - 1] * slope[i] <= 0.0 => 0.0,
        // The harmonic mean stays below three times the flatter one, which is what keeps the curve within.
        i => 2.0 * slope[i - 1] * slope[i] / (slope[i - 1] + slope[i]),
    };
    (0..n - 1).fold(path, |l, i| {
        let (a, b, d) = (p[i], p[i + 1], (p[i + 1].0 - p[i].0) / 3.0);
        l.cubic_to(a.0 + d, a.1 + turn(i) * d, b.0 - d, b.1 - turn(i + 1) * d, b.0, b.1)
    })
}
fn along(p: &[(f32, f32)]) -> Path {
    through(Path::new().move_to(p[0].0, p[0].1), p)
}

fn ink(t: &Tokens, all: &[Series], i: usize) -> Color {
    all.get(i).and_then(|s| s.color).unwrap_or(if all.len() == 1 { t.accent.fill } else { t.series.get(i).copied().unwrap_or(t.dim) })
}
fn style(t: &Tokens) -> TextStyle {
    TextStyle { size: t.text.note.size, font: t.font, color: t.dim, weight: t.text.note.weight, ..Default::default() }
}

impl Chart {
    /// What a point is called, below the chart and next to the pointer: `.names(|i| MONTHS[i].into())`
    pub fn names(self, f: impl Fn(usize) -> String + 'static) -> Chart {
        Chart { names: Rc::new(f), ..self }
    }
    /// How numbers are written: `.values(|v| format!("{v:.0} °C"))`
    pub fn values(self, f: impl Fn(f64) -> String + 'static) -> Chart {
        Chart { values: Rc::new(f), ..self }
    }
    /// Puts the series on top of each other, so that their sum can be seen.
    pub fn stacked(self) -> Chart {
        Chart { stacked: true, zero: true, ..self }
    }
    /// The scale of a line chart begins at zero too.
    pub fn from_zero(self) -> Chart {
        Chart { zero: true, ..self }
    }

    /// The finished element. Give it a height, or let it grow.
    #[cfg_attr(feature = "dev", track_caller)]
    pub fn build(self) -> El {
        let Chart { data, shape, stacked, zero, names, values } = self;
        // Series that were clicked away in the legend.
        let off = signal(BTreeSet::<usize>::new());
        let plot = col().grow().min_h(60.0).focusable().cursor(Cursor::Arrow);
        let size = plot.measured();

        let reach = memo(move || data.with(|d| off.with(|off| {
            let n = d.iter().map(|s| s.values.len()).max().unwrap_or(0);
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            let shown = || d.iter().enumerate().filter(|(i, _)| !off.contains(i)).map(|(_, s)| &s.values);
            if stacked {
                for i in 0..n {
                    let (down, up) = shown().filter_map(|v| v.get(i)).filter(|v| v.is_finite()).fold((0.0, 0.0), |(d, u), v| if *v < 0.0 { (d + v, u) } else { (d, u + v) });
                    (low, high) = (low.min(down), high.max(up));
                }
            } else {
                shown().flat_map(|v| v.iter()).filter(|v| v.is_finite()).for_each(|v| (low, high) = (low.min(*v), high.max(*v)));
            }
            if zero && low <= high { (low.min(0.0), high.max(0.0), n) } else { (low, high, n) }
        })));
        let v = values.clone();
        let plan = memo(move || {
            let (t, (w, h), (low, high, n)) = (theme(), size.get(), reach.get());
            let below = t.text.note.size * 1.9;
            let room = (h - 6.0 - below).max(1.0);
            let (low, high, ticks) = ticks(low, high, room);
            let p = Painter::new(w, h);
            let wide = ticks.iter().map(|x| p.text_size(&v(*x), &style(&t)).0).fold(0.0, f32::max).ceil() + 10.0;
            let (x, w) = if t.rtl { (0.0, w - wide) } else { (wide, w - wide) };
            Plan { x, y: 6.0, w: w.max(1.0), h: room, low, high, ticks, n }
        });
        let (now, k) = follow(move || {
            let p = plan.get();
            data.with(|d| off.with(|off| {
                let mut under = vec![[0.0f64; 2]; if stacked { p.n } else { 0 }];
                Rc::new(d.iter().enumerate().map(|(s, d)| d.values.iter().enumerate().map(|(i, v)| {
                    let v = if off.contains(&s) { 0.0 } else { *v };
                    if !stacked {
                        let base = if zero { 0.0 } else { p.low };
                        return [p.up(base), if v.is_finite() { p.up(v) } else { f32::NAN }];
                    }
                    let v = if v.is_finite() { v } else { 0.0 };
                    let u = &mut under[i][(v < 0.0) as usize];
                    let from = std::mem::replace(u, *u + v);
                    [p.up(from), p.up(from + v)]
                }).collect()).collect())
            }))
        });

        // The scale, and on top of it what is measured, so that only that is drawn again while it moves.
        let (v, nm) = (values.clone(), names.clone());
        let scale = canvas(move |c| plan.with(|p| {
            let t = theme();
            let st = style(&t);
            for v_ in &p.ticks {
                let y = (p.y + p.h * (1.0 - p.up(*v_))).round();
                let strong = *v_ == 0.0 && p.low < 0.0;
                c.rect(p.x, y, p.w, 1.0, 0.0, if strong { t.ink.a(0.25) } else { t.line });
                let (x, side) = if t.rtl { (p.x + p.w + 10.0, 0.0) } else { (p.x - 10.0, 1.0) };
                c.text(x, y, (side, 0.5), v(*v_), st.clone());
            }
            if p.n == 0 {
                return;
            }
            // As many names as have room, at round distances.
            let widest = [0, p.n / 2, p.n - 1].map(|i| c.text_size(&nm(i), &st).0).into_iter().fold(0.0, f32::max) + 18.0;
            let least = (widest * p.n as f32 / p.w).ceil().max(1.0) as usize;
            let ten = 10usize.pow(least.ilog10());
            let step = [1, 2, 5, 10].map(|m| m * ten).into_iter().find(|s| *s >= least).unwrap_or(least);
            for i in (0..p.n).step_by(step) {
                let name = nm(i);
                let half = c.text_size(&name, &st).0 / 2.0;
                let x = p.at(i, shape);
                if x + half <= c.w() + 1.0 {
                    c.text(x.max(half), p.y + p.h + 7.0, (0.5, 0.0), name, st.clone());
                }
            }
        })).fill();
        let rough = RefCell::new(Rough::default());
        let marks = canvas(move |c| {
            let (t, k) = (theme(), k.get());
            // `plan` changes together with the numbers.
            let p = plan.get();
            now.with(|m| data.with(|d| {
                let y = |v: f32| p.y + p.h * (1.0 - v);
                let on = |s: usize| off.with(|o| !o.contains(&s));
                if shape == Shape::Bars {
                    return bars(c, &t, &p, m, k, d, stacked, &on);
                }
                for s in 0..m.to.len().min(d.len()) {
                    if !on(s) && k >= 1.0 {
                        continue;
                    }
                    let (color, n) = (ink(&t, d, s), m.to[s].len());
                    let color = if on(s) { color } else { color.a(1.0 - k) };
                    let top = if k < 1.0 && !stacked && n as f32 > p.w * 4.0 {
                        let mut r = rough.borrow_mut();
                        let ends = r.line(m, s, p.w);
                        let all: Vec<(f32, f32)> = ends.iter().enumerate().map(|(i, [a, b])| (p.at(i * n / ends.len(), shape), y(a + (b - a) * k))).collect();
                        all.split(|p| p.1.is_nan()).filter(|l| !l.is_empty()).map(<[_]>::to_vec).collect()
                    } else {
                        thin(n, |i| p.at(i, shape), |i| y(m.at(s, i, k)[1]))
                    };
                    if shape == Shape::Area {
                        let base = if stacked { thin(n, |i| p.at(i, shape), |i| y(m.at(s, i, k)[0])) } else { vec![] };
                        for (i, line) in top.iter().enumerate() {
                            // Back along the top of what is below, or the floor.
                            let back = match base.get(i) {
                                Some(b) => b.iter().rev().copied().collect(),
                                None => { let floor = y(m.at(s, 0, k)[0]); vec![(line[line.len() - 1].0, floor), (line[0].0, floor)] }
                            };
                            let area = through(along(line).line_to(back[0].0, back[0].1), &back);
                            let deep = if stacked { (0.42, 0.42) } else { (0.26, 0.02) };
                            c.fill(&area.close(), Fill::vertical(color.a(color.f()[3] * deep.0), color.a(color.f()[3] * deep.1)));
                        }
                    }
                    let round = Stroke::new(if n > 2000 { 1.25 } else { 2.0 });
                    for line in &top {
                        if let [(x, y)] = line[..] { c.circle(x, y, 3.0, color) } else { c.stroke(&along(line), round.clone(), color) }
                    }
                }
            }));
        }).fill();
        plot.children([scale, marks]);
        hover(plot, plan, shape, data, off, names.clone(), values.clone(), move |s, i| now.with(|m| m.to.get(s).and_then(|v| v.get(i)).map(|v| v[1])));

        // For everyone who cannot see it: what it is about, and the numbers that matter.
        let v = values.clone();
        plot.role(Role::Image).label(move || data.with(|d| d.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")));
        plot.value(move || data.with(|d| d.iter().filter_map(|s| {
            let real = || s.values.iter().copied().filter(|v| v.is_finite());
            Some(format!("{}: {} \u{2013} {}, {}", s.name, v(real().reduce(f64::min)?), v(real().reduce(f64::max)?), v(real().next_back()?)))
        }).collect::<Vec<_>>().join("; ")));
        let el = fit(col(), |t| Room { gap: t.size.gap + 2.0, ..Default::default() }).labelled_by(plot);
        el.child_if(move || data.with(|d| d.len() > 1), move || legend(data, off, shape)).child(plot)
    }
}

/// The widest a bar gets, however few there are.
const WIDE: f32 = 24.0;

fn bars(c: &mut Painter, t: &Tokens, p: &Plan, m: &Moving, k: f32, d: &[Series], stacked: bool, on: &dyn Fn(usize) -> bool) {
    let shown: Vec<usize> = (0..m.to.len().min(d.len())).filter(|s| on(*s) || k < 1.0).collect();
    let share = p.w / p.n.max(1) as f32;
    let lanes = if stacked { 1 } else { shown.len().max(1) } as f32;
    let gap = if share > 8.0 { 2.0 } else { 0.0 };
    let w = ((share * 0.72 - gap * (lanes - 1.0)) / lanes).clamp(0.5, WIDE);
    let all = w * lanes + gap * (lanes - 1.0);
    let tight = share < 1.0;
    for (lane, &s) in shown.iter().enumerate() {
        let (color, n) = (ink(t, d, s), m.to[s].len());
        let (mut i, x0) = (0, p.x);
        while i < n {
            let at = p.at(i, Shape::Bars);
            let [mut a, mut b] = m.at(s, i, k);
            i += 1;
            // More bars than pixels: the one that reaches farthest stands for its neighbours.
            while tight && i < n && p.at(i, Shape::Bars) < at + 1.0 {
                let [c, d] = m.at(s, i, k);
                (a, b) = if (d - c).abs() > (b - a).abs() || b.is_nan() { (c, d) } else { (a, b) };
                i += 1;
            }
            if b.is_nan() || a == b {
                continue;
            }
            let x = if tight { at.floor() } else { at - all / 2.0 + if stacked { 0.0 } else { lane as f32 * (w + gap) } };
            let (y0, y1) = (p.y + p.h * (1.0 - a.max(b)), p.y + p.h * (1.0 - a.min(b)));
            // Round where the number is, straight where it starts. Those on top of others keep a little distance.
            let r = (w / 2.0).min(4.0).min(y1 - y0);
            let last = !stacked || !shown[lane + 1..].iter().any(|n| m.at(*n, i - 1, k).iter().all(|v| !v.is_nan()) && { let q = m.at(*n, i - 1, k); (q[1] - q[0]) * (b - a) > 0.0 });
            let (up, down) = if !last { (0.0, 0.0) } else if b >= a { (r, 0.0) } else { (0.0, r) };
            let cut = if stacked && !last && y1 - y0 > 4.0 { 2.0 } else { 0.0 };
            let (y0, y1) = if b >= a { (y0 + cut, y1) } else { (y0, y1 - cut) };
            c.shape(x.max(x0), y0, if tight { 1.0 } else { w }, y1 - y0, BoxLook { fill: color.into(), radii: [up, up, down, down], ..Default::default() });
        }
    }
}

fn swatch(color: impl Fn() -> Color + 'static, line: bool) -> El {
    let el = if line { col().size(12.0, 3.0).radius(1.5) } else { col().size(10.0, 10.0).radius(3.0) };
    el.shrink(0.0).bg(color)
}
/// Names and colours. A click hides a series and shows it again; the others keep their colours.
fn legend(data: Signal<Rc<Vec<Series>>>, off: Signal<BTreeSet<usize>>, shape: Shape) -> El {
    row().wrap().gap_xy(4.0, 2.0).role(Role::Toolbar).label(|| theme().names.all).dynamic(move || {
        let names: Vec<String> = data.with(|d| d.iter().map(|s| s.name.clone()).collect());
        names.into_iter().enumerate().map(|(i, name)| {
            let hidden = move || off.with(|o| o.contains(&i));
            let el = row().align(Align::Center).shrink(0.0).role(Role::Toggle).cursor(Cursor::Arrow);
            let now = control(el, |t, _| t.dim);
            fit(el, |_| Room { pad: [6.0, 3.0, 8.0, 3.0], gap: 6.0, ..Default::default() });
            wear(el, move |t| Face { radius: t.radius.small, scale: 1.0, ..t.face(Part::Button(Kind::Quiet), now.get().state) });
            el.checked(move || !hidden()).on_click(move || off.update(|o| if !o.remove(&i) && o.len() + 1 < data.with(|d| d.len()) {
                o.insert(i);
            })).opacity(move || if hidden() { 0.45 } else { 1.0 }).children([swatch(move || data.with(|d| ink(&theme(), d, i)), shape != Shape::Bars), note(name)])
        }).collect()
    })
}

/// A line where the pointer is, a dot on each series, and their numbers next to it. Only moved, so nothing is drawn again.
fn hover(plot: El, plan: Signal<Plan>, shape: Shape, data: Signal<Rc<Vec<Series>>>, off: Signal<BTreeSet<usize>>, names: Tell<usize>, values: Tell<f64>, up: impl Fn(usize, usize) -> Option<f32> + Copy + 'static) {
    let over = signal(None::<usize>);
    let is = memo(move || over.get().filter(|i| *i < plan.with(|p| p.n)));
    let x = move |i: usize| plan.with(|p| p.at(i, shape));
    let seen = move || if is.get().is_some() { 1.0 } else { 0.0 };
    // It appears where the pointer is, and glides from then on.
    let line = col().pin(Some(0.0), Some(0.0), None, None).click_through().layer().opacity(seen);
    effect(move || plan.with(|p| {
        let w = if shape == Shape::Bars { (p.w / p.n.max(1) as f32).max(1.0) } else { 1.0 };
        line.size(w, p.h).radius(if w > 8.0 { 4.0 } else { 0.0 });
        if let Some(i) = is.get() {
            line.offset(((p.at(i, shape) - w / 2.0).round(), p.y));
        }
    }));
    line.bg(move || { let t = theme(); if shape == Shape::Bars { t.ink.a(0.07) } else { t.ink.a(0.28) } });
    plot.child(if shape == Shape::Bars { line.z(-1) } else { line });
    if shape != Shape::Bars {
        plot.child(col().fill().click_through().dynamic(move || (0..data.with(|d| d.len())).map(|s| {
            let dot = col().size(11.0, 11.0).pin(Some(0.0), Some(0.0), None, None).radius(5.5).bg(move || data.with(|d| ink(&theme(), d, s))).border(2.0, || theme().surface).layer();
            let at = move || is.get().filter(|_| off.with(|o| !o.contains(&s))).and_then(|i| Some((i, up(s, i).filter(|v| !v.is_nan())?)));
            effect(move || if let Some((i, v)) = at() {
                dot.offset((x(i) - 5.5, plan.with(|p| p.y + p.h * (1.0 - v)) - 5.5));
            });
            dot.opacity(move || if at().is_some() { 1.0 } else { 0.0 })
        }).collect()));
    }

    // The numbers, on the side where there is room.
    let (nm, vl) = (names.clone(), values.clone());
    let tip = wear(col().role(Role::Tooltip), |t| Face { radius: t.radius.control.min(9.0), ..t.face(Part::Popup, State::default()) }.shadow(t.shadow, 4.0, 14.0));
    fit(tip, |_| Room { pad: [10.0, 7.0, 10.0, 7.0], gap: 3.0, ..Default::default() }).pin(Some(0.0), Some(0.0), None, None).click_through().z(2).layer().semantics(|s| s.hidden = true);
    let last = memo(move || is.get().unwrap_or(0));
    let title = inked(typed(text(move || nm(last.get())).one_line(), |t| t.text.note), |t| t.dim);
    let rows = col().gap(2.0).dynamic(move || {
        let vl = vl.clone();
        data.with(|d| (0..d.len()).filter(|s| off.with(|o| !o.contains(s))).map(|s| {
            let (name, vl) = (d[s].name.clone(), vl.clone());
            let value = text(move || data.with(|d| d.get(s).and_then(|d| d.values.get(last.get()).copied())).filter(|v| v.is_finite()).map_or("\u{2013}".into(), |v| vl(v)));
            let value = inked(typed(value.one_line().tabular(), |t| Words { weight: 640.0, ..t.text.note }), |t| t.ink);
            row().align(Align::Center).gap(7.0).children([swatch(move || data.with(|d| ink(&theme(), d, s)), shape != Shape::Bars), note(name).one_line(), col().grow().min_w(10.0), value])
        }).collect())
    });
    let room = tip.measured();
    effect(move || if let Some(i) = is.get() {
        let (x, w, all) = (x(i), room.get().0, plan.with(|p| p.x + p.w));
        tip.offset((if x + 14.0 + w > all { (x - 14.0 - w).max(0.0) } else { x + 14.0 }, plan.with(|p| p.y) + 2.0));
    });
    plot.child(tip.children([title, rows]).opacity(seen));

    let glide = move |on: bool| for e in [line, tip] {
        e.spring(if on { Spring { response: 0.14, damping: 1.0 } } else { Spring { response: 0.001, damping: 1.0 } });
    };
    glide(false);
    let go = move |i: Option<usize>| if i != over.peek() {
        glide(over.peek().is_some());
        over.set(i);
    };
    plot.on_hover(move |on| if !on { go(None) }).on_focus(move |on| if !on { go(None) });
    plot.on_event(move |e| match e {
        Event::Move(p) => {
            go(plan.with(|q| q.near(p.x, shape)));
            false
        }
        Event::Key(k) if k.mods == Mods::default() => {
            let n = plan.with(|p| p.n);
            let to = match (k.key, over.peek()) {
                (Key::Escape, Some(_)) => None,
                (Key::Home, _) => Some(0),
                (Key::Left | Key::Right, None) | (Key::End, _) => Some(n.max(1) - 1),
                (Key::Left, Some(i)) => Some(i.saturating_sub(1)),
                (Key::Right, Some(i)) => Some((i + 1).min(n.max(1) - 1)),
                _ => return false,
            };
            if k.down {
                go(to);
                if let Some(i) = to {
                    let all = data.with(|d| d.iter().filter_map(|s| Some(format!("{} {}", s.name, values(*s.values.get(i)?)))).collect::<Vec<_>>().join(", "));
                    crate::a11y::announce(format!("{}: {all}", names(i)), Say::Now);
                }
            }
            true
        }
        _ => false,
    });
}

// ---- Small and round ones ----

/// A line without a scale, for a row of a table or next to a number. Give it a size:
/// `sparkline(move || last_week.get()).size(80.0, 24.0).label("Last week")`
#[cfg_attr(feature = "dev", track_caller)]
pub fn sparkline<M>(values: impl Prop<Vec<f64>, M>) -> El {
    let all = signal(Rc::new(vec![]));
    values.bind(move |v| all.update(|a| *a = Rc::new(v)));
    let (now, k) = follow(move || all.with(|v| {
        let real = || v.iter().copied().filter(|v| v.is_finite());
        let (low, high) = real().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        let all = (high - low).max(1e-12);
        Rc::new(vec![v.iter().map(|v| [0.0, if !v.is_finite() { f32::NAN } else if high == low { 0.5 } else { ((v - low) / all) as f32 }]).collect()])
    }));
    let el = canvas(move |c| {
        let (t, k, (w, h)) = (theme(), k.get(), (c.w() - 6.0, c.h() - 6.0));
        now.with(|m| {
            let Some(n) = m.to.first().map(|t| t.len()).filter(|n| *n > 0) else { return };
            let lines = thin(n, |i| 3.0 + w * i as f32 / (n.max(2) - 1) as f32, |i| 3.0 + h * (1.0 - m.at(0, i, k)[1]));
            for l in &lines {
                let area = along(l).line_to(l[l.len() - 1].0, h + 6.0).line_to(l[0].0, h + 6.0).close();
                c.fill(&area, Fill::vertical(t.accent.fill.a(0.22), t.accent.fill.a(0.0)));
                c.stroke(&along(l), 1.5, t.accent.fill);
            }
            if let Some(p) = lines.last().map(|l| l[l.len() - 1]) {
                c.circle(p.0, p.1, 2.5, t.accent.fill);
            }
        });
    });
    el.min_w(24.0).min_h(12.0).role(Role::Image).value(move || all.with(|v| v.iter().rfind(|v| v.is_finite()).map_or(String::new(), |v| short(*v))))
}

/// Shares of a whole as a ring, with the sum in the middle and the names beside it: `donut_chart(move || vec![("Rent".to_string(), 1200.0), ..], |v| format!("{v:.0} €"))`.
/// For a handful of parts; from the ninth on they are grey.
#[cfg_attr(feature = "dev", track_caller)]
pub fn donut_chart<M>(parts: impl Prop<Vec<(String, f64)>, M>, values: impl Fn(f64) -> String + 'static) -> El {
    let (all, values) = (signal(Rc::new(vec![])), Rc::new(values));
    parts.bind(move |p: Vec<(String, f64)>| all.update(|a| *a = Rc::new(p)));
    let size = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let sum = memo(move || all.with(|a| a.iter().map(|p| size(p.1)).sum::<f64>()));
    let (now, k) = follow(move || {
        let (mut at, sum) = (0.0, sum.get().max(1e-12));
        all.with(|a| Rc::new(a.iter().map(|p| {
            let from = at;
            at += size(p.1) / sum;
            vec![[from as f32, at as f32]]
        }).collect()))
    });
    let over = signal(None::<usize>);
    let color = |t: &Tokens, i: usize| t.series.get(i).copied().unwrap_or(t.dim.a(0.5));
    let ring = canvas(move |c| {
        let (t, k, over) = (theme(), k.get(), over.get());
        let (r, wide) = (c.w().min(c.h()) / 2.0 - 3.0, c.w().min(c.h()) * 0.13);
        let mid = (c.w() / 2.0, c.h() / 2.0);
        if sum.get() <= 0.0 {
            c.ring(mid.0, mid.1, r, wide, t.well);
        }
        now.with(|m| for i in 0..m.to.len() {
            let [a, b] = m.at(i, 0, k);
            // The same small distance between all of them, whatever the radius.
            let gap = if m.to.len() > 1 { 2.0 / (r - wide / 2.0) / std::f32::consts::TAU } else { 0.0 };
            if b - a <= gap {
                continue;
            }
            let (from, long) = ((a + gap / 2.0) * 360.0 - 90.0, (b - a - gap) * 360.0);
            let (lift, fade) = if over == Some(i) { (3.0, 1.0) } else { (0.0, if over.is_some() { 0.45 } else { 1.0 }) };
            let ink = color(&t, i);
            c.stroke(&Path::new().arc(mid.0, mid.1, r - wide / 2.0, from, long), Stroke::new(wide + lift).cap(Cap::Butt), ink.a(ink.f()[3] * fade));
        });
    }).fill();
    let (v, v2) = (values.clone(), values.clone());
    let big = move || match over.get() { Some(i) => all.with(|a| a.get(i).map_or(0.0, |p| p.1)), None => sum.get() };
    let middle = col().fill().center().click_through().children([
        inked(typed(text(move || v(big())).one_line().tabular(), |t| Words { size: t.text.title.size * 0.8, ..t.text.title }), |t| t.ink),
        note(move || match over.get() { Some(i) if sum.get() > 0.0 => all.with(|a| a.get(i).map_or(String::new(), |p| format!("{:.0} %", size(p.1) / sum.get() * 100.0))), _ => String::new() }).tabular().visible(move || over.get().is_some()),
    ]);
    let dial = col().size(150.0, 150.0).shrink(0.0).children([ring, middle]);
    dial.on_hover(move |on| if !on { over.set(None) }).on_event(move |e| {
        if let Event::Move(p) = e {
            let (x, y) = (p.x - dial.bounds().w / 2.0, p.y - dial.bounds().h / 2.0);
            let turn = (x.atan2(-y) / std::f32::consts::TAU).rem_euclid(1.0);
            let far = (x * x + y * y).sqrt() / (dial.bounds().w / 2.0);
            over.set(now.with(|m| (0..m.to.len()).find(|i| far > 0.6 && far < 1.05 && (m.to[*i][0][0]..m.to[*i][0][1]).contains(&turn))));
        }
        false
    });
    let list = col().grow().gap(1.0).dynamic(move || all.with(|a| (0..a.len()).map(|i| {
        let (name, v) = (a[i].0.clone(), v2(a[i].1));
        let line = wear(row().align(Align::Center).role(Role::ListItem), move |t| Face::new(if over.get() == Some(i) { t.hover } else { Color::CLEAR }, t.ink, t.radius.small));
        let value = inked(typed(text(v).one_line().tabular(), |t| Words { weight: 600.0, ..t.text.note }), |t| t.ink);
        fit(line, |_| Room { pad: [6.0, 3.0, 6.0, 3.0], gap: 8.0, ..Default::default() }).on_hover(move |on| over.set(on.then_some(i))).children([swatch(move || color(&theme(), i), false), note(name).one_line().grow(), value])
    }).collect())).role(Role::List);
    fit(row().align(Align::Center).role(Role::Group), |t| Room { gap: t.size.space + 4.0, ..Default::default() }).children([dial, list])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_have_round_numbers() {
        assert_eq!(ticks(0.0, 97.0, 300.0), (0.0, 100.0, vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]));
        assert_eq!(ticks(-3.0, 12.0, 150.0), (-5.0, 15.0, vec![-5.0, 0.0, 5.0, 10.0, 15.0]));
        for (a, b) in [(0.0, 0.0), (5.0, 5.0), (f64::INFINITY, f64::NEG_INFINITY), (1e-9, 2e-9), (-1e15, 1e15), (0.1, 0.3)] {
            let (low, high, t) = ticks(a, b, 200.0);
            assert!(low < high && t.len() >= 2 && t.len() < 14 && (!a.is_finite() || low <= a && high >= b), "{a} {b}: {low} {high} {t:?}");
        }
        assert_eq!([0.0, 9999.0, 12_345.0, 1_234_567.0, 0.25, 1.5, -40_000.0, 3e9].map(short), ["0", "9999", "12.3K", "1.2M", "0.25", "1.5", "-40K", "3B"]);
    }

    #[test]
    fn many_points_become_few_and_keep_their_peaks() {
        let v: Vec<f32> = (0..100_000).map(|i| if i == 54_321 { 500.0 } else { (i as f32 / 900.0).sin() * 50.0 }).collect();
        let lines = thin(v.len(), |i| i as f32 / v.len() as f32 * 600.0, |i| v[i]);
        let max = lines[0].iter().map(|p| p.1).fold(0.0, f32::max);
        assert!(lines.len() == 1 && lines[0].len() < 2500 && max == 500.0, "{} {max}", lines[0].len());
        assert!(lines[0].windows(2).all(|w| w[1].0 >= w[0].0));
        // Few stay as they are, and what is missing leaves a gap.
        let v = [1.0, 2.0, f32::NAN, f32::NAN, 5.0];
        assert_eq!(thin(5, |i| i as f32 * 50.0, |i| v[i]), [vec![(0.0, 1.0), (50.0, 2.0)], vec![(200.0, 5.0)]]);
    }

    #[test]
    fn curves_stay_between_their_points() {
        let p = [(0.0, 0.0), (10.0, 0.0), (20.0, 50.0), (30.0, 49.0), (40.0, 80.0)];
        let b = along(&p).bounds();
        assert!(b.y >= -0.01 && b.y + b.h <= 80.01, "{b:?}");
    }
}
