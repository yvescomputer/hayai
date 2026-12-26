//! The screens of examples/scenes/apps.rs in GPUI.
use gpui::{prelude::FluentBuilder as _, *};
use std::{ops::Range, rc::Rc, time::Instant};

const INK: u32 = 0xF3F4F6;
const QUIET: u32 = 0x9AA0AC;

fn prose() -> Vec<&'static str> {
    include_str!("../../prose.js").lines().filter_map(|l| l.strip_prefix('"')?.strip_suffix("\",")).collect()
}
fn page_of(size: f32, line: f32) -> Div {
    div().size_full().bg(rgb(0x0D0E11)).font_family("Inter Variable").text_size(px(size)).line_height(px(line)).text_color(rgb(INK))
}

// ---- Chat. GPUI has no Markdown, so here is the least that shows these messages, parsed once per change. ----

enum Block { Words(SharedString, Vec<(Range<usize>, HighlightStyle)>), Head(SharedString), Items(Vec<Block>), Code(SharedString) }

fn words(s: &str) -> Block {
    let (mut out, mut runs, mut rest) = (String::new(), vec![], s);
    while let Some(i) = rest.find(['*', '`', '[']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let from = out.len();
        let (open, close, style) = if rest.starts_with("**") { (2, "**", HighlightStyle { font_weight: Some(FontWeight(700.)), ..Default::default() }) }
            else if rest.starts_with('*') { (1, "*", HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() }) }
            else if rest.starts_with('`') { (1, "`", HighlightStyle { background_color: Some(rgba(0x80808029).into()), ..Default::default() }) }
            else { (1, "]", HighlightStyle { color: Some(rgb(0x5BA0FF).into()), ..Default::default() }) };
        let Some(end) = rest[open..].find(close) else { out.push_str(&rest[..open]); rest = &rest[open..]; continue };
        out.push_str(&rest[open..open + end]);
        rest = &rest[open + end + close.len()..];
        if close == "]" { if let Some(e) = rest.find(')') { rest = &rest[e + 1..] } }
        runs.push((from..out.len(), style));
    }
    out.push_str(rest);
    Block::Words(out.into(), runs)
}
fn parse(s: &str) -> Vec<Block> {
    s.split("\n\n").filter(|b| !b.is_empty()).map(|b| {
        if let Some(h) = b.strip_prefix("## ") { Block::Head(h.to_string().into()) }
        else if b.starts_with("- ") { Block::Items(b.lines().map(|l| words(l.trim_start_matches("- "))).collect()) }
        else if b.starts_with("```") { Block::Code(b.trim_matches('`').trim().to_string().into()) }
        else { words(b) }
    }).collect()
}
fn show(b: &Block) -> AnyElement {
    match b {
        Block::Words(s, runs) => StyledText::new(s.clone()).with_highlights(runs.iter().cloned()).into_any_element(),
        Block::Head(s) => div().text_size(px(21.)).line_height(px(27.)).font_weight(FontWeight(650.)).child(s.clone()).into_any_element(),
        Block::Code(s) => div().px(px(14.)).py(px(10.)).rounded(px(8.)).bg(rgba(0x80808029)).font_family("JetBrains Mono").text_size(px(13.5)).line_height(px(20.)).child(s.clone()).into_any_element(),
        Block::Items(all) => div().flex().flex_col().gap(px(5.)).children(all.iter().map(|b| div().flex().gap(px(8.)).child(div().w(px(12.)).flex_none().child("\u{2022}")).child(div().flex_1().min_w_0().child(show(b))))).into_any_element(),
    }
}
fn answer(prose: &[&str], i: usize) -> String {
    let s = |k: usize| prose[(i * 5 + k * 7) % prose.len()];
    match i / 2 % 3 {
        0 => format!("{} {}\n\n- {}\n- {}\n- {}\n\nMore in [the guide](https://example.com).", s(0), s(1), s(2), s(3), s(4)),
        1 => format!("## Part {i}\n\n{} {} {}\n\n```\nfn part_{i}(x: u32) -> u32 {{\n    x.wrapping_mul(31) + {i}\n}}\n```\n\n{}", s(0), s(1), s(2), s(3)),
        _ => format!("{} {} {} {} {}", s(0), s(1), s(2), s(3), s(4)),
    }
}

