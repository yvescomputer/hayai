//! An app that does what it is told, one order per line on stdin, mostly things apps should not do.
//! `bench/platform.sh` uses it to see that Hayai copes. Prints what arrives.
use hayai::*;
use std::{io::{BufRead, Write}, time::Duration};

fn say(s: impl std::fmt::Display) {
    _ = writeln!(std::io::stdout().lock(), "{s}");
}

fn page(name: String) -> El {
    let w = this_window();
    let state = window_state(w);
    effect(move || say(format!("{} {:?}", w.0, state.get())));
    on_cleanup(move || say(format!("{} closed", w.0)));
    let n = signal(0);
    let el = col();
    // The line around it shows whether the picture fills the window.
    el.fill().border(2.0, rgb(0x00E0A0)).center().gap(10.0).focusable().autofocus().child(text(name).font(20.0, 600.0).color(rgb(0xE8E9ED)))
        .child(text(move || format!("{} clicks", n.get())).font(14.0, 450.0).color(rgb(0xA0A4B0)))
        .on_event(move |e| {
            match e {
                Event::Down(p) => say(format!("{} down {:?}", w.0, p.button)),
                Event::Up(p) => {
                    n.update(|n| *n += 1);
                    say(format!("{} up {:?}", w.0, p.button));
                }
                Event::Key(k) => say(format!("{} key {:?} down={} repeat={}", w.0, k.key, k.down, k.repeat)),
                Event::Paste(t) => say(format!("{} paste {t:?}", w.0)),
                _ => return false,
            }
            true
        })
}

fn options(a: &[&str]) -> WindowOptions {
    let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
    WindowOptions { title: format!("Trouble {}x{}", n(0), n(1)), app_id: "hayai-trouble".into(), width: n(0), height: n(1), background: rgb(0x16171C), ..Default::default() }
}
fn popup(parent: WindowId) -> WindowOptions {
    WindowOptions { kind: WindowKind::Popup { parent, anchor: [20.0, 20.0, 60.0, 20.0] }, ..options(&["180", "90"]) }
}

/// `panel <width> <height> <edges, such as trl> <own|none|ignore|pixels> <never|click|always> <level> <screen or -> [through]`
fn panel(a: &[&str]) -> Panel {
    let (at, edge) = (|i: usize| a.get(i).copied().unwrap_or(""), |c| a.get(2).is_some_and(|e| e.contains(c)));
    Panel {
        level: match at(5) { "background" => Level::Background, "bottom" => Level::Bottom, "overlay" => Level::Overlay, _ => Level::Top },
        edges: Edges { top: edge('t'), right: edge('r'), bottom: edge('b'), left: edge('l') },
        margin: if edge('m') { [10.0; 4] } else { [0.0; 4] },
        reserve: match at(3) { "own" => Reserve::Own, "ignore" => Reserve::Ignore, n => n.parse().map_or(Reserve::None, Reserve::Room) },
        keys: match at(4) { "click" => PanelKeys::OnDemand, "always" => PanelKeys::Always, _ => PanelKeys::Never },
        screen: screens().peek().iter().find(|s| s.name == at(6)).map(|s| s.id),
        click_through: at(7) == "through",
    }
}

