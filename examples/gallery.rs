//! Everything in `hayai::kit` on one page, in every look. The bar at the top changes the look of the running app:
//! nothing is built again, only what differs is painted.
use hayai::{*, kit::*};
use std::time::Duration;

#[path = "gallery/charts.rs"]
mod charts;
#[path = "gallery/choosing.rs"]
mod choosing;
#[path = "gallery/data.rs"]
mod data;
#[path = "gallery/messages.rs"]
mod messages;
#[path = "gallery/navigate.rs"]
mod navigate;
#[path = "gallery/window.rs"]
mod window;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Page {
    Controls,
    Choosing,
    Navigate,
    Data,
    Charts,
    Messages,
    Window,
}
impl Page {
    pub const ALL: [(Page, &'static str); 7] = [
        (Page::Controls, "Controls"), (Page::Choosing, "Choosing"), (Page::Navigate, "Finding the way"), (Page::Data, "Lists and tables"), (Page::Charts, "Charts"), (Page::Messages, "Dialogs"), (Page::Window, "Window"),
    ];
}

/// What the bar at the top chooses.
#[derive(Clone, Copy)]
pub struct Choice {
    pub page: Signal<Page>,
    pub look: Signal<Look>,
    pub dark: Signal<bool>,
    pub accent: Signal<Option<Color>>,
    pub density: Signal<Density>,
    pub rtl: Signal<bool>,
    /// Colours of an installed Omarchy theme by its folder, or empty for the current one.
    pub theme: Signal<String>,
}
impl Choice {
    pub fn new(look: Look) -> Choice {
        let s = system();
        Choice { page: signal(Page::Controls), look: signal(look), dark: signal(s.dark.peek()), accent: signal(None), density: signal(Density::Regular), rtl: signal(false), theme: signal(String::new()) }
    }
    fn skin(self) -> Skin {
        let look = self.look.get();
        let mut s = look.density(self.density.get()).rtl(self.rtl.get());
        let named = (look == Look::Omarchy).then(|| read_theme(&self.theme.get())).flatten();
        s = match named {
            Some(t) => s.theme(t),
            // An Omarchy theme is dark or light itself.
            None if look == Look::Omarchy => s,
            None => s.dark(self.dark.get()),
        };
        match self.accent.get() {
            Some(a) => s.accent(a),
            None => s,
        }
    }
}

fn theme_folders() -> Vec<std::path::PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    ["/usr/share/omarchy/themes".into(), format!("{home}/.config/omarchy/themes")].map(std::path::PathBuf::from).into()
}
pub fn read_theme(name: &str) -> Option<Theme> {
    let dir = theme_folders().into_iter().map(|d| d.join(name)).find(|d| !name.is_empty() && d.join("colors.toml").is_file())?;
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).ok();
    let t = Theme::read(&read("colors.toml")?)?;
    Some(match read("shell.toml") {
        Some(s) => t.with_shell(&s),
        None => t,
    })
}
pub fn installed_themes() -> Vec<(String, String)> {
    let mut names: Vec<String> = theme_folders().iter().filter_map(|d| d.read_dir().ok()).flatten().filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    names.sort();
    names.dedup();
    let nice = |n: &str| n.split('-').map(|w| w[..1].to_uppercase() + &w[1..]).collect::<Vec<_>>().join(" ");
    std::iter::once((String::new(), "Current theme".to_string())).chain(names.into_iter().map(|n| { let s = nice(&n); (n, s) })).collect()
}

const GEAR: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.600"/><circle cx="8" cy="17" r="2.600"/></svg>"#;
const PLAY: &str = r#"<svg viewBox="0 0 24 24"><path d="M8 5.500v13a1 1 0 0 0 1.500.860l10.500-6.500a1 1 0 0 0 0-1.720L9.500 4.640A1 1 0 0 0 8 5.500z"/></svg>"#;
const PAUSE: &str = r#"<svg viewBox="0 0 24 24"><rect x="6.500" y="5" width="4" height="14" rx="1.200"/><rect x="13.500" y="5" width="4" height="14" rx="1.200"/></svg>"#;
const NEXT: &str = r#"<svg viewBox="0 0 24 24"><path d="M5 6v12a.8.8 0 0 0 1.250.660L15 12.800V18a1 1 0 0 0 1 1h1.500a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1H16a1 1 0 0 0-1 1v5.200L6.250 5.340A.8.8 0 0 0 5 6z"/></svg>"#;
const MAIL: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3.500" y="5.500" width="17" height="13" rx="2.500"/><path d="M4.500 7.500l7.500 6 7.500-6"/></svg>"#;

