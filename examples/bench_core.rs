//! What the core costs without a window or GPU: per operation, with instructions and allocations.
//! usage: bench_core [filter]       GUARD=1: fails when something costs more than `LIMITS` allow
//!                                  LOOP=<name>: repeats one step 100 times as often, for a profile of it
use hayai::{headless::Headless, *};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Counting = Counting;

/// Nanoseconds this thread has worked, or outside of Linux simply how many have passed.
#[cfg(not(target_os = "linux"))]
fn cpu() -> f64 {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_nanos() as f64
}
#[cfg(target_os = "linux")]
fn cpu() -> f64 {
    let mut t = std::mem::MaybeUninit::<[i64; 2]>::uninit();
    unsafe extern "C" { fn clock_gettime(c: i32, t: *mut [i64; 2]) -> i32; }
    let [s, n] = unsafe { clock_gettime(3, t.as_mut_ptr()); t.assume_init() };
    s as f64 * 1e9 + n as f64
}

/// Instructions this thread has executed: the same on a busy machine as on a quiet one. 0 where the
/// kernel does not say.
fn instructions() -> u64 {
    #[cfg(target_os = "linux")]
    {
        thread_local!(static COUNTER: i32 = {
            // perf_event_attr: hardware event 1 (instructions), user space only.
            let mut attr = [0u64; 16];
            attr[0] = 128u64 << 32;
            attr[1] = 1;
            attr[5] = 1 << 5 | 1 << 6;
            unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) as i32 }
        });
        let mut v = 0u64;
        let n = COUNTER.with(|fd| unsafe { libc::read(*fd, (&raw mut v).cast(), 8) });
        return if n == 8 { v } else { 0 };
    }
    #[allow(unreachable_code)]
    0
}

/// The most each step may cost per operation: instructions and allocations, of a build with
/// `--profile fast`. Instructions repeat to within a percent, so these leave about 15% of room. Raise one only
/// if what is gained is worth it, and say so in the commit.
const LIMITS: &[(&str, f64, f64)] = &[
    ("signals: get", 55.0, 0.1),
    ("signals: create signal+effect", 630.0, 0.1),
    ("signals: drop scope of 90k pairs", 250.0, 0.1),
    ("signals: 20k readers of one", 390.0, 0.1),
    ("signals: drop those", 140.0, 0.1),
    ("tree 10k: create", 5100.0, 6.8),
    ("tree 10k: first layout+paint", 7600.0, 2.0),
    ("tree 10k: apply", 84.0, 0.1),
    ("tree 10k: frame", 520.0, 0.0),
    ("tree 10k: 20% change", 7950.0, 1.1),
    ("tree 10k: one changes", 13000.0, 11.0),
    ("tree 10k: resize", 310.0, 0.1),
    ("tree 10k: drop", 1600.0, 0.1),
    ("tree 100k: create", 5100.0, 6.8),
    ("tree 100k: first layout+paint", 5900.0, 0.3),
    ("tree 100k: apply", 83.0, 0.1),
    ("tree 100k: frame", 520.0, 0.0),
    ("tree 100k: 20% change", 7950.0, 1.1),
    ("tree 100k: one changes", 13000.0, 11.0),
    ("tree 100k: resize", 290.0, 0.1),
    ("tree 100k: drop", 1600.0, 0.1),
    ("view 10k: open again", 4750.0, 1.45),
    ("view 10k: close", 230.0, 0.1),
    ("list: frame while scrolling", 34000.0, 5.5),
    ("list: 10 rows further", 215000.0, 88.0),
    ("springs: change 200 targets", 2750.0, 1.2),
    ("springs: frame of 200 moving", 305000.0, 0.0),
    ("list: long rows, opened at the end", 4000000.0, 3500.0),
    ("list: first picture of its end", 1460000.0, 1300.0),
    ("layers: frame of 5,000 layers", 250000.0, 0.0),
    ("markdown: a word more", 490000.0, 68.0),
    ("table: 250 live texts", 9700.0, 2.3),
    ("theme: 10k elements read a signal", 1800.0, 0.1),
    ("edit: letters in a short field", 200000.0, 72.0),
    ("edit: open 1,000,000 lines", 16000000.0, 21500.0),
    ("edit: letters in line 500,000, plain", 445000.0, 115.0),
    ("edit: letters in line 500,000, wrapped", 430000.0, 105.0),
    ("edit: letters in line 500,000, code", 520000.0, 120.0),
    ("edit: new line there, code", 785000.0, 300.0),
    ("edit: cursor down, plain", 375000.0, 150.0),
    ("edit: 30 lines further, code", 1230000.0, 400.0),
];

