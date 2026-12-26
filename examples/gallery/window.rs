//! A whole window made of the kit: title bar, menus, sidebar, tools, a table.
use super::MAIL;
use hayai::{*, kit::*};

pub fn window() -> El {
    let (width, open, page, picked, find) = (signal(200.0f32), signal(true), signal("inbox"), Selection::many(), signal(String::new()));
    picked.set([1]);
    let say = |s: &'static str| move || _ = toast(s).show();
    let bar = title_bar([
        icon_button(SIDE, "Sidebar", move || open.update(|o| *o = !*o)), heading("Letters"), col().grow(), search_field(find).w(180.0),
    ]);
    let side = sidebar(page, [
        section("", [entry("inbox", "Inbox").icon(MAIL).badge("12"), entry("today", "Today").icon(icons::CALENDAR), entry("files", "Files").icon(icons::FOLDER)]),
        section("People", [entry("aiko", "Aiko").color(rgb(0xF0452A)), entry("hugo", "Hugo").color(rgb(0x2E9E5B))]),
    ]).label("Places");
    let tools = toolbar([
        icon_button(icons::PLUS, "New", say("New")), divider(), icon_button(icons::FOLDER, "Move", say("Moved")), icon_button(icons::HEART, "Like", say("Liked")), icon_button(icons::UPLOAD, "Send", say("Sent")),
        divider(), icon_button(icons::TRASH, "Delete", say("Deleted")), col().grow(), menu_button("Sort", || ["Newest", "Oldest", "From"].map(|n| item(n, || ())).into()).small(),
    ]).label("Tools").pad(8.0, 2.0);
    let rows = data_table(400usize, [
        column("From", 130.0, |i| body(["Aiko", "Hugo", "Ines", "Theo"][i % 4]).one_line()).sortable(),
        column("About", 240.0, |i| body(["Lunch on Friday?", "The new pictures", "Re: rent", "Your ticket", "Hello from Oslo"][i % 5]).one_line()).grow(1.0),
        column("When", 90.0, |i| note(format!("{}:{:02}", 8 + i % 12, i * 7 % 60)).tabular()).align(1.0),
    ]).choose(picked).build().label("Letters").grow();
    let main = col().grow().children([tools, divider(), rows]);
    let line = || divider();
    frame(col().grow().children([bar, line(), split_view(width, open, side, main).grow()])).h(560.0).grow().w(0.0).bg(|| theme().surface)
}
const SIDE: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><rect x="3.500" y="5" width="17" height="14" rx="3"/><path d="M9.500 5v14"/></svg>"#;
