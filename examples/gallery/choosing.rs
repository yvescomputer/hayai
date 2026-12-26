//! Days, times, colours, files, and showing people around.
use super::{line, part};
use hayai::{*, kit::*};

fn dates() -> El {
    let (day, time) = (signal(Date::new(2026, 12, 26)), signal(Time::new(9, 30)));
    part("Dates and times", "Type them, step them with the arrow keys, or open the calendar", [
        line([labelled("Day", date_field(day)), labelled("Time", time_field(time))]),
        note(move || match (day.get(), time.get()) { (Some(d), Some(t)) => format!("{d} at {t}"), _ => "Not complete yet".into() }).tabular(),
    ])
}
fn calendars() -> El {
    let trip = signal(Date::new(2026, 12, 9).zip(Date::new(2026, 12, 18)));
    part("Calendar", "One day or several. Page Up and Page Down go by months", [
        range_calendar(trip, |d| d.weekday() < 6), note(move || trip.get().map_or(String::new(), |(a, b)| format!("{a} to {b}, no Sundays to start or end"))).tabular(),
    ])
}
fn colours() -> El {
    let c = signal(rgb(0xE8623A));
    part("Colour", "By eye, or by its code", [color_picker(c, true), line([color_well(c, true), note("The same, behind a button")])])
}
fn files() -> El {
    let got = signal(String::new());
    part("Files", "From the file manager, or with a click", [
        drop_zone("Drop pictures here", "or click to choose some", move |f| got.set(format!("{} files", f.len()))), note(move || got.get()).visible(move || !got.get().is_empty()),
    ])
}
fn nothing() -> El {
    part("Nothing yet", "Says what belongs here and how to get it", [empty(icons::HEART, "Nothing liked yet", "What you like will be here, on all your devices.").child(button("Look around", || ()).primary())])
}
fn people() -> El {
    let team = || ["Aiko Tanaka", "Hugo Moreau", "Ines Okafor", "Theo Lindqvist", "Mara Silva", "Luca Haddad", "Noor Novak"].map(String::from).to_vec();
    part("Groups", "Names with pictures in them work too", [line([avatars(team, 4), avatars(|| vec!["👩‍🚀 Mission".into(), "🇯🇵 Tokyo".into(), "Élodie".into()], 5)])])
}
fn around() -> El {
    let (a, b, c) = (button("New", || ()).icon(icons::PLUS), search_field(signal(String::new())).w(150.0), icon_button(icons::HEART, "Like", || ()));
    part("Showing around", "One thing after the other in the light", [
        line([a, b, c]),
        line([button("Start the tour", move || tour([stop(a, "Start here", "This makes a new document."), stop(b, "Find it again", "By its name, or by what is in it."), stop(c, "Keep it close", "What you like is always at the top.").side(Side::Above)], || ())).primary(),
            button("All commands", open_palette), kbd("ctrl+k")]),
    ])
}

pub fn columns() -> [Vec<El>; 3] {
    [vec![dates(), calendars()], vec![colours(), files()], vec![around(), people(), nothing()]]
}