fn obey(line: &str) {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let a: Vec<&str> = rest.split(' ').collect();
    let n = |i: usize| a.get(i).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let id = WindowId(n(0));
    match cmd {
        "panic" => panic!("{rest}"),
        "hang" => std::thread::sleep(Duration::from_millis(n(0) as u64)),
        // Always posts the next bit of work.
        "flood" => {
            fn on(n: u32) {
                std::thread::sleep(Duration::from_micros(100));
                post(move || on(n + 1));
            }
            on(0);
        }
        "open" => {
            let o = options(&a);
            let t = o.title.clone();
            say(format!("opened {}", open_window(o, || page(t)).0));
        }
        "popup" => say(format!("opened {}", open_window(popup(id), || page("Popup".into())).0)),
        // Gone before anybody could see it.
        "blink" => {
            let p = open_window(popup(id), || page("Blink".into()));
            close_window(p);
        }
        "glass" => {
            let o = WindowOptions { title: "Glass".into(), background: rgb(0x16171C).a(0.5), backdrop: Backdrop::Acrylic, ..options(&["400", "240"]) };
            open_window(o, || page("Glass".into()));
        }
        // A window and what belongs to it, all at once; the popup changes its mind about its size.
        "family" => {
            let w = open_window(options(&["400", "300"]), || page("Parent".into()));
            let p = open_window(popup(w), || page("Child".into()));
            request(Request::Size(p, 260, 140));
            let gone = open_window(popup(w), || page("Blink".into()));
            close_window(gone);
            say(format!("family: {} {} {}", w.0, p.0, gone.0));
        }
        "panel" => {
            let w = open_window(WindowOptions { kind: WindowKind::Panel(panel(&a)), ..options(&a) }, || page("Panel".into()));
            say(format!("panel {}", w.0));
        }
        "move" => request(Request::Panel(id, panel(&a[1..]))),
        "close" => close_window(id),
        "size" => request(Request::Size(id, n(1), n(2))),
        "icon" => request(Request::Icon(id, Icon { size: n(1), rgba: vec![200u8; n(2) as usize].into() })),
        "title" => request(Request::Title(id, rest.replace("\\0", "\0"))),
        "copy" => request(Request::CopyText(rest.into())),
        "paste" => request(Request::PasteText(id)),
        "notify" => Notification::new(rest.replace("\\0", "\0"), "body").show(),
        "zoom" => request(Request::ToggleMaximize(id)),
        "full" => request(Request::Fullscreen(id, n(1) == 1)),
        // As much as possible at once, in any order: `storm <seed> <steps>`.
        "storm" => storm(n(0) as usize, n(1), vec![]),
        "spin" => {
            let (w, h) = (signal(200.0f32), signal(150.0f32));
            _ = on_frame(move |dt| (w.update(|w| *w = 200.0 + (*w + dt * 300.0) % 200.0), h.set(150.0)).1);
        }
        "" => {}
        _ => say(format!("what is {cmd}?")),
    }
}

fn storm(mut dice: usize, left: u32, mut open: Vec<WindowId>) {
    let mut roll = |n: usize| {
        dice = dice.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (dice >> 33) % n
    };
    if left == 0 {
        open.into_iter().for_each(close_window);
        return say("the storm is over");
    }
    for _ in 0..roll(4) {
        // Any window, also one that is gone by now.
        let any = if open.is_empty() || roll(8) == 0 { WindowId(roll(6) as u32) } else { open[roll(open.len())] };
        match roll(12) {
            0 | 1 if open.len() < 8 => open.push(open_window(options(&["300", "200"]), || page("Storm".into()))),
            2..5 if open.len() < 8 => open.push(open_window(popup(any), || page("Popup".into()))),
            5 | 6 if any.0 > 0 => {
                close_window(any);
                open.retain(|w| *w != any);
            }
            7 => request(Request::Size(any, roll(900) as u32, roll(700) as u32)),
            8 => request(Request::Title(any, "Storm".into())),
            9 => request(Request::Anchor(any, [roll(400) as f32, roll(300) as f32, 9.0, 9.0])),
            10 => request(Request::Fullscreen(any, roll(2) == 0)),
            _ => std::thread::sleep(Duration::from_millis(roll(12) as u64)),
        }
    }
    let wait = Duration::from_millis(roll(12) as u64);
    let seed = roll(usize::MAX);
    after(wait, move || storm(seed, left - 1, open));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.iter().map(|a| a.as_str()).collect::<Vec<_>>();
    let o = if first.len() >= 2 { options(&first) } else { options(&["640", "420"]) };
    std::thread::spawn(|| std::io::stdin().lock().lines().map_while(Result::ok).for_each(|l| post(move || {
        obey(&l);
        say(format!("did {l}"));
    })));
    let crash = args.iter().any(|a| a == "crash");
    run(o, move || {
        if crash {
            panic!("the window cannot be built");
        }
        effect(|| say(format!("screens {}", screens().get().iter().map(|s| format!("{} {:?} x{}", s.name, s.area, s.scale)).collect::<Vec<_>>().join(", "))));
        page("Trouble".into())
    });
    say("ended");
}
