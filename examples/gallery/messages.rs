//! What appears above the window: dialogs, sheets, messages, popups.
use super::{line, part};
use hayai::{*, kit::*};

fn dialogs() -> El {
    let name = signal("Holiday pictures".to_string());
    let rename = move || {
        let new = signal(name.peek());
        modal("Rename album").about("Everyone who can see the album sees the new name.").body(move || labelled("Name", text_field(new).hint("A name")))
            .ready(move || !new.get().trim().is_empty()).cancel().action("Rename", move || name.set(new.peek())).open();
    };
    let delete = move || _ = alert("Delete this album?", "The 48 pictures in it are deleted as well. This cannot be undone.").icon(icons::TRASH, Mood::Bad).cancel()
        .danger("Delete", || _ = toast("Album deleted").action("Undo", || _ = toast("It is back").mood(Mood::Good).show()).show()).open();
    part("Dialogs", "Enter, Escape and Tab do what they should", [
        body(move || format!("Album: {}", name.get())),
        line([button("Rename", rename), button("Delete", delete).danger(), button("Tell me", || _ = alert("All pictures are safe", "The last backup was made two minutes ago.").action("Good", || ()).open())]),
    ])
}

fn sheets() -> El {
    let show = |side: Side| move || {
        let (a, b, kind) = (signal(true), signal(false), signal(0));
        sheet(side, "Filter").about("Only what fits is shown.").body(move || col().gap(16.0).children([
            labelled("Kind", select(kind, [(0, "Everything"), (1, "Pictures"), (2, "Films")])), setting("Only mine", "", toggle(a)), setting("With people", "", toggle(b)),
        ])).cancel().action("Show 214", || ()).open();
    };
    part("Sheets", "From any edge", [line([button("Right", show(Side::Right)), button("Left", show(Side::Left)), button("Below", show(Side::Below))])])
}

fn messages() -> El {
    part("Messages", "They pile up, fan out under the pointer and wait while it is there", [line([
        button("Plain", || _ = toast("Moved to Archive").action("Undo", || ()).show()),
        button("Good", || _ = toast("Backup finished").about("48 pictures, 1.2 GB").mood(Mood::Good).show()),
        button("Careful", || _ = toast("Almost full").about("Less than 1 GB is left").mood(Mood::Caution).show()),
        button("Bad", || _ = toast("No connection").about("Trying again in 10 seconds").mood(Mood::Bad).seconds(None).show()),
    ])])
}

fn popups() -> El {
    let (open, width) = (signal(false), signal(40.0));
    let area = row().center().h(92.0).radius(12.0).border(1.0, || theme().line).bg(|| theme().well).child(note("Press the right button here")).context_menu(|| vec![
        item("Copy", || ()).keys("ctrl+c"), item("Paste", || ()).keys("ctrl+v"), separator(), submenu("Share", [item("By mail", || ()), item("As a link", || ())]), separator(), item("Delete", || ()).danger().icon(icons::TRASH),
    ]);
    part("Popups and menus", "They stay in the window and next to what they belong to", [
        button("Page setup", move || open.set(true)).popup(open, Side::Below, move || {
            let n = body("Margin").w(60.0);
            col().w(240.0).gap(10.0).children([heading("Page setup"), row().align(Align::Center).gap(10.0).children([n, slider(width, 0.0..=100.0, 1.0).labelled_by(n).grow()]), button("Done", move || open.set(false)).primary()])
        }),
        area,
    ])
}

pub fn columns() -> [Vec<El>; 3] {
    [vec![dialogs(), sheets()], vec![messages()], vec![popups()]]
}