const PEOPLE: [(&str, &str, Mood, &str); 4] = [
    ("Aiko Tanaka", "Design", Mood::Good, "Here"), ("Hugo Moreau", "Rendering", Mood::Caution, "Away"), ("Ines Okafor", "Text and fonts", Mood::Accent, "In a call"), ("Theo Lindqvist", "Platforms", Mood::Neutral, "Offline"),
];

/// A card with a name, and what is in it.
fn part(name: &'static str, about: &'static str, inside: impl IntoIterator<Item = El>) -> El {
    card([col().gap(2.0).children([heading(name), note(about)])]).children(inside)
}
/// Things next to each other that wrap when there is no room.
fn line(inside: impl IntoIterator<Item = El>) -> El {
    row().align(Align::Center).wrap().gap(10.0).mirror(|| theme().rtl).children(inside)
}

fn buttons() -> El {
    let (saving, liked) = (signal(false), signal(false));
    let save = move || {
        saving.set(true);
        after(Duration::from_millis(1800), move || saving.set(false));
    };
    part("Buttons", "Press one, hold it, or walk through them with Tab", [
        line([button("Publish", save).primary().loading(saving), button("Preview", || ()), button("Skip", || ()).quiet(), button("Delete", || ()).danger().icon(icons::TRASH)]),
        line([
            button("Small", || ()).small(), button("Large", || ()).large().icon(icons::PLUS), button("Not now", || ()).disabled(true),
            row().gap(4.0).children([icon_button(GEAR, "Settings", || ()), icon_button(icons::HEART, "Like", move || liked.update(|l| *l = !*l)).tip("Like", "ctrl+l")]),
        ]),
    ])
}

fn choices(c: Choice) -> El {
    let (all, a, b) = (signal(false), signal(true), signal(false));
    // One box for the two below it.
    effect(move || all.set(a.get() && b.get()));
    let every = checkbox(all, "Everything").mixed(move || a.get() != b.get());
    let every = every.on_click(move || { let on = !(a.peek() && b.peek()); a.set(on); b.set(on) });
    let plan = signal(1);
    part("Choices", "One of a few, or as many as you like", [
        row().gap(28.0).align(Align::Start).mirror(|| theme().rtl).children([
            col().gap(4.0).grow().children([every, checkbox(a, "Fonts").pad_each(22.0, 3.0, 0.0, 3.0), checkbox(b, "Pictures").pad_each(22.0, 3.0, 0.0, 3.0)]),
            radios(plan, [(0, "Monthly"), (1, "Yearly"), (2, "Once, for ever")]).grow().label("Plan"),
        ]),
        segmented(c.density, [(Density::Compact, "Compact"), (Density::Regular, "Regular"), (Density::Roomy, "Roomy")]).label("Density").align_self(Align::Stretch),
    ])
}

fn settings(c: Choice) -> El {
    let (wifi, quiet, sync) = (signal(true), signal(false), signal(true));
    part("Settings", "Switches can be clicked, dragged and spoken to", [
        setting("Wireless", "Connected to Komorebi", toggle(wifi)), divider(),
        setting("Do not disturb", "Until tomorrow morning", toggle(quiet)), divider(),
        setting("Sync over mobile data", "Your plan does not allow this", toggle(sync).disabled(true)), divider(),
        setting("Right to left", "Turns every control around", toggle(c.rtl)),
    ])
}

