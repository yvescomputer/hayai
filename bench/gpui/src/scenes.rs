//! The screens of examples/bench_scenes.rs in GPUI. Where GPUI's docs offer two ways, both are here
//! and the comparison counts the faster one: `dash5` renders everything from one view, `dash5c` makes
//! every cell a view of its own that is `cached` until it is notified.
use crate::apps::{Chat, Graph, Page, Table};
use gpui::{prelude::FluentBuilder as _, *};
use std::time::Instant;

const INK: u32 = 0xF3F4F6;

fn share() -> usize { std::env::var("SHARE").ok().and_then(|s| s.parse().ok()).unwrap_or(20) }
fn heat(v: u32) -> Rgba { let k = v % 1000; rgb(0x16202C + (k / 8 << 16) + (k / 12 << 8)) }
fn next(v: u32) -> u32 { (v * 31 + 7) % 1000 }

fn cell(v: u32, w: f32, h: f32) -> Div {
    div().w(px(w)).h(px(h)).flex_none().flex().items_center().justify_center().rounded(px(3.)).bg(heat(v)).child(SharedString::from(v.to_string()))
}

pub struct Dash { cols: usize, w: f32, h: f32, font: f32, v: Vec<u32>, frame: usize }
impl Dash {
    pub fn new(cols: usize, rows: usize, font: f32) -> Self {
        Dash { cols, w: 2560. / cols as f32 - 1., h: 1440. / rows as f32 - 1., font, v: (0..cols * rows).map(|i| i as u32 * 7919 % 1000).collect(), frame: 0 }
    }
}
fn grid(font: f32) -> Div { div().size_full().bg(rgb(0x0D0E11)).flex().flex_col().gap(px(1.)).font_family("Inter Variable").font_weight(FontWeight(500.)).text_size(px(font)).text_color(rgb(INK)) }
impl Render for Dash {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.frame += 1;
        let step = (100 / share().clamp(1, 100)).max(1);
        for v in self.v.iter_mut().skip(self.frame % step).step_by(step) { *v = next(*v) }
        grid(self.font).children(self.v.chunks(self.cols).map(|l| div().h(px(self.h)).flex_none().flex().gap(px(1.)).children(l.iter().map(|v| cell(*v, self.w, self.h)))))
    }
}

struct Cell { v: u32, w: f32, h: f32 }
impl Render for Cell { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { cell(self.v, self.w, self.h) } }
pub struct Cells { cols: usize, w: f32, h: f32, font: f32, v: Vec<Entity<Cell>>, frame: usize }
impl Cells {
    pub fn new(cols: usize, rows: usize, font: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (w, h) = (2560. / cols as f32 - 1., 1440. / rows as f32 - 1.);
        let v = (0..cols * rows).map(|i| cx.new(|_| Cell { v: i as u32 * 7919 % 1000, w, h })).collect();
        Self::tick(window, cx);
        Cells { cols, w, h, font, v, frame: 0 }
    }
    fn tick(window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, |this, window, cx| {
            this.frame += 1;
            let step = (100 / share().clamp(1, 100)).max(1);
            for v in this.v.iter().skip(this.frame % step).step_by(step) { v.update(cx, |c, cx| { c.v = next(c.v); cx.notify() }) }
            Self::tick(window, cx);
        });
    }
}
impl Render for Cells {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let style = StyleRefinement::default().w(px(self.w)).h(px(self.h)).flex_none();
        grid(self.font).children(self.v.chunks(self.cols).map(|l| div().h(px(self.h)).flex_none().flex().gap(px(1.)).children(l.iter().map(|v| v.clone().cached(style.clone())))))
    }
}

