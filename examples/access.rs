//! Everything the keyboard and a screen reader can do: focus, groups, dialogs, shortcuts, commands, messages.
//! `bench/a11y.sh` drives it from outside, the way a screen reader does.
use hayai::{kit::*, *};

const PEOPLE: [&str; 8] = ["Mika Tanaka", "Noah Keller", "Aiko Moreau", "Lena Silva", "Omar Novak", "Yuna Haddad", "Elif Rossi", "Hugo Weber"];

fn part(name: &str, inside: impl IntoIterator<Item = El>) -> El {
    card([heading(name)]).children(inside).grow().w(0.0).min_w(300.0)
}

/// A field made of plain elements, to show what a text field has to tell and to listen to.
fn field(name: &str, words: Signal<String>) -> El {
    // The other end of the selection, and the cursor.
    let at = signal((0usize, 0usize));
    let put = move |s: &str| {
        let ((a, b), mut t) = (at.peek(), words.peek());
        t.replace_range(a.min(b)..a.max(b), s);
        words.set(t);
        at.set((a.min(b) + s.len(), a.min(b) + s.len()));
    };
    let style = TextStyle { size: 14.0, ..Default::default() };
    let shown = move || { let s = words.get(); with_text(|t| t.paragraph(&s, &style, 2.0, f32::INFINITY)) };
    let x = move |b: usize| shown().caret(b).main.x / 2.0;
    let caption = body(name);
    let me = row().h(34.0).pad(10.0, 0.0).align(Align::Center).radius(8.0).bg(|| theme().well).border(1.0, || theme().line).clip().focusable().labelled_by(caption).children([
        col().pin(Some(10.0), None, None, Some(8.0)).h(18.0).bg(|| theme().accent.soft)
            .w(move || { let (a, b) = at.get(); x(a.max(b)) - x(a.min(b)) }).offset(move || { let (a, b) = at.get(); (x(a.min(b)), 0.0) }),
        text(move || words.get()).text_as(style).color(|| theme().ink),
        col().pin(Some(10.0), None, None, Some(8.0)).size(1.5, 18.0).bg(|| theme().accent.fill).offset(move || (x(at.get().1), 0.0)),
    ]);
    effect(move || {
        let (anchor, caret) = at.get();
        let mut t = TextContent { text: words.get(), anchor, caret, ..Default::default() };
        t.add_lines(&shown(), 0, 10.0, 8.0);
        me.semantics(|s| s.text = Some(Box::new(t)));
    });
    me.on_assist(move |a| {
        match a {
            Assist::SetText(s) => { words.set(s.clone()); at.set((s.len(), s.len())) }
            Assist::Insert(s) => put(s),
            Assist::Select { anchor, caret } => at.set((*anchor, *caret)),
            _ => return false,
        }
        true
    }).on_key(move |k| {
        let ((a, b), t) = (at.peek(), words.peek());
        let to = match k.key {
            Key::Left => prev_grapheme(&t, b),
            Key::Right => next_grapheme(&t, b),
            Key::Home => 0,
            Key::End => t.len(),
            Key::Backspace => {
                if k.down {
                    if a == b { at.set((prev_grapheme(&t, b), b)) }
                    put("");
                }
                return true;
            }
            _ => match &k.text {
                Some(s) if k.down && !s.chars().any(char::is_control) => { put(s); return true }
                _ => return false,
            },
        };
        if k.down { at.set((if k.mods.shift { a } else { to }, to)) }
        true
    });
    col().gap(6.0).children([caption, me])
}

fn ask(count: Signal<usize>) {
    alert("Remove everybody?", "The list will be empty. You can bring them back with Reset.").cancel().danger("Remove", move || count.set(0)).open();
}

fn main() {
    let options = WindowOptions { title: "Access".into(), app_id: "hayai-access".into(), width: 900, height: 640, min_size: Some((420, 320)), ..Default::default() };
    run(Look::Hayai.window(options), || {
        set_look(Look::Hayai);
        let (at, count) = (signal(0), signal(PEOPLE.len()));
        let (wifi, sound, level, quality) = (signal(true), signal(false), signal(40.0), signal(1));
        let device = signal("Living room".to_string());
        let reset = move || {
            count.set(PEOPLE.len());
            announce("Everything is back", Say::Polite)
        };
        let bar = row().wrap().gap(12.0).justify(Justify::Between).align(Align::Center).children([
            tabs(at, [(0, "Settings"), (1, "People"), (2, "Files")]).label("Pages"),
            row().gap(8.0).role(Role::Toolbar).label("Actions").children([
                button("Reset", reset).shortcut("ctrl+r", reset),
                button("Remove all", move || ask(count)).command("Remove everybody", "ctrl+shift+backspace", move || ask(count)),
                button("Nothing", || ()).disabled(true),
            ]),
        ]);
        let brightness = body("Brightness");
        let settings = row().wrap().gap(18.0).align(Align::Start).visible(move || at.get() == 0).children([
            part("Connections", [
                setting("Wireless", "", toggle(wifi)), setting("Sound", "", toggle(sound)),
                col().gap(6.0).children([
                    row().justify(Justify::Between).children([brightness, note(move || format!("{}%", level.get())).tabular()]),
                    slider(level, 0.0..=100.0, 5.0).labelled_by(brightness).value(move || format!("{} percent", level.get())),
                ]),
                field("Device name", device),
            ]),
            part("Picture", [radios(quality, [(0, "Fast"), (1, "Balanced"), (2, "Beautiful")]).label("Quality")]),
        ]);
        let who = |i: usize| PEOPLE[i % 8];
        let chosen = Selection::one().on_click(move |i| announce(format!("Opened {}", who(i)), Say::Now));
        let people = frame(select_list(move || count.get() * 1000, chosen, move |i| body(format!("{} {}", who(i), i + 1))).label("People")).grow().visible(move || at.get() == 1);
        let files = frame(data_table(400usize, [
            column("Name", 220.0, move |i| body(format!("Report {}.pdf", i + 1)).one_line()).grow(1.0),
            column("Size", 100.0, move |i| body(format!("{} KB", 12 + i * 7 % 900)).one_line().tabular()).align(1.0),
            column("Kind", 140.0, move |_| body("PDF document").one_line()),
        ]).build().label("Files")).grow().visible(move || at.get() == 2);
        let status = note(move || match count.get() { 0 => "Nobody here".to_string(), n => format!("{} people", n * 1000) }).role(Role::Status);
        page().pad(24.0, 20.0).align(Align::Center).child(col().w(860.0).max_w(Len::Part(1.0)).grow().gap(20.0).children([bar, settings, people, files, col().grow().visible(move || at.get() == 0), status]))
            .shortcut("ctrl+1", move || at.set(0)).shortcut("ctrl+2", move || at.set(1)).shortcut("ctrl+3", move || at.set(2))
    });
}