fn form() -> El {
    let (name, mail, seats, country) = (signal(String::new()), signal("aiko@hayai".to_string()), signal(3.0), signal(3usize));
    let countries = ["Brazil", "Canada", "France", "Japan", "Kenya", "Mexico", "New Zealand", "Norway", "South Korea", "Switzerland", "Thailand", "Ukraine", "United Kingdom", "Uruguay"];
    let address = |s: &str| (!s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))).then(|| "This address is not complete yet".to_string());
    part("Form", "Names, help and errors stand where they belong", [
        labelled("Name", text_field(name).hint("Ada Lovelace")).help("As it should appear on the invoice"),
        labelled("Email", text_field(mail).icon(MAIL).hint("you@example.com").validate(address)),
        row().gap(14.0).align(Align::Start).mirror(|| theme().rtl).children([
            labelled("Country", combobox(country, countries.iter().enumerate().map(|(i, s)| (i, *s)).collect::<Vec<_>>())).grow_by(1.5).w(0.0),
            labelled("Seats", number_field(seats, 1.0..=99.0, 1.0)).grow().w(0.0),
        ]),
        labelled("Message", text_area("").hint("Anything we should know?").lines(2, 6)),
    ])
}

fn sound() -> El {
    let (volume, balance, low, high, at) = (signal(64.0), signal(0.0), signal(180.0), signal(4200.0), signal(0.38));
    let playing = signal(false);
    let clock = |s: f64| format!("{}:{:02}", s as u32 / 60, s as u32 % 60);
    every(Duration::from_millis(250), move || if playing.peek() {
        at.update(|a| *a = (*a + 0.25 / 214.0) % 1.0)
    });
    let row_of = |name: &'static str, s: El, value: Box<dyn Fn() -> String>| {
        let name = body(name).w(66.0);
        s.labelled_by(name);
        row().align(Align::Center).gap(14.0).mirror(|| theme().rtl).children([name, s.grow(), note(move || value()).w(62.0).tabular().text_align(1.0)])
    };
    let cover = col().size(56.0, 56.0).shrink(0.0).radius(12.0).smooth(0.6).clip().bg(move || {
        let a = theme().accent.fill;
        Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, a.mix(rgb(0xFFD9A0), 0.55)), (0.55, a), (1.0, a.mix(rgb(0x1A1030), 0.6))])
    }).child(col().size(30.0, 30.0).radius(15.0).pin(Some(34.0), Some(8.0), None, None).bg(rgb(0xFFFFFF).a(0.28)));
    part("Sound", "Thumbs never leave the pointer", [
        row().align(Align::Center).gap(14.0).mirror(|| theme().rtl).children([
            cover,
            col().grow().gap(1.0).children([body("Tokyo, After the Rain").one_line(), note("Kaze no Oto").one_line()]),
            row().align(Align::Center).gap(4.0).children([
                icon_button(NEXT, "Back", move || at.set(0.0)).scale(-1.0),
                col().children([
                    icon_button(PLAY, "Play", move || playing.set(true)).primary().large().visible(move || !playing.get()),
                    icon_button(PAUSE, "Pause", move || playing.set(false)).primary().large().visible(playing),
                ]),
                icon_button(NEXT, "Next", move || at.set(0.0)),
            ]),
        ]),
        col().gap(2.0).children([
            slider(at, 0.0..=1.0, 0.0).label("Position"),
            row().justify(Justify::Between).mirror(|| theme().rtl).children([note(move || clock(at.get() * 214.0)).tabular(), note("3:34").tabular()]),
        ]),
        row_of("Volume", slider(volume, 0.0..=100.0, 1.0), Box::new(move || format!("{} %", volume.get()))),
        row_of("Balance", slider(balance, -5.0..=5.0, 1.0), Box::new(move || match balance.get() { 0.0 => "Middle".into(), v if v < 0.0 => format!("{} left", -v), v => format!("{v} right") })),
        row_of("Range", range_slider(low, high, 20.0..=8000.0, 10.0), Box::new(move || format!("{:.1}-{:.1}k", low.get() / 1000.0, high.get() / 1000.0))),
    ])
}