pub struct Open(pub bool);
impl Render for Open {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x0D0E11)).p(px(10.)).flex().flex_col().gap(px(10.)).font_family("Inter Variable").text_size(px(14.)).text_color(rgb(INK))
            .child(div().id("open").w(px(200.)).h(px(40.)).flex_none().flex().items_center().justify_center().rounded(px(10.)).bg(rgb(0xE9546B)).child("Open and close")
                .on_click(cx.listener(|this, _, _, cx| { this.0 = !this.0; cx.notify() })))
            .when(self.0, |d| d.child(div().flex().flex_col().gap(px(2.)).children((0..50u32).map(|r| div().flex().gap(px(2.)).children((0..50u32).map(move |c| {
                let i = r * 50 + c;
                div().w(px(48.)).h(px(25.)).flex_none().rounded(px(4.)).px(px(3.)).py(px(2.)).flex().flex_col().bg(heat(i * 37))
                    .child(div().text_size(px(7.)).font_weight(FontWeight(600.)).whitespace_nowrap().child(format!("Item {i}")))
                    .child(div().text_size(px(6.)).text_color(rgb(0xB9BDC7)).whitespace_nowrap().child(format!("${}.{:02}", i * 7 % 900, i % 100)))
                    .child(div().w(px(20.)).h(px(2.)).flex_none().rounded(px(1.)).bg(rgb(0x5BD6A2)))
            }))))))
    }
}

/// GPUI has no springs, so they are computed here, as its docs suggest: state plus `request_animation_frame`.
pub struct Springs { at: Vec<[f32; 4]>, round: u32, last: Instant, since: f32 }
impl Springs { pub fn new() -> Self { Springs { at: vec![[0.; 4]; 200], round: 0, last: Instant::now(), since: 0. } } }
fn step(x: &mut f32, v: &mut f32, target: f32, dt: f32) {
    let (w, z) = (std::f32::consts::TAU / 0.38, 0.62f32);
    let (d, e, wd) = (*x - target, (-z * w * dt).exp(), w * (1. - z * z).sqrt());
    let (s, c) = (wd * dt).sin_cos();
    let b = (*v + z * w * d) / wd;
    let nd = e * (d * c + b * s);
    *v = e * (wd * (b * c - d * s)) - z * w * nd;
    *x = target + nd;
}
impl Render for Springs {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        self.since += dt;
        if self.since > 0.35 { self.since = 0.; self.round += 1 }
        let round = self.round;
        div().size_full().relative().bg(rgb(0x0D0E11)).font_family("Inter Variable").text_size(px(18.)).font_weight(FontWeight(650.)).text_color(rgb(INK))
            .children(self.at.iter_mut().enumerate().map(|(i, [x, vx, y, vy])| {
                let i = i as u32;
                let h = (i * 7919 + round).wrapping_mul(2654435761) >> 8;
                step(x, vx, (h % 2400) as f32, dt);
                step(y, vy, (h / 2400 % 1300) as f32, dt);
                div().absolute().left(px(*x)).top(px(*y)).w(px(90.)).h(px(60.)).rounded(px(16.)).flex().items_center().justify_center()
                    .bg(linear_gradient(135., linear_color_stop(rgb(0xFF8A6B), 0.), linear_color_stop(rgb(0x4C6FE8 + i * 200), 1.)))
                    .shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false }])
                    .child(i.to_string())
            }).collect::<Vec<_>>())
    }
}

/// Cards with pictures, gradients and shadows in a `uniform_list`, GPUI's fastest list.
pub struct Rich([std::sync::Arc<Image>; 2]);
impl Rich {
    pub fn new() -> Self {
        let i = |f, b: &[u8]| std::sync::Arc::new(Image::from_bytes(f, b.to_vec()));
        Rich([i(ImageFormat::Jpeg, include_bytes!("../../../examples/media/dusk.jpg")), i(ImageFormat::Webp, include_bytes!("../../../examples/media/lake.webp"))])
    }
}
fn shade(c: Hsla, y: f32, blur: f32) -> Vec<BoxShadow> { vec![BoxShadow { color: c, offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(0.), inset: false }] }
fn alpha(c: u32, a: u32) -> Rgba { rgba(c << 8 | a) }
impl Render for Rich {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const TAGS: [(&str, u32); 4] = [("Mountains", 0x5BD6A2), ("Evening", 0xF2B661), ("Long read", 0x7DB8FF), ("New", 0xF27A7A)];
        let tag = |(name, c): (&'static str, u32)| div().px(px(10.)).py(px(3.)).rounded(px(11.)).bg(alpha(c, 0x24)).text_size(px(12.)).font_weight(FontWeight(560.)).text_color(rgb(c)).child(name);
        div().size_full().bg(rgb(0x0D0E11)).font_family("Inter Variable").text_size(px(14.)).text_color(rgb(INK))
            .child(uniform_list("rich", 10_000, cx.processor(move |this, range: std::ops::Range<usize>, _, _| range.map(|i| {
                div().id(i).w_full().h(px(148.)).px(px(24.)).child(div().w_full().h(px(132.)).p(px(12.)).rounded(px(18.)).flex().items_center().gap(px(18.))
                    .shadow(shade(hsla(0., 0., 0., 0.45), 8., 24.)).bg(linear_gradient(180., linear_color_stop(rgb(0x20232B), 0.), linear_color_stop(rgb(0x17191F), 1.)))
                    .child(img(this.0[i % 2].clone()).w(px(176.)).h(px(108.)).flex_none().rounded(px(12.)).object_fit(ObjectFit::Cover))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(8.))
                        .child(div().text_size(px(17.)).font_weight(FontWeight(650.)).truncate().child(format!("Story {} from the lake", i + 1)))
                        .child(div().text_color(rgb(0x9AA0AC)).truncate().child("Light over the water, a cold wind from the hills, and nobody there but us and two very patient herons."))
                        .child(div().flex().gap(px(8.)).child(tag(TAGS[i % 4])).child(tag(TAGS[(i + 1) % 4])).child(tag(TAGS[(i + 2) % 4]))))
                    .child(div().w(px(108.)).h(px(38.)).flex_none().rounded(px(12.)).flex().items_center().justify_center().font_weight(FontWeight(620.))
                        .shadow(shade(alpha(0xE9546B, 0x59).into(), 6., 16.)).bg(linear_gradient(180., linear_color_stop(rgb(0xFF8F6E), 0.), linear_color_stop(rgb(0xE9546B), 1.))).child("Read")))
            }).collect::<Vec<_>>())).size_full().py(px(24.)))
    }
}