static BROKEN: AtomicU64 = AtomicU64::new(0);
fn expect(what: &str, got: f64, most: f64) {
    if std::env::var_os("GUARD").is_some() && got > most {
        println!("TOO MUCH  {what}: {got:.2}, the limit is {most}");
        BROKEN.fetch_add(1, Relaxed);
    }
}

/// Runs `f` `times` times, `ops` operations each, and prints the median per operation.
fn time(name: &str, ops: usize, times: usize, mut f: impl FnMut(usize)) {
    let mut ns = vec![];
    let (mut allocs, mut ins) = (vec![], vec![]);
    // For a profile of just this step.
    let times = if std::env::var("LOOP").is_ok_and(|l| l == name) { times * 100 } else { times };
    for i in 0..times {
        let (a, t, n) = (ALLOCS.load(Relaxed), cpu(), instructions());
        f(i);
        ins.push(instructions() - n);
        ns.push(cpu() - t);
        allocs.push(ALLOCS.load(Relaxed) - a);
    }
    ns.sort_by(f64::total_cmp);
    allocs.sort();
    ins.sort();
    let (m, a, n) = (ns[times / 2], allocs[times / 2], ins[times / 2]);
    let (n, per) = (n as f64 / ops as f64, a as f64 / ops as f64);
    println!("{name:<34} {:>9.1} ns/op {n:>9.0} instr/op {:>9.3} ms {per:>8.2} allocs/op {a:>8} allocs", m / ops as f64, m / 1e6);
    if let Some(l) = LIMITS.iter().find(|l| l.0 == name) {
        expect(&format!("{name}: instructions"), n, l.1);
        expect(&format!("{name}: allocations"), per, l.2);
    }
}