fn progress_() -> El {
    let done = signal(0.62f32);
    part("Progress", "Known, unknown, and what is still on its way", [
        row().align(Align::Center).gap(16.0).mirror(|| theme().rtl).children([
            col().children([
                progress_ring(move || Some(done.get())).size(64.0, 64.0).label("Upload"),
                row().fill().center().click_through().child(body(move || format!("{:.0}", done.get() * 100.0)).font(15.0, 640.0).tabular()),
            ]),
            col().grow().gap(9.0).children([
                row().justify(Justify::Between).align(Align::Baseline).mirror(|| theme().rtl).children([body("Uploading 48 pictures"), note(move || format!("{:.0} of 48", done.get() * 48.0)).tabular()]),
                progress(move || Some(done.get())).label("Upload"),
                progress(|| None).label("Preparing"),
            ]),
        ]),
        line([
            button("Less", move || done.update(|d| *d = (*d - 0.17).max(0.0))).small(), button("More", move || done.update(|d| *d = (*d + 0.17).min(1.0))).small(),
            col().w(6.0), spinner(), note("Looking for updates"),
        ]),
        divider(),
        row().align(Align::Center).gap(12.0).mirror(|| theme().rtl).children([
            skeleton().size(40.0, 40.0).radius(20.0).shrink(0.0),
            col().grow().gap(8.0).children([skeleton().h(12.0).w(Len::Part(0.55)), skeleton().h(12.0).w(Len::Part(0.85))]),
        ]),
    ])
}

fn people() -> El {
    let find = signal(String::new());
    let role = signal(0);
    let shown = move || {
        let f = find.get().to_lowercase();
        PEOPLE.iter().copied().filter(|p| p.0.to_lowercase().contains(&f) || p.1.to_lowercase().contains(&f)).collect::<Vec<_>>()
    };
    part("People", "Search, choose, and small things that say a lot", [
        row().gap(10.0).mirror(|| theme().rtl).children([
            search_field(find).grow(),
            select(role, [(0, "Everyone"), (1, "Editors"), (2, "Guests"), (3, "Nobody")]).label("Who can see this").w(132.0),
        ]),
        col().gap(12.0).min_h(176.0).each(shown, |p| p.0, |p| {
            let (name, does, mood, says) = p.peek();
            row().align(Align::Center).gap(12.0).glide(Spring::SNAPPY).transition(Motion::FADE.scale(0.97)).mirror(|| theme().rtl).children([
                avatar(name).size(36.0, 36.0), col().grow().children([body(name).one_line(), note(does).one_line()]), badge(says, mood),
            ])
        }),
        divider(),
        line([link("Read the guide", || ()).icon(icons::OUT), col().w(4.0), row().align(Align::Center).gap(10.0).mirror(|| theme().rtl).children([note("Find anything with"), kbd("ctrl+k")])]),
    ])
}

const ACCENTS: [(&str, u32); 5] = [("Blue", 0x2F6FED), ("Teal", 0x0E9384), ("Green", 0x2E9E5B), ("Violet", 0x7A5AF0), ("Pink", 0xD6409F)];

fn swatch(name: &'static str, c: Option<Color>, accent: Signal<Option<Color>>) -> El {
    let on = move || accent.get() == c;
    // The first one stands for the look's own colour.
    let own = move || c.map_or_else(|| Fill::conic((0.5, 0.5), 0.1, &[(0.0, rgb(0xF0452A)), (0.35, rgb(0xF2B24C)), (0.65, rgb(0x2F6FED)), (1.0, rgb(0xF0452A))]), Fill::from);
    row().size(24.0, 24.0).center().radius(12.0).border(2.0, move || if on() { theme().ink } else { Color::CLEAR }).role(Role::Radio).checked(on).label(name).tooltip(name)
        .cursor(Cursor::Arrow).on_click(move || accent.set(c)).child(col().size(16.0, 16.0).radius(8.0).bg(own).spring(Spring::SNAPPY).scale(move || if on() { 1.0 } else { 0.9 }))
}