/// 50,000 lines in a `uniform_list`; a key changes one of them.
pub struct Type { lines: Vec<SharedString>, focus: FocusHandle }
impl Type {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Type { lines: (0..50_000).map(|i| format!("{i} The quick brown fox jumps over the lazy dog while nobody is looking at it.").into()).collect(), focus }
    }
}
impl Render for Type {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x0D0E11)).font_family("Inter Variable").text_size(px(14.)).line_height(px(24.)).text_color(rgb(INK))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if let Some(c) = &e.keystroke.key_char {
                    let mut l = this.lines[18].to_string();
                    l.insert_str(10, c);
                    this.lines[18] = l.into();
                    cx.notify();
                }
            }))
            .child(uniform_list("lines", self.lines.len(), cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                range.map(|i| div().h(px(24.)).w_full().whitespace_nowrap().child(this.lines[i].clone())).collect::<Vec<_>>()
            })).size_full())
    }
}

pub fn open(scene: &str, opts: WindowOptions, cx: &mut App) {
    let s = scene.to_string();
    match scene {
        "dash5" => cx.open_window(opts, |_, cx| cx.new(|_| Dash::new(100, 50, 9.))).detach_and_log_err(cx),
        "dash20" => cx.open_window(opts, |_, cx| cx.new(|_| Dash::new(200, 100, 6.))).detach_and_log_err(cx),
        "dash5c" => cx.open_window(opts, |w, cx| cx.new(|cx| Cells::new(100, 50, 9., w, cx))).detach_and_log_err(cx),
        "dash20c" => cx.open_window(opts, |w, cx| cx.new(|cx| Cells::new(200, 100, 6., w, cx))).detach_and_log_err(cx),
        "open" => cx.open_window(opts, |_, cx| cx.new(|_| Open(false))).detach_and_log_err(cx),
        "springs" => cx.open_window(opts, |_, cx| cx.new(|_| Springs::new())).detach_and_log_err(cx),
        "rich" => cx.open_window(opts, |_, cx| cx.new(|_| Rich::new())).detach_and_log_err(cx),
        "type" => cx.open_window(opts, |w, cx| cx.new(|cx| Type::new(w, cx))).detach_and_log_err(cx),
        "chat" => cx.open_window(opts, |_, cx| cx.new(Chat::new)).detach_and_log_err(cx),
        "table" => cx.open_window(opts, |_, cx| cx.new(|_| Table::new())).detach_and_log_err(cx),
        "graph" => cx.open_window(opts, |_, cx| cx.new(|_| Graph(Instant::now()))).detach_and_log_err(cx),
        "page" => cx.open_window(opts, |_, cx| cx.new(|_| Page::new())).detach_and_log_err(cx),
        _ => panic!("no scene {s}"),
    }
}
