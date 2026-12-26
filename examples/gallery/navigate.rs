//! Finding the way: menus, tabs, sidebars, trees.
use super::{MAIL, line, part};
use hayai::{*, kit::*};

fn bar() -> El {
    let (wrap, zoom) = (signal(true), signal(100));
    let say = |s: &'static str| move || _ = toast(s).show();
    part("Menu bar", "Move from one menu to the next, by pointer or arrow keys. Alt+F, Alt+E and Alt+V open them", [
        menus(move || vec![
            AppMenu::new("File", [
                item("New", say("New document")).keys("ctrl+n").icon(icons::FILE), item("Open", say("Which one?")).keys("ctrl+o").icon(icons::FOLDER),
                submenu("Open recent", [item("Letters", say("Letters")), item("Budget", say("Budget")), separator(), item("Forget all", say("Forgotten")).danger()]),
                separator(), item("Print", say("Printing")).keys("ctrl+p").disabled(true),
            ]),
            AppMenu::new("Edit", [item("Undo", say("Undone")).keys("ctrl+z"), item("Redo", say("Done again")).keys("ctrl+shift+z"), separator(), item("Delete", say("Deleted")).danger().icon(icons::TRASH)]),
            AppMenu::new("View", [
                item("Wrap lines", move || wrap.update(|w| *w = !*w)).checked(wrap.get()), separator(),
                item("Zoom in", move || zoom.update(|z| *z += 10)).keys("ctrl++"), item("Zoom out", move || zoom.update(|z| *z -= 10)).keys("ctrl+-"),
            ]),
        ]).label("Menus"),
        line([
            menu_button("Sort by", move || ["Name", "Date", "Size"].map(|n| item(n, say(n))).into()), note(move || format!("{} %, lines {}", zoom.get(), if wrap.get() { "wrap" } else { "run on" })),
        ]),
    ])
}

fn documents() -> El {
    let files = signal(vec![(0, "main.rs", true), (1, "layout.rs", false), (2, "A much longer name that is cut off.rs", false), (3, "notes.md", false)]);
    let (current, next, view) = (signal(0), signal(4), signal(0));
    part("Tabs", "Drag them, close them, open more. Ctrl+Tab goes through them", [
        tabs(view, [(0, "Overview"), (1, "Activity"), (2, "Files"), (3, "Settings")]).label("Views"),
        tab_bar(current, move || files.get().into_iter().map(|(k, n, c)| tab(k, n).icon(icons::FILE).changed(c)).collect::<Vec<_>>())
            .on_close(move |k| files.update(|f| f.retain(|f| f.0 != k)))
            .on_move(move |from, to| files.update(|f| { let x = f.remove(from); f.insert(to, x) }))
            .on_new(move || {
                files.update(|f| f.push((next.peek(), "untitled", false)));
                current.set(next.peek());
                next.update(|n| *n += 1);
            }).build().label("Open files"),
    ])
}

fn way() -> El {
    let all = [("home", "Home"), ("work", "Work"), ("hayai", "Hayai"), ("src", "Source"), ("kit", "Components"), ("looks", "Looks")];
    let (deep, page, at, guests) = (signal(6usize), signal(4usize), signal(1usize), signal(2.0));
    part("Where you are", "What has no room goes into a menu", [
        breadcrumbs(move || all[..deep.get()].iter().enumerate().map(|(i, p)| (i, p.1.to_string())).collect::<Vec<_>>(), move |i| deep.set(i + 1)).label("Folder"),
        pagination(page, 24usize),
        steps(at, ["Address", "Payment", "Review"]).label("Order"),
        line([button("Back", move || at.update(|a| *a = a.saturating_sub(1))).small(), button("Next", move || at.update(|a| *a = (*a + 1).min(3))).small(), col().w(8.0), stepper(guests, 1.0..=8.0, 1.0).label("Guests"), note("guests")]),
    ])
}

fn side() -> El {
    let (page, open, unread) = (signal("inbox"), signal(true), signal(12));
    let el = sidebar(page, [
        section("", [
            entry("inbox", "Inbox").icon(MAIL).badge(move || if unread.get() > 0 { unread.get().to_string() } else { String::new() }), entry("today", "Today").icon(icons::CALENDAR).badge("3"),
            entry("files", "Files").icon(icons::FOLDER), entry("liked", "Liked").icon(icons::HEART),
        ]),
        section("Projects", [entry("hayai", "Hayai").color(rgb(0xF0452A)), entry("garden", "Garden").color(rgb(0x2E9E5B)), entry("move", "Moving house").color(rgb(0x7A5AF0))]).folds(open),
    ]).label("Sidebar").h(330.0);
    effect(move || if page.get() == "inbox" { unread.set(0) });
    part("Sidebar", "Sections, icons, badges, groups that fold", [el])
}

fn folders() -> El {
    let tree = Tree::new();
    for k in ["src", "src/kit"] {
        tree.open.update(|o| _ = o.insert(k.to_string()));
    }
    tree.chosen.set(Some("src/kit/tabs.rs".into()));
    let inside = |of: Option<&String>| {
        let file = |k: &str| leaf(k.to_string(), k.rsplit('/').next().unwrap()).icon(icons::FILE);
        let folder = |k: &str| branch(k.to_string(), k.rsplit('/').next().unwrap()).icon(icons::FOLDER);
        match of.map(|s| s.as_str()) {
            None => vec![folder("src"), folder("tests"), folder("photos").note("100,000"), file("Cargo.toml"), file("README.md")],
            Some("src") => vec![folder("src/kit"), folder("src/ui"), file("src/app.rs"), file("src/lib.rs")],
            Some("photos") => (0..100_000).map(|i| leaf(format!("photos/{i}"), format!("IMG_{i:05}.jpg")).icon(icons::FILE)).collect(),
            Some(k) => ["tabs.rs", "tree.rs", "mod.rs"].iter().map(|n| file(&format!("{k}/{n}"))).collect(),
        }
    };
    part("Tree", "Arrow keys open, close and walk. One folder holds 100,000 files", [tree_view(tree, inside).label("Files").h(300.0)])
}

fn folding() -> El {
    let (open, more) = (signal(Some(0)), signal(false));
    let words = |s: &'static str| body(s).themed(|e, t| { e.color(t.dim); });
    part("Folding", "What is below moves along", [
        accordion(open, [
            ("How long does shipping take?", words("Two to four days. We send you a link to follow the parcel as soon as it has left.")),
            ("Can I send things back?", words("Within 30 days, without giving a reason. The label is in the box.")),
            ("Do you repair things?", words("Yes, for as long as we have the parts, and that is at least ten years.")),
        ]),
        disclosure("Advanced", more, col().gap(8.0).children([checkbox(signal(true), "Use the graphics card"), checkbox(signal(false), "Write a log")])),
        line([button("Below", || ()).small(), note("moves along too")]),
    ])
}

pub fn columns() -> [Vec<El>; 3] {
    [vec![bar(), way()], vec![documents(), folding()], vec![side(), folders()]]
}