const N: usize = 10_000;
pub struct Chat { list: ListState, prose: Vec<&'static str>, said: String, blocks: Vec<Option<Rc<Vec<Block>>>>, words: Vec<String>, start: Instant, n: usize }
impl Chat {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let prose = prose();
        let words: Vec<String> = (0..40).flat_map(|i| {
            let all: Vec<&str> = (0..4).flat_map(|k| prose[(i * 5 + k * 7) % prose.len()].split(' ')).take(60).collect();
            let n = all.len();
            all.into_iter().enumerate().map(move |(k, w)| format!("{w}{}", if k + 1 == n { "\n\n" } else { " " })).collect::<Vec<_>>()
        }).collect();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(5)).await;
            if this.update(cx, |this, cx| this.arrive(cx)).is_err() { return }
        }).detach();
        Chat { list: ListState::new(N, ListAlignment::Bottom, px(200.)), prose, said: String::new(), blocks: (0..N).map(|_| None).collect(), words, start: Instant::now(), n: 0 }
    }
    fn arrive(&mut self, cx: &mut Context<Self>) {
        let due = (self.start.elapsed().as_secs_f32() * 200.) as usize;
        if due == self.n { return }
        for k in self.n..due {
            if k % self.words.len() == 0 { self.said.clear() }
            self.said.push_str(&self.words[k % self.words.len()]);
        }
        self.n = due;
        self.blocks[N - 1] = Some(Rc::new(parse(&self.said)));
        self.list.splice(N - 1..N, 1);
        cx.notify();
    }
}
impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        page_of(15., 23.25).child(list(self.list.clone(), cx.processor(|this, i: usize, _, _| {
            let line = div().w_full().flex().justify_center().px(px(24.)).py(px(12.));
            if i % 2 == 0 {
                return line.child(div().w(px(760.)).flex().justify_end().child(div().rounded(px(18.)).px(px(16.)).py(px(10.)).bg(rgb(0x22252D)).child(format!("Can you explain how part {i} works, and what I should look at first?")))).into_any_element();
            }
            let prose = &this.prose;
            let blocks = this.blocks[i].get_or_insert_with(|| Rc::new(parse(&answer(prose, i)))).clone();
            line.child(div().w(px(760.)).flex().flex_col().gap(px(11.25)).children(blocks.iter().map(show))).into_any_element()
        })).size_full())
    }
}

// ---- Table ----

struct Rows { price: Vec<u32>, was: Vec<u32>, order: Vec<u32>, rnd: u32 }
impl Rows {
    const N: usize = 1_000_000;
    fn random(&mut self) -> u32 {
        self.rnd = self.rnd.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rnd >> 8
    }
    fn tick(&mut self) {
        for k in 0..100 {
            let at = (self.random() % if k % 10 > 0 { 100 } else { Self::N as u32 }) as usize;
            let (id, by) = (self.order[at], self.random() % 81);
            let new = (self.price[id as usize] + by).saturating_sub(40).clamp(1000, 2_000_000);
            (self.was[id as usize], self.price[id as usize]) = (self.price[id as usize], new);
            let (price, key) = (&self.price, (u32::MAX - new, id));
            let less = |o: &u32| (u32::MAX - price[*o as usize], *o) < key;
            let (above, below) = (self.order[..at].partition_point(less), self.order[at + 1..].partition_point(less));
            if above < at { self.order[above..=at].rotate_right(1) } else { self.order[at..=at + below].rotate_left(1) }
        }
    }
}
const NAMES: [&str; 8] = ["Alder Works", "Borealis", "Cobalt Labs", "Dune & Sons", "Ember Systems", "Fjord Marine", "Granite Rail", "Harbor Foods"];
pub struct Table(Rows);
impl Table {
    pub fn new() -> Self {
        let price: Vec<u32> = (0..Rows::N as u32).map(|i| 2_000_000 - i).collect();
        Table(Rows { was: price.clone(), price, order: (0..Rows::N as u32).collect(), rnd: 1 })
    }
}
/// Width (0 takes the rest), at the right, title.
const COLUMNS: [(f32, bool, &str); 7] = [(110., true, "Rank"), (130., false, "Symbol"), (0., false, "Company"), (140., true, "Price"), (140., true, "Change"), (160., true, "Volume"), (120., false, "Market")];
fn table_cell(c: usize, color: u32, s: impl Into<SharedString>) -> Div {
    let (w, right, _) = COLUMNS[c];
    div().px(px(14.)).overflow_hidden().whitespace_nowrap().text_color(rgb(color)).when(w > 0., |d| d.w(px(w)).flex_none()).when(w == 0., |d| d.flex_1().min_w_0()).when(right, |d| d.flex().justify_end()).child(s.into())
}
impl Render for Table {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.0.tick();
        let head = div().h(px(38.)).flex_none().flex().items_center().bg(rgb(0x16181D)).children(COLUMNS.iter().enumerate().map(|(c, k)| table_cell(c, QUIET, k.2)));
        page_of(13., 18.).font_weight(FontWeight(450.)).flex().flex_col().child(head).child(uniform_list("rows", Rows::N, cx.processor(|this, range: Range<usize>, _, _| range.map(|i| {
            let r = &this.0;
            let id = r.order[i] as usize;
            let (was, now) = (r.was[id], r.price[id]);
            let hot = if now < was { 0xF27A7A } else { 0x5BD6A2 };
            div().w_full().h(px(28.)).flex().items_center().border_b_1().border_color(rgba(0xFFFFFF0D))
                .child(table_cell(0, QUIET, (i + 1).to_string()))
                .child(table_cell(1, INK, format!("{}{id}", NAMES[id % 8][..3].to_uppercase())))
                .child(table_cell(2, INK, format!("{} {}", NAMES[id % 8], id / 8)))
                .child(table_cell(3, hot, format!("{}.{:02}", now / 100, now % 100)))
                .child(table_cell(4, hot, format!("{:+.2}", (now as f32 - was as f32) / 100.)))
                .child(table_cell(5, QUIET, (id * 7919 % 9_999_991).to_string()))
                .child(table_cell(6, QUIET, ["Zurich", "Tokyo", "Oslo", "Lisbon"][id % 4]))
        }).collect::<Vec<_>>())).flex_1())
    }
}

