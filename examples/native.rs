//! The system's own glass and controls between Hayai's pictures. On a Mac this is Liquid Glass and AppKit;
//! elsewhere Hayai draws the glass, and the controls are left out.
use hayai::*;

const NAMES: [&str; 9] = ["Kyoto", "Lisbon", "Nairobi", "Oslo", "Bogotá", "Hanoi", "Zürich", "Naples", "Seoul"];
const TINTS: [(u32, u32); 9] = [
    (0xFF7A59, 0xC2306B), (0xFFC857, 0xE8683A), (0x4AD6B0, 0x1C7EA8), (0x86B6FF, 0x4358D8), (0xF7A1C9, 0x9A3FA8), (0xA9E05A, 0x2F8F6B), (0x6FD3F2, 0x2C5FC9), (0xFFB08A, 0xD94F70), (0xB49BFF, 0x5B3FD0),
];

/// The system's own font.
fn words<M>(t: impl Prop<String, M>) -> El {
    text(t).family(Font::SANS)
}

/// Text on glass follows light and dark, because the glass does.
fn ink(a: f32) -> Color {
    if system().dark.get() { rgb(0xFFFFFF).a(a) } else { rgb(0x101216).a(a) }
}

fn card(i: usize) -> El {
    let (a, b) = TINTS[i % 9];
    col().h(190.0).justify(Justify::End).pad(18.0, 14.0).radius(22.0).smooth(0.6)
        .bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(a)), (1.0, rgb(b))]))
        .children([
            words(NAMES[i % 9]).font(20.0, 680.0).color(rgb(0xFFFFFF)).one_line(),
            words(format!("{} photos", 12 + i * 37 % 90)).font(13.0, 480.0).color(rgb(0xFFFFFF).a(0.8)).one_line(),
        ])
}

fn place(label: &'static str, i: usize, page: Signal<usize>) -> El {
    row().h(34.0).align(Align::Center).pad(12.0, 0.0).radius(9.0)
        .bg(move || if page.get() == i { ink(0.13) } else { Color::CLEAR })
        .on_click(move || page.set(i))
        .child(words(label).font(13.5, 540.0).color(|| ink(0.92)).one_line())
}

fn tool(label: &'static str, f: impl Fn() + 'static) -> El {
    row().size(44.0, 44.0).center().radius(22.0).native_glass(NativeGlass { merge: 24.0, ..Default::default() }).on_click(f)
        .child(words(label).font(18.0, 560.0).color(|| ink(0.92)))
}

/// Just enough of a text field to try keys, dead keys and input methods.
fn field(value: Signal<String>) -> El {
    let composing = signal(String::new());
    let f = row();
    let focused = f.focused();
    let f = f.h(36.0).align(Align::Center).pad(12.0, 0.0).radius(10.0).bg(|| ink(0.08)).focusable().cursor(Cursor::Text)
        .child(words(move || {
            let t = format!("{}{}", value.get(), composing.get());
            if t.is_empty() { "Say something".to_string() } else { t }
        }).font(14.0, 480.0).color(move || ink(if value.get().is_empty() && composing.get().is_empty() { 0.4 } else { 1.0 })).one_line());
    effect(move || {
        if let (true, Some(w)) = (focused.get(), f.window()) {
            let b = f.bounds();
            request(Request::Ime(w, Some([b.x + 12.0, b.y + 8.0, 2.0, 20.0])));
        }
    });
    f.on_event(move |e| {
        match e {
            Event::Key(KeyEvent { down: true, key: Key::Backspace, .. }) => value.update(|v| _ = v.pop()),
            Event::Key(KeyEvent { down: true, key: Key::Char('v'), mods, .. }) if mods.command() => _ = f.window().map(|w| request(Request::PasteText(w))),
            Event::Key(KeyEvent { down: true, key: Key::Char('c'), mods, .. }) if mods.command() => request(Request::CopyText(value.get())),
            Event::Key(KeyEvent { down: true, text: Some(t), .. }) => value.update(|v| v.push_str(t)),
            Event::Ime(Ime::Preedit { text, .. }) => composing.set(text.clone()),
            Event::Ime(Ime::Commit(t)) => value.update(|v| v.push_str(t)),
            Event::Ime(Ime::DeleteAround { before, .. }) => value.update(|v| v.truncate(v.len().saturating_sub(*before))),
            Event::Paste(t) => value.update(|v| v.push_str(t)),
            Event::Drop(p) => value.set(format!("{} files", p.len())),
            _ => return false,
        }
        true
    })
}

