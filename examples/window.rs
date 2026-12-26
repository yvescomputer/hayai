//! A window as each system arranges it, with a side and tools. `cargo run --example window [hayai|omarchy|mac|fluent]`

use hayai::{kit::*, *};

#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Inbox,
    Drafts,
    Archive,
}

const TRAY: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 13.500l2.600-8h10.800l2.600 8V19H4zM4 13.500h5l1 2.500h4l1-2.500h5"/></svg>"#;
const PEN: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4.500 19.500l1-4.500L16 4.500l3.500 3.500L9 18.500zM13.500 7l3.500 3.500"/></svg>"#;
const BOX: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h16v4H4zM5.500 9v10h13V9M10 13h4"/></svg>"#;

pub fn window() -> El {
    let place = signal(Place::Inbox);
    let name = move || match place.get() {
        Place::Inbox => "Inbox",
        Place::Drafts => "Drafts",
        Place::Archive => "Archive",
    };
    let side = sidebar(place, [
        section("Mailboxes", [entry(Place::Inbox, "Inbox").icon(TRAY).badge("3"), entry(Place::Drafts, "Drafts").icon(PEN), entry(Place::Archive, "Archive").icon(BOX)]),
    ]);
    let letter = |from: &str, words: &str, when: &str| {
        row().gap(12.0).align(Align::Center).children([avatar(from), col().grow().gap(1.0).children([body(from), note(words)]), note(when)])
    };
    let letters = card([
        letter("Aiko Tanaka", "The new corners are in, have a look when you can", "9:41"),
        divider(),
        letter("Hugo Moreau", "Rendering at 240 again after the last change", "8:15"),
        divider(),
        letter("Ines Okafor", "Fonts for the invitation", "Yesterday"),
    ]);
    let content = col().pad(24.0, 20.0).gap(14.0).children([
        title(name), letters, row().gap(10.0).children([button("Reply", || ()).primary(), button("Archive", || ())]),
    ]);
    app_window("Mail", side, [tools([icon_button(icons::PLUS, "New", || ()), icon_button(icons::TRASH, "Delete", || ())]), tools([icon_button(icons::SEARCH, "Search", || ())])], content)
}

#[allow(dead_code)]
fn main() {
    let look = std::env::args().nth(1).and_then(|n| Look::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(&n))).unwrap_or(Look::native());
    let options = WindowOptions { title: "Mail".into(), app_id: "dev.hayai.window".into(), width: 900, height: 560, min_size: Some((640, 400)), ..Default::default() };
    hayai::run(look.app_window(options), move || {
        set_look(look);
        window()
    });
}