fn bar(c: Choice) -> El {
    let looks = Look::ALL.map(|l| (l, l.name()));
    let omarchy = move || c.look.get() == Look::Omarchy;
    let bar = row();
    let room = bar.measured();
    // What matters less goes first in a narrow window.
    let has = move |w: f32| { let r = room.get().0; r == 0.0 || r >= w };
    bar.align(Align::Center).gap(16.0).h(60.0).pad(18.0, 0.0).radius(20.0).smooth(0.6).mirror(|| theme().rtl).themed(|e, t| {
        let f = t.face(Part::Popup, State::default());
        e.material(t.glass).border_gradient(1.0, f.line.1, f.line.2).radius(t.radius.card).shadow(t.shadow.mix(t.shadow.a(0.0), 0.4), 8.0, 28.0);
    }).children([
        row().align(Align::Center).gap(10.0).children([
            col().size(22.0, 22.0).radius(7.0).smooth(1.0).bg(|| theme().accent.fill).center().child(text("速").font(14.0, 700.0).color(|| theme().accent.on)),
            heading("Hayai"),
        ]).visible(move || has(680.0)),
        segmented(c.look, looks).label("Look"),
        col().grow(),
        select(c.theme, installed_themes()).label("Omarchy theme").w(168.0).visible(move || omarchy() && has(560.0)),
        row().gap(3.0).role(Role::RadioGroup).label("Accent").children(std::iter::once(swatch("The look's own", None, c.accent)).chain(ACCENTS.map(|(n, a)| swatch(n, Some(rgb(a)), c.accent)))).visible(move || has(820.0)),
        segmented(c.dark, [(false, "Light"), (true, "Dark")]).label("Brightness").visible(move || !omarchy() && has(520.0)),
    ])
}

pub fn gallery(c: Choice) -> El {
    set_look(move || c.skin());
    let column = |kids: Vec<El>| col().w(0.0).min_w(330.0).grow().gap(18.0).children(kids);
    let parts = move |p: Page| {
        let all = match p {
            Page::Controls => [vec![buttons(), sound(), progress_()], vec![form(), choices(c)], vec![people(), settings(c)]],
            Page::Navigate => navigate::columns(),
            Page::Data => data::columns(),
            Page::Messages => messages::columns(),
            Page::Choosing => choosing::columns(),
            Page::Charts => charts::columns(),
            Page::Window => return row().child(window::window()).enter(Motion::FADE.up(8.0)),
        };
        row().wrap().align(Align::Start).gap(18.0).children(all.into_iter().filter(|a| !a.is_empty()).map(column)).enter(Motion::FADE.up(8.0))
    };
    // Some of the accent in the air above Hayai's own look, for the glass to play with.
    let glow = col().h(520.0).pin(Some(0.0), Some(0.0), Some(0.0), None).click_through().bg(|| {
        let t = theme();
        let a = t.accent.fill;
        let k = if t.look != Look::Hayai { 0.0 } else if t.dark { 0.17 } else { 0.13 };
        Fill::radial((0.18, 0.0), (0.62, 1.0), &[(0.0, a.a(k)), (0.5, a.a(k * 0.35)), (1.0, a.a(0.0))])
    });
    let mut root = page().shortcut("ctrl+k", open_palette).command("Dark or light", "ctrl+d", move || c.dark.update(|d| *d = !*d)).command("Right to left", "", move || c.rtl.update(|r| *r = !*r));
    for (i, (p, name)) in Page::ALL.into_iter().enumerate() {
        root = root.command(&format!("Go to {name}"), &format!("ctrl+{}", i + 1), move || c.page.set(p));
    }
    for look in Look::ALL {
        root = root.command(&format!("Look like {}", look.name()), "", move || c.look.set(look));
    }
    root.children([
        glow,
        col().fill().scroll().pad(24.0, 24.0).align(Align::Center).child(col().w(1240.0).max_w(Len::Part(1.0)).pad_each(0.0, 118.0, 0.0, 0.0).swap(c.page, parts)),
        row().pin(Some(24.0), Some(16.0), Some(24.0), None).justify(Justify::Center).child(col().grow().max_w(1240.0).gap(0.0).children([bar(c), row().scroll_x().justify(Justify::Center).pad(8.0, 8.0).child(tabs(c.page, Page::ALL).label("Pages"))])),
    ])
}

fn main() {
    let title = WindowOptions { title: "Hayai Gallery".into(), app_id: "dev.hayai.gallery".into(), width: 1300, height: 940, ..Default::default() };
    // `gallery mac` starts in that look.
    let first = std::env::args().nth(1).and_then(|n| Look::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(&n)));
    let look = first.unwrap_or_default();
    run(look.window(title), move || gallery(Choice::new(look)));
}