// ---- Graph. There are no transforms for elements, so each frame makes the ones in view, at their place and size. ----

const COLS: usize = 100;
fn place(i: usize) -> (f32, f32) {
    let h = (i as u32).wrapping_mul(2654435761) >> 16;
    ((i % COLS) as f32 * 230. + (h % 50) as f32, (i / COLS) as f32 * 130. + (h / 50 % 50) as f32)
}
fn camera(t: f32) -> (f32, f32, f32) {
    (11500. + 8000. * (t * 0.31).sin(), 3250. + 1100. * (t * 0.47).sin(), 0.65 + 0.35 * (t * 0.8).cos())
}
pub struct Graph(pub Instant);
impl Render for Graph {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        let ((cx, cy, k), size) = (camera(self.0.elapsed().as_secs_f32()), window.viewport_size());
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        let at = |x: f32, y: f32| ((x - cx) * k + w / 2., (y - cy) * k + h / 2.);
        let seen = |x: f32, y: f32, ww: f32, hh: f32| { let (x, y) = at(x, y); x < w && y < h && x + ww * k > 0. && y + hh * k > 0. };
        let wire = move |x: f32, y: f32, ww: f32, hh: f32| seen(x, y, ww, hh).then(|| {
            let (x, y) = at(x, y);
            div().absolute().left(px(x)).top(px(y)).w(px(ww.max(2.) * k)).h(px(hh.max(2.) * k)).bg(rgb(0x3A3F4B))
        });
        let wires = (0..5000 - COLS).flat_map(move |i| {
            let ((ax, ay), (bx, by)) = (place(i), place(i + COLS));
            let (ax, ay, by) = (ax + 160., ay + 28., by + 28.);
            let mid = ax.max(bx + 160.) + 14.;
            [wire(ax, ay, mid - ax, 2.), wire(mid, ay, 2., by - ay), wire(bx + 160., by, mid - bx - 160. + 2., 2.)]
        }).flatten();
        let nodes = (0..5000).filter(move |i| { let (x, y) = place(*i); seen(x, y, 160., 56.) }).map(move |i| {
            let (x, y) = place(i);
            let (x, y) = at(x, y);
            div().absolute().left(px(x)).top(px(y)).w(px(160. * k)).h(px(56. * k)).rounded(px(12. * k)).px(px(12. * k)).flex().items_center().gap(px(10. * k)).bg(rgb(0x1B1E25)).border(px(k)).border_color(rgb(0x343945))
                .child(div().size(px(28. * k)).flex_none().rounded(px(8. * k)).bg(rgb([0x5BD6A2, 0xF2B661, 0x7DB8FF, 0xF27A7A][i % 4])))
                .child(div().flex().flex_col()
                    .child(div().text_size(px(13. * k)).line_height(px(18. * k)).font_weight(FontWeight(620.)).whitespace_nowrap().child(format!("Node {i}")))
                    .child(div().text_size(px(11. * k)).line_height(px(15. * k)).text_color(rgb(QUIET)).whitespace_nowrap().child(format!("{} events", i * 7919 % 1000))))
        });
        page_of(13., 18.).relative().overflow_hidden().children(wires).children(nodes)
    }
}

// ---- Page ----

pub struct Page { list: ListState, texts: Rc<Vec<SharedString>> }
impl Page {
    pub fn new() -> Self {
        let prose = prose();
        let texts = (0..4000usize).map(|i| if i % 8 == 0 { format!("Chapter {}", i / 8 + 1) } else {
            (0..4 + i % 4).map(|k| prose[(i * 5 + k * 7) % prose.len()].replace(['*', '`'], "")).collect::<Vec<_>>().join(" ")
        }.into()).collect();
        Page { list: ListState::new(4000, ListAlignment::Top, px(400.)), texts: Rc::new(texts) }
    }
}
impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let texts = self.texts.clone();
        page_of(17., 28.).text_color(rgb(0xD5D8DE)).child(list(self.list.clone(), move |i, _, _| {
            let line = div().w_full().flex().justify_center().px(px(24.));
            let body = div().w(px(760.)).child(texts[i].clone());
            if i % 8 == 0 { line.py(px(18.)).child(body.text_size(px(28.)).line_height(px(39.)).font_weight(FontWeight(700.)).text_color(rgb(INK))) } else { line.py(px(9.)).child(body) }.into_any_element()
        }).size_full())
    }
}