fn main() {
    let opts = WindowOptions {
        title: "Places".into(), app_id: "hayai-native".into(), width: 1080, height: 720, min_size: Some((640, 420)), background: rgb(0x14161B),
        decorations: !cfg!(target_os = "macos"), traffic_lights: Some((24.0, 24.0)), ..Default::default()
    };
    run(opts, || {
        let (page, size, wide, clicks, typed) = (signal(0), signal(0.4f64), signal(true), signal(0), signal(String::new()));
        menu_bar(vec![AppMenu::new("View", [
            AppMenuItem::new("Bigger", move || size.update(|s| *s = (*s + 0.2).min(1.0))).keys("cmd+k"),
            AppMenuItem::separator(),
            AppMenuItem::new("Nothing", || {}).disabled(true),
        ])]);

        effect(|| set_background(WindowId(0), if system().dark.get() { rgb(0x14161B) } else { rgb(0xF2F3F7) }));

        let gallery = col().fill().scroll().child(
            grid(3).gap(18.0).pad_each(268.0, 84.0, 24.0, 24.0).children((0..24).map(card)),
        );
        let sidebar = col().pin(Some(12.0), Some(12.0), None, Some(12.0)).w(232.0).radius(24.0).native().pad_each(12.0, 52.0, 12.0, 14.0).gap(4.0).children(
            ["Library", "Favourites", "Recent", "Shared"].into_iter().enumerate().map(|(i, l)| place(l, i, page)).chain([
                row().grow(),
                field(typed),
                words(move || format!("{} clicks, size {:.2}, {}", clicks.get(), size.get(), if wide.get() { "wide" } else { "narrow" })).font(12.0, 460.0).color(|| ink(0.7)).pad(4.0, 6.0),
            ]),
        );
        let bar = row().pin(None, Some(20.0), Some(24.0), None).gap(10.0).children([
            tool("+", move || clicks.update(|c| *c += 1)),
            tool("?", move || {
                let o = WindowOptions { title: "About".into(), width: 360, height: 220, resizable: false, backdrop: Backdrop::Mica, ..Default::default() };
                open_window(o, || col().fill().center().child(words("Another window").font(18.0, 600.0).color(|| ink(0.92))));
            }),
        ]);
        let more = tool("…", || {});
        let more = more.on_click(move || {
            let (Some(w), b) = (more.window(), more.bounds()) else { return };
            let kind = WindowKind::Popup { parent: w, anchor: [b.x, b.y, b.w, b.h] };
            let o = WindowOptions { title: "More".into(), width: 220, height: 150, kind, place: Place { gap: 8.0, align: Align::End, ..Default::default() }, background: Color::CLEAR, ..Default::default() };
            open_window(o, move || col().fill().pad(6.0, 6.0).radius(16.0).native().children(["Import", "Share", "Delete"].map(|l| {
                let item = row();
                item.h(44.0).align(Align::Center).pad(12.0, 0.0).radius(8.0).hover_bg(|| system().accent.get().unwrap_or(rgb(0x3B7CFF))).on_click(move || {
                    clicks.update(|c| *c += 10);
                    _ = item.window().map(close_window);
                })
                    .child(words(l).font(14.0, 500.0).color(|| ink(0.92)))
            })));
        });
        let bar = bar.child(more);
        let mut all = vec![gallery, sidebar, bar];
        #[cfg(target_os = "macos")]
        all.push(
            row().pin(None, None, Some(24.0), Some(24.0)).h(56.0).align(Align::Center).gap(16.0).pad(20.0, 0.0).radius(28.0).native().children([
                mac::native_switch(wide),
                mac::native_slider(0.0, 1.0, size).w(160.0),
                mac::native_button("Click", move || clicks.update(|c| *c += 1)),
            ]),
        );
        all.push(row().pin(Some(0.0), Some(0.0), Some(200.0), None).h(52.0).title_zone(Zone::Drag));
        col().fill().children(std::mem::take(&mut all))
    });
}