fn heat(v: u32) -> Color {
    rgb(0x1B2A3A + (v % 97) * 0x000201)
}
/// A dashboard of live cells, as in bench_dash.
fn cells(n: usize, wide: usize) -> (El, Vec<Signal<u32>>) {
    let mut all = Vec::with_capacity(n);
    let rows = (0..n / wide).map(|_| {
        row().h(28.0).gap(2.0).children((0..wide).map(|_| {
            let v = signal(all.len() as u32 % 1000);
            all.push(v);
            row().size(24.0, 24.0).center().radius(4.0).bg(move || heat(v.get()))
                .child(text(move || format!("{}", v.get() % 1000)).font(9.0, 500.0).tabular())
        }).collect::<Vec<_>>())
    }).collect::<Vec<_>>();
    (col().children(rows), all)
}

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_default();
    let on = |s: &str| s.contains(&filter);
    if on("signals") {
        let s: Vec<_> = (0..10_000).map(|i| signal(i as u32)).collect();
        time("signals: get", 10_000, 50, |_| { std::hint::black_box(s.iter().map(|s| s.peek() as u64).sum::<u64>()); });
        let (_, sc) = scope(|| time("signals: create signal+effect", 10_000, 9, |_| (0..10_000).for_each(|i| { let s = signal(i); effect(move || { std::hint::black_box(s.get()); }); })));
        time("signals: drop scope of 90k pairs", 90_000, 1, { let mut sc = Some(sc); move |_| drop(sc.take()) });
        let one = signal(0);
        let (_, sc) = scope(|| time("signals: 20k readers of one", 20_000, 1, |_| (0..20_000).for_each(|_| effect(move || { std::hint::black_box(one.get()); }))));
        time("signals: drop those", 20_000, 1, { let mut sc = Some(sc); move |_| drop(sc.take()) });
    }
    for (n, wide) in [(10_000, 100), (100_000, 200)] {
        let k = n / 1000;
        if !on(&format!("tree {k}k")) { continue }
        let mut made = None;
        let mut h = None;
        time(&format!("tree {k}k: create"), n, 1, |_| h = Some(Headless::new(2560.0, 1440.0, 1.5, || { let (e, s) = cells(n, wide); made = Some(s); e })));
        let (mut h, s) = (h.unwrap(), made.unwrap());
        time(&format!("tree {k}k: first layout+paint"), n, 1, |_| _ = h.update());
        time(&format!("tree {k}k: apply"), n, 1, |_| h.apply());
        time(&format!("tree {k}k: frame"), 1, 20, |_| _ = h.frame());
        let part = n / 5;
        time(&format!("tree {k}k: 20% change"), part, 15, |i| { for j in 0..part { s[(j * 5 + i) % n].update(|v| *v = v.wrapping_mul(31).wrapping_add(7)); } h.update(); });
        time(&format!("tree {k}k: one changes"), 1, 51, |i| { s[i * 7].update(|v| *v = v.wrapping_mul(31).wrapping_add(7)); h.update(); });
        h.apply();
        h.frame();
        let sent = |h: &Headless| (h.counts.uploads.get(), h.counts.patches.get(), h.counts.instances.get());
        let was = sent(&h);
        s[7].update(|v| *v += 1);
        h.update();
        h.apply();
        let now = sent(&h);
        println!("    for one change: {} uploads, {} patches, {} instances. The picture takes {} draws", now.0 - was.0, now.1 - was.1, now.2 - was.2, h.counts.draws.get());
        expect("uploads for one change", (now.0 - was.0) as f64, 0.0);
        expect("instances for one change", (now.2 - was.2) as f64, 9.0);
        expect("draws of a table", h.counts.draws.get() as f64, 2.0);
        time(&format!("tree {k}k: resize"), n, 5, |i| { h.resize(2000.0 + i as f32 * 10.0, 1400.0, 1.5); h.update(); });
        time(&format!("tree {k}k: drop"), n, 1, { let mut h = Some(h); move |_| drop(h.take()) });
    }
    if on("view") {
        let on = signal(false);
        let card = |i: usize| col().size(48.0, 25.0).radius(4.0).pad(3.0, 2.0).bg(heat(i as u32)).children([
            text(format!("Item {i}")).font(7.0, 600.0).one_line(), text(format!("${}.{:02}", i * 7 % 900, i % 100)).font(6.0, 400.0).one_line(), col().size(20.0, 2.0).bg(rgb(0x5BD6A2)),
        ]);
        let cards = move || col().gap(2.0).children((0..50).map(|r| row().gap(2.0).children((0..50).map(|c| card(r * 50 + c)))));
        let mut h = Headless::new(2560.0, 1440.0, 1.5, || col().child(col().grow().dynamic(move || if on.get() { vec![cards()] } else { vec![] })));
        h.update(); h.apply(); h.frame();
        let mut step = |name: &str, now: bool, times: usize| time(name, 10_000, times, |_| {
            on.set(now); h.update(); h.apply(); h.frame();
        });
        step("view 10k: open", true, 1);
        for _ in 0..3 { step("view 10k: close", false, 1); step("view 10k: open again", true, 1); }
    }
    if on("list") {
        let mut h = Headless::new(1600.0, 1000.0, 1.5, || list(100_000usize, 64.0, |i| {
            row().h(64.0).pad(12.0, 0.0).gap(12.0).align(Align::Center).radius(14.0).hover_bg(rgb(0xFFFFFF).a(0.05)).children([
                col().size(40.0, 40.0).radius(20.0).center().bg(heat(i as u32)).child(text(format!("{}", i % 100)).font(13.0, 600.0)),
                col().grow().children([text(format!("Person {i}")).font(15.0, 560.0).one_line(), text(format!("Payment number {i}")).font(13.0, 400.0).one_line()]),
                text(format!("${}.{:02}", i * 7 % 9000, i % 100)).tabular(),
            ])
        }).grow());
        for _ in 0..4 { h.update(); h.apply(); h.frame(); }
        h.input(Input::Pointer(Some((800.0, 500.0))));
        // 80 rows a second, as a fast finger does.
        h.input(Input::Finger { dx: 0.0, dy: 300.0 });
        time("list: frame while scrolling", 1, 961, |_| { h.input(Input::Finger { dx: 0.0, dy: 21.0 }); h.frame(); h.update(); h.apply(); });
        time("list: 10 rows further", 10, 41, |_| for _ in 0..30 { h.input(Input::Finger { dx: 0.0, dy: 21.0 }); h.frame(); h.update(); h.apply(); });
        println!("    layers {} draws {}", h.counts.layers.get(), h.counts.draws.get());
    }
    if on("list: long") {
        // Answers of very different length, opened where the last one ends.
        let show = signal(false);
        let part = |i: usize| format!("## Part {i}\n\n{}\n\n- One\n- Two **words**\n\n| a | b |\n|---|---|\n| {i} | `c` |\n\n```\nlet v = {i};\n```\n\n", "Some words that fill a few lines of this answer. ".repeat(3 + i % 5));
        let look = Markdown::new(rgb(0xE8E8EC));
        let mut h = Headless::new(1100.0, 900.0, 1.5, move || col().child(col().grow().dynamic(move || if !show.get() { vec![] } else {
            vec![list(80usize, about(170.0), move |i| col().pad(24.0, 12.0).child(markdown((0..1 + i * 7 % 9).map(part).collect::<String>(), &look))).stick_to_end().grow()]
        })));
        time("list: long rows, opened at the end", 1, 9, |_| for v in [true, false] { show.set(v); h.update(); h.apply(); h.frame(); });
        // Several rows in view: only those are built for the first picture.
        let show = signal(false);
        let mut h = Headless::new(1100.0, 900.0, 1.5, move || col().child(col().grow().dynamic(move || if !show.get() { vec![] } else {
            vec![list(160usize, about(120.0), move |i| col().pad(24.0, 12.0).child(markdown(part(i), &look))).stick_to_end().grow()]
        })));
        time("list: first picture of its end", 1, 9, |_| for v in [true, false] { show.set(v); h.update(); h.apply(); h.frame(); });
    }
    if on("springs") {
        let mut s = vec![];
        let mut h = Headless::new(2560.0, 1440.0, 1.5, || col().children((0..200).map(|_| {
            let v = signal(0.0f32);
            s.push(v);
            col().size(10.0, 10.0).bg(rgb(0xFF0000)).spring(Spring::BOUNCY).offset(move || (v.get(), 0.0))
        }).collect::<Vec<_>>()));
        h.update(); h.apply(); h.frame();
        time("springs: change 200 targets", 200, 21, |i| { for v in &s { v.set(i as f32 * 10.0 + 5.0) } h.update(); h.apply(); });
        time("springs: frame of 200 moving", 1, 201, |_| assert!(h.frame()));
    }
    if on("layers") {
        let mut h = Headless::new(2560.0, 1440.0, 1.5, || col().children((0..50).map(|_| row().children((0..100).map(|_| col().size(20.0, 20.0).bg(rgb(0xFF0000)).layer()).collect::<Vec<_>>())).collect::<Vec<_>>()).child(
            col().size(5.0, 5.0).bg(rgb(0xFFFFFF)).looping(Loop::Spin { period: 1.0 })));
        h.update(); h.apply();
        time("layers: frame of 5,000 layers", 1, 101, |_| _ = h.frame());
    }
    if on("table") {
        // A live table: 50 rows in view, five texts in each change.
        let tick = signal(0usize);
        let cell = move |k: usize| move |i: usize| text(move || ((tick.get() + i) * 7919 % 100_003 * k).to_string()).font(13.0, 450.0).color(rgb(0xFFFFFF)).one_line();
        let mut h = Headless::new(2560.0, 1440.0, 1.5, move || table(1_000_000usize, 28.0, (1..9).map(|k| {
            if k > 5 { column("Fixed", 150.0, |i| text(i.to_string()).font(13.0, 450.0).color(rgb(0xFFFFFF)).one_line()) } else { column("Live", 150.0, cell(k)) }
        })).build().fill());
        (0..5).for_each(|_| { h.update(); h.apply(); });
        time("table: 250 live texts", 250, 101, |i| { tick.set(i + 1); h.update(); h.apply(); });
    }
    if on("theme") {
        let dark = signal(false);
        let mut h = Headless::new(2560.0, 1440.0, 1.5, || col().children((0..100).map(|_| row().children((0..100).map(|_| col().size(20.0, 10.0).bg(move || if dark.get() { rgb(0) } else { rgb(0xFFFFFF) })).collect::<Vec<_>>())).collect::<Vec<_>>()));
        h.update();
        time("theme: 10k elements read a signal", 10_000, 15, |i| { dark.set(i % 2 == 0); h.update(); });
    }
    if on("markdown: a word") {
        // An answer that is still being written, word by word.
        let said = signal((0..12).map(|i| format!("## Part {i}\n\nSome words that fill a few lines of this answer.\n\n- One\n- Two **words**\n\n")).collect::<String>());
        let look = Markdown::new(rgb(0xE8E8EC));
        let mut h = Headless::new(1100.0, 900.0, 1.5, move || col().child(col().grow().scroll().stick_to_end().child(markdown(said, &look))));
        for _ in 0..200 { h.update(); h.apply(); h.frame(); }
        time("markdown: a word more", 1, 101, |_| { said.update(|s| s.push_str("word ")); h.update(); h.apply(); h.frame(); });
    }
    if on("edit") {
        let tap = |h: &mut Headless, key: Key, text: Option<&str>| {
            h.input(Input::Key(KeyEvent { key, text: text.map(Into::into), down: true, repeat: false, mods: Mods::default() }));
            h.input(Input::Key(KeyEvent { key, text: None, down: false, repeat: false, mods: Mods::default() }));
            h.update();
            h.apply();
            h.frame();
        };
        let letters = |h: &mut Headless| for c in ["a", "b", "c", "d", "e", "f", "g", "h", "i", " "] { tap(h, Key::Char(c.chars().next().unwrap()), Some(c)) };
        let ready = |e: El| { let mut h = Headless::new(1100.0, 760.0, 1.5, || col().child(e.autofocus())); h.update(); h.wait_fonts(); for _ in 0..30 { h.update(); h.apply(); h.frame(); } h };
        let mut h = ready(input("some text").w(300.0).pad(10.0, 8.0));
        time("edit: letters in a short field", 10, 41, |i| { letters(&mut h); if i % 5 == 4 { tap(&mut h, Key::Home, None); tap(&mut h, Key::End, None) } });
        drop(h);
        let line = |i: usize| format!("    let line_{i} = compute(\"number {i}\", {}); // what it is for\n", i * 7 % 1000);
        let text: String = (0..1_000_000).map(line).collect();
        println!("    a text of 1,000,000 lines, {} MB", text.len() / 1_000_000);
        let mut rope = Rope::default();
        time("edit: open 1,000,000 lines", 1, 1, |_| rope = Rope::from(&text[..]));
        for (name, wrap, code) in [("plain", false, false), ("wrapped", true, false), ("code", false, true)] {
            let mut e = editor(rope.clone()).family(Font::MONO).font(13.5, 400.0).size(1100.0, 760.0).wrap_lines(wrap).line_numbers(rgb(0x555555), rgb(0xFFFFFF));
            if code {
                e = e.code(Code::default()).highlight(Highlight::new(|state, line, out| {
                    for (at, w) in line.match_indices("let") {
                        out.push(SpanRun { range: at..at + w.len(), style: SpanStyle { color: Some(rgb(0xFF80C0)), ..Default::default() } });
                    }
                    state
                }));
            }
            let field = e.editing();
            let mut h = None;
            time(&format!("edit: first picture, {name}"), 1, 1, |_| { let mut w = Headless::new(1100.0, 760.0, 1.5, || col().child(e.autofocus())); w.update(); w.apply(); w.frame(); h = Some(w); });
            let mut h = h.unwrap();
            h.wait_fonts();
            field.select(rope.line_start(500_000) + 8..rope.line_start(500_000) + 8);
            for _ in 0..200 { h.update(); h.apply(); h.frame(); }
            time(&format!("edit: letters in line 500,000, {name}"), 10, 41, |i| { letters(&mut h); if i % 5 == 4 { field.run(EditCommand::Undo); } });
            time(&format!("edit: new line there, {name}"), 1, 41, |_| tap(&mut h, Key::Enter, None));
            time(&format!("edit: cursor down, {name}"), 1, 41, |_| tap(&mut h, Key::Down, None));
            time(&format!("edit: 30 lines further, {name}"), 1, 41, |_| tap(&mut h, Key::PageDown, None));
        }
    }
    if BROKEN.load(Relaxed) > 0 {
        std::process::exit(1);
    }
}
