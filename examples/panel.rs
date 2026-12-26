//! A bar, a launcher and a notice, on desktops with layer shell or X11. `cargo run --example panel [look]`
//! Search in the bar opens the launcher; Escape closes it.

use hayai::{kit::*, *};
use std::time::Duration;

const BAR: u32 = 44;

fn clock(what: &str) -> String {
    let out = std::process::Command::new("date").arg(format!("+{what}")).output();
    out.map_or(String::new(), |o| String::from_utf8_lossy(&o.stdout).trim().into())
}

/// Glass, or as close to it as the look has.
fn sheet() -> El {
    row().radius(16.0).bg(|| theme().raised).border(1.0, || theme().line)
}

/// The launcher takes the keyboard for as long as it is there.
fn launcher() -> El {
    let me = this_window();
    let (words, chosen) = (signal(String::new()), signal(0usize));
    let found = memo(move || {
        let w = words.get().to_lowercase();
        ["Browser", "Calendar", "Files", "Mail", "Music", "Notes", "Photos", "Settings", "Terminal"].into_iter().filter(|n| n.to_lowercase().contains(&w)).collect::<Vec<_>>()
    });
    let open = move |n: &str| {
        notice(format!("{n} would open now"));
        close_window(me);
    };
    let entry = move |i: usize, n: &'static str| {
        row().h(40.0).pad(12.0, 0.0).align(Align::Center).radius(10.0).bg(move || if chosen.get() == i { theme().accent.soft } else { Color::CLEAR })
            .on_click(move || open(n)).label(n).child(body(n))
    };
    let field = search_field(words).autofocus();
    sheet().fill().child(col().grow().pad(14.0, 14.0).gap(8.0).children([
        field,
        col().gap(2.0).each(move || found.get().into_iter().enumerate().take(5).collect::<Vec<_>>(), |e| *e, move |e| { let (i, n) = e.peek(); entry(i, n) }),
    ])).on_event(move |e| {
        let Event::Key(KeyEvent { key, down: true, .. }) = e else { return false };
        let last = found.peek().len().min(5).saturating_sub(1);
        match key {
            Key::Escape => close_window(me),
            Key::Down => chosen.update(|c| *c = (*c + 1).min(last)),
            Key::Up => chosen.update(|c| *c = c.saturating_sub(1)),
            Key::Enter => if let Some(n) = found.peek().get(chosen.peek().min(last)) {
                open(n);
            },
            _ => return false,
        }
        true
    })
}

fn launch() {
    let panel = Panel { level: Level::Overlay, keys: PanelKeys::Always, ..Default::default() };
    open_window(WindowOptions { app_id: "hayai-launcher".into(), width: 480, height: 300, background: Color::CLEAR, kind: WindowKind::Panel(panel), ..Default::default() }, launcher);
}

/// Says something at the bottom of the screen for a moment. Clicks go through it.
fn notice(words: String) {
    let edges = Edges { bottom: true, ..Default::default() };
    let panel = Panel { level: Level::Overlay, edges, margin: [0.0, 0.0, 60.0, 0.0], click_through: true, ..Default::default() };
    let w = open_window(WindowOptions { app_id: "hayai-notice".into(), width: 0, height: 0, background: Color::CLEAR, kind: WindowKind::Panel(panel), ..Default::default() }, || {
        row().child(sheet().pad(22.0, 14.0).child(body(words)))
    });
    after(Duration::from_secs(2), move || close_window(w));
}

fn bar() -> El {
    let time = signal(clock("%A  %H:%M"));
    every(Duration::from_secs(1), move || time.set(clock("%A  %H:%M")));
    row().fill().pad(8.0, 6.0).gap(8.0).align(Align::Center).children([
        row().grow().gap(6.0).children([
            sheet().h(32.0).pad(4.0, 0.0).align(Align::Center).child(menu_button("Hayai", || vec![item("Say hello", || notice("Hello there".into())), separator(), item("Quit", || std::process::exit(0))])),
        ]),
        sheet().h(32.0).pad(16.0, 0.0).center().child(body(move || time.get())),
        row().grow().justify(Justify::End).child(sheet().h(32.0).pad(4.0, 0.0).align(Align::Center).child(icon_button(icons::SEARCH, "Search", launch))),
    ])
}

fn main() {
    let look = std::env::args().nth(1).and_then(|n| Look::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(&n))).unwrap_or(Look::native());
    let place = WindowOptions {
        title: "Bar".into(), app_id: "hayai-bar".into(), height: BAR, background: Color::CLEAR,
        kind: WindowKind::Panel(Panel { edges: Edges::TOP_BAR, reserve: Reserve::Own, ..Default::default() }), ..Default::default()
    };
    run(place, move || {
        set_look(look);
        bar()
    });
}
