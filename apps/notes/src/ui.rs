//! The window: folders and tags at the side, the notes of one of them, and the note that is open.

use crate::{
    capture::{self, INBOX, capture, style},
    live::*,
    note::{Id, Note, Query, folder_of, name_of},
    prefs::Prefs,
    store::{Place, Said, Store},
};
use hayai::{kit::*, *};
use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc, time::{Duration, SystemTime}};

/// Notes on their way to another folder.
struct Dragged(Vec<Id>);

/// What is shown right now. The search is in it so that both change at once.
#[derive(Clone, PartialEq, Default)]
struct Shown {
    ids: Rc<Vec<Id>>,
    query: Rc<Query>,
}

#[derive(Clone, Copy)]
pub struct View {
    store: Store,
    prefs: Prefs,
    place: Signal<Place>,
    find: Signal<String>,
    shown: Signal<Shown>,
    picked: Selection,
    /// The note in the editor.
    current: Signal<Option<Id>>,
    /// Its editor.
    pen: Signal<Option<El>>,
    /// The list and the search field, to give them the keyboard.
    list: Signal<Option<El>>,
    field: Signal<Option<El>>,
    /// There is no room for list and text next to each other.
    narrow: Signal<bool>,
    /// The text is in front in that case.
    reading: Signal<bool>,
    /// A note to choose as soon as the list has it.
    wanted: Signal<Option<Id>>,
    /// The next note that opens gets the keyboard.
    write: Signal<bool>,
}

const PEN: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5H7.500A2.500 2.500 0 0 0 5 7.500v9A2.500 2.500 0 0 0 7.500 19h9a2.500 2.500 0 0 0 2.500-2.500V12M10 14l.500-3L18 3.500l2.500 2.500L13 13.500z"/></svg>"#;
const NOTES: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M7 4h10a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM9 9h6M9 13h6M9 16.500h3"/></svg>"#;
const TAG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.500 4.500l-2 15M16.500 4.500l-2 15M5 9.500h15M4 14.500h15"/></svg>"#;
const TRAY: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 13.500l2.600-8h10.800l2.600 8V19H4zM4 13.500h5l1 2.500h4l1-2.500h5"/></svg>"#;

/// The window for all notes, as large as it was the last time.
pub fn window(look: Look, memory: &Memory) -> WindowOptions {
    memory.window("notes", look.app_window(WindowOptions { title: "Notes".into(), app_id: "hayai-notes".into(), width: 1180, height: 760, min_size: Some((360, 360)), ..Default::default() }))
}

pub fn notes(store: Store, prefs: Prefs, memory: Memory) -> El {
    memory.keep_window("notes");
    let place = signal(Place::load(&memory.get::<String>("place").unwrap_or_default()));
    let shown = signal(Shown::default());
    let v = View {
        store, prefs, place, shown, find: signal(String::new()), current: signal(None), pen: signal(None), list: signal(None), field: signal(None), narrow: signal(false),
        reading: signal(false), write: signal(false), wanted: signal(None), picked: Selection::many().follow(move || shown.with(|s| s.ids.clone())),
    };
    let last = memory.get::<String>("open").and_then(|p| store.id_of(&p));
    v.keep_up(last);
    let m = memory.clone();
    effect(move || {
        m.set("place", &v.place.with(Place::save));
        if let Some(n) = v.current.get().and_then(|i| store.note(i)) {
            m.set("open", &n.path.to_string());
        }
    });
    effect(move || if let Some(s) = store.said.get() { v.say(s) });

    let wide = memory.signal("list", || 300.0f32);
    let content = col();
    let room = content.measured();
    effect(move || { let w = room.get().0; if w > 0.0 { v.narrow.set(w < 560.0) } });
    content.swap(v.narrow, move |narrow| if narrow {
        col().grow().swap(v.reading, move |r| if r { v.page().grow() } else { v.notes().grow() })
    } else {
        split_view(wide, signal(true), v.notes(), v.page()).grow()
    });

    let back = back_button(move || v.narrow.get() && v.reading.get(), move || v.reading.set(false));
    let more = icon_button(icons::MORE, "More", || ()).menu(move || v.more());
    let new = icon_button(PEN, "New note", move || v.new_note());
    let title = move || v.place.with(Place::name);
    let m = memory;
    app_window(title, v.side(), [back, tools([new, more])], content.grow())
        .command("New note", "ctrl+n", move || v.new_note())
        .command("New quick note", "ctrl+shift+n", move || v.quick(&m))
        .command("Search", "ctrl+f", move || v.search())
        .command("New folder", "", move || v.ask_folder(None, ""))
        .command("Show all notes", "", move || v.go(Place::All))
        .command("Light or dark", "ctrl+shift+d", move || prefs.flip())
        .command("Larger letters", "ctrl+=", move || prefs.resize(1.0))
        .command("Smaller letters", "ctrl+-", move || prefs.resize(-1.0))
        .shortcut("ctrl+k", move || v.palette()).shortcut("ctrl+p", move || v.palette())
}

impl View {
    /// List, choice and editor follow each other from here on.
    fn keep_up(self, last: Option<Id>) {
        let v = self;
        let query = memo(move || Rc::new(v.find.with(|f| Query::new(f))));
        let (round, before) = (Rc::new(Cell::new(0u64)), Cell::new(None));
        effect(move || {
            let (place, q) = (v.place.get(), query.get());
            round.set(round.get() + 1);
            if !q.is_empty() {
                let (r, now) = (round.clone(), round.get());
                return v.store.find(place, (*q).clone(), move |ids| if r.get() == now { v.shown.set(Shown { ids, query: q }) });
            }
            let ids = v.store.list(&place);
            v.shown.set(Shown { ids: ids.clone(), query: q });
            // Nothing is known yet at the very first start.
            if ids.is_empty() && !v.store.ready.get() {
                return;
            }
            // Another place shows its newest note, unless the one that is open is there as well.
            if before.replace(Some(place.clone())).is_none_or(|b| b != place) {
                untrack(|| {
                    let id = v.current.peek().or(last).filter(|i| ids.contains(i)).or(ids.first().copied());
                    match id {
                        Some(i) => v.pick(i),
                        None => v.show(None),
                    }
                });
            }
        });
        effect(move || {
            let (id, ids) = (v.wanted.get(), v.shown.with(|s| s.ids.clone()));
            if let Some(id) = id.filter(|i| ids.contains(i)) {
                v.wanted.set(None);
                untrack(|| v.pick(id));
            }
        });
        // One that is chosen is the one that is open.
        effect(move || if let [one] = v.picked.rows()[..] {
            untrack(|| if let Some(id) = v.shown.with(|s| s.ids.get(one).copied()) { v.show(Some(id)) })
        });
        // One that is gone makes room for the next.
        let at = Cell::new(0);
        effect(move || {
            let ids = v.shown.with(|s| s.ids.clone());
            untrack(|| match v.current.peek() {
                Some(id) => match ids.iter().position(|i| *i == id) {
                    Some(i) => {
                        at.set(i);
                        // It was not in the list for a while.
                        if v.picked.is_empty() {
                            v.picked.set([i]);
                        }
                    }
                    None if v.store.peek(id).is_none() => match ids.get(at.get().min(ids.len().max(1) - 1)) {
                        Some(next) => v.pick(*next),
                        None => v.show(None),
                    },
                    None => {}
                },
                None => {}
            });
        });
    }
    fn show(self, id: Option<Id>) {
        let old = self.current.peek();
        if old == id {
            return;
        }
        self.current.set(id);
        if let Some(o) = old {
            self.store.leave(o);
        }
    }
    /// Chooses a note in the list, which opens it.
    fn pick(self, id: Id) {
        let row = self.shown.with(|s| s.ids.iter().position(|i| *i == id));
        self.picked.set(row);
        self.show(Some(id));
        if let (Some(l), Some(r)) = (self.list.peek(), row) {
            l.show_row(r);
        }
    }
    fn go(self, p: Place) {
        self.find.set(String::new());
        self.place.set(p);
        self.reading.set(false);
    }
    /// The keyboard to the editor, now or as soon as it is there.
    fn start_writing(self) {
        self.reading.set(true);
        self.write.set(true);
        // After what is about to open.
        after(Duration::ZERO, move || if let Some(p) = self.pen.peek().filter(|_| self.write.peek()) {
            p.focus();
            self.write.set(false);
        });
    }
    fn new_note(self) {
        self.find.set(String::new());
        self.write.set(true);
        self.reading.set(true);
        let id = self.store.new_note(&self.place.peek());
        self.wanted.set(Some(id));
    }
    fn search(self) {
        self.reading.set(false);
        if let Some(f) = self.field.peek() {
            f.focus();
            f.editing().run(EditCommand::SelectAll);
        }
    }
    fn quick(self, m: &Memory) {
        let (root, m, prefs) = (self.store.root.clone(), m.clone(), self.prefs);
        open_window(capture::window(theme().look), move || capture(root, prefs, m, |_| ()));
    }
    fn wrap(self, mark: &str) {
        if let Some(p) = self.pen.peek().filter(|p| p.is_focused()) {
            wrap(&p.editing(), mark);
        }
    }
    /// Everything the app can do, and every note by its title.
    fn palette(self) {
        let v = self;
        open_palette_with(move |want| {
            let open = |n: Arc<Note>| Command::new(&*n.title.clone(), n.clone().folder(), move || if let Some(id) = v.store.id_of(&n.path) {
                if !v.shown.with(|s| s.ids.contains(&id)) {
                    v.go(Place::All);
                }
                v.wanted.set(Some(id));
                v.start_writing();
            });
            if want.trim().is_empty() { vec![] } else { v.store.named(want, 50).into_iter().map(open).collect() }
        });
    }
    fn chosen(self) -> Vec<Id> {
        let rows = untrack(|| self.picked.rows());
        self.shown.with(|s| rows.into_iter().filter_map(|r| s.ids.get(r).copied()).collect())
    }
    fn delete(self) {
        let ids = self.chosen();
        self.store.remove(&if ids.is_empty() { self.current.peek().into_iter().collect() } else { ids });
    }
    fn say(self, s: Said) {
        let short = |p: &str| name_of(p).trim_end_matches(".md").to_string();
        match s {
            Said::Failed(s) => _ = toast(s).mood(Mood::Bad).seconds(10.0).show(),
            Said::Both(p, o) => _ = toast(format!("“{}” was changed by another program as well", short(&p))).about(format!("The other text is in “{}”.", short(&o))).mood(Mood::Caution).seconds(None).show(),
            Said::Removed(all) => {
                let words = if let [one] = &all[..] { format!("Deleted “{}”", short(&one.1)) } else { format!("Deleted {} notes", all.len()) };
                let store = self.store;
                toast(words).icon(icons::TRASH).action("Undo", move || store.restore(all.clone())).show();
            }
        }
    }

    // ---- The side ----

    fn side(self) -> El {
        let v = self;
        let counts = memo(move || Rc::new(v.store.counts()));
        let number = |n: usize| if n == 0 { String::new() } else { grouped(n) };
        let folders = move || v.store.folders.with(|all| all.iter().map(|f| {
            let (path, name) = (f.clone(), name_of(f).to_string());
            let (a, b, c) = (path.clone(), path.clone(), path.clone());
            entry(Place::Folder(path.clone()), name.clone()).icon(if **f == *INBOX { TRAY } else { icons::FOLDER }).depth(f.matches('/').count())
                .badge(move || number(counts.with(|n| n.0.get(&a).copied().unwrap_or(0))))
                .takes(move |d: &Dragged| v.store.move_notes(&d.0, &b))
                .with(move |line| {
                    let (go, menu) = (c.clone(), c.clone());
                    line.command(&format!("Go to {name}"), "", move || v.go(Place::Folder(go.clone()))).context_menu(move || v.folder_menu(menu.clone()))
                })
        }).collect::<Vec<_>>());
        let tags = move || {
            // The ones that are used most, by name.
            let mut all: Vec<(Arc<str>, usize)> = counts.with(|n| n.1.iter().map(|t| (t.0.clone(), *t.1)).collect());
            all.sort_by_key(|t| std::cmp::Reverse(t.1));
            all.truncate(24);
            all.sort();
            all.into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        let tags = memo(tags);
        let tags = move || tags.get().into_iter().map(|t| {
            let (a, b, name) = (t.clone(), t.clone(), t.to_string());
            entry(Place::Tag(t), name.clone()).icon(TAG).badge(move || number(counts.with(|n| n.1.get(&a).copied().unwrap_or(0))))
                .with(move |line| { let b = b.clone(); line.command(&format!("Go to #{name}"), "", move || v.go(Place::Tag(b.clone()))) })
        }).collect::<Vec<_>>();
        let all = entry(Place::All, "All notes").icon(NOTES).badge(move || number(counts.with(|n| n.2))).takes(move |d: &Dragged| v.store.move_notes(&d.0, ""));
        let add = icon_button(icons::PLUS, "New folder", move || v.ask_folder(None, ""));
        sidebar(v.place, [section("", [all]), live_section("Folders", folders).tool(add), live_section("Tags", tags)]).label("Places").grow()
    }
    fn folder_menu(self, path: Arc<str>) -> Vec<AppMenuItem> {
        let (v, a, b, c, d) = (self, path.clone(), path.clone(), path.clone(), path);
        vec![
            item("New note in here", move || { v.go(Place::Folder(a.clone())); v.new_note() }), item("New folder in here", move || v.ask_folder(None, &b)),
            separator(), item("Rename", move || v.ask_folder(Some(c.clone()), folder_of(&c))), item("Delete", move || v.store.remove_folder(&d)).danger(),
        ]
    }
    /// Asks for the name of a new folder in `inside`, or of one that exists.
    fn ask_folder(self, old: Option<Arc<str>>, inside: &str) {
        let (store, inside, place) = (self.store, inside.to_string(), self.place);
        let name = signal(old.as_deref().map_or(String::new(), |o| name_of(o).into()));
        let clean = move || crate::note::file_name(&name.get());
        let fits = move || !name.with(|n| n.trim().is_empty());
        let act = if old.is_some() { "Rename" } else { "Create" };
        let title = match (&old, inside.is_empty()) {
            (Some(o), _) => format!("Another name for “{}”", name_of(o)),
            (None, true) => "New folder".into(),
            (None, false) => format!("New folder in “{}”", name_of(&inside)),
        };
        modal(title).width(380.0).body(move || {
            let f = text_field(name).label("Name").hint("Name").autofocus();
            f.editing().run(EditCommand::SelectAll);
            f
        }).cancel().action(act, move || {
            let path = crate::disk::join(&inside, &untrack(clean));
            match &old {
                None => {
                    store.new_folder(&path);
                    place.set(Place::Folder(path.into()));
                }
                Some(o) => {
                    store.rename_folder(o, &path);
                    if place.peek() == Place::Folder(o.clone()) {
                        place.set(Place::Folder(path.into()));
                    }
                }
            }
        }).ready(fits).open();
    }
    fn more(self) -> Vec<AppMenuItem> {
        let v = self;
        let mut all = vec![item("Commands and notes", move || v.palette()).keys("ctrl+k"), separator()];
        all.extend(v.prefs.menu());
        all.extend([separator(), item("Open the folder", move || v.store.root.to_str().map_or((), |p| open_url(p)())), item("Delete this note", move || v.delete()).danger().disabled(v.current.peek().is_none())]);
        all
    }

    // ---- The list ----

    fn notes(self) -> El {
        let v = self;
        let field = search_field(v.find).hint("Search").label("Search");
        v.field.set(Some(field));
        field.on_key(move |k| {
            if k.mods != Mods::default() || !matches!(k.key, Key::Down | Key::Enter) || v.shown.with(|s| s.ids.is_empty()) {
                return false;
            }
            if k.down {
                let id = v.shown.with(|s| s.ids[0]);
                v.pick(id);
                match k.key {
                    Key::Enter => v.start_writing(),
                    _ => if let Some(l) = v.list.peek() { l.focus_row(0) },
                }
            }
            true
        });
        let today = memo(move || { v.store.note(0); Date::today() });
        let count = memo(move || v.shown.with(|s| s.ids.len()));
        let list = select_list(count, v.picked.on_open(move |_| v.start_writing()).on_click(move |_| v.reading.set(true)), move |i| v.row(i, today)).row_height(76.0).label("Notes");
        v.list.set(Some(list));
        list.on_key(move |k| {
            let del = matches!(k.key, Key::Delete | Key::Backspace) && !k.mods.shift;
            if del && k.down {
                v.delete();
            }
            del
        });
        let nothing = move || count.get() == 0;
        let some = memo(move || v.shown.with(|s| s.query.is_empty()));
        let blank = move || if some.get() {
            empty(NOTES, "Nothing here yet", "Notes you write will be here.").child(button("New note", move || v.new_note()).primary())
        } else {
            empty(icons::SEARCH, "Nothing found", "All words have to be in a note. #tag looks for a tag.")
        };
        let found = note(move || format!("{} found", grouped(count.get()))).tabular().pad_each(20.0, 6.0, 16.0, 0.0).visible(move || !some.get() && !nothing());
        col().children([
            row().pad_each(12.0, 10.0, 12.0, 4.0).child(field.grow()),
            found,
            col().grow().children([list.grow().visible(move || !nothing())]).child_if(nothing, move || blank().fill()),
        ])
    }
    fn row(self, i: usize, today: Signal<Date>) -> El {
        let v = self;
        let id = memo(move || v.shown.with(|s| s.ids.get(i).copied()));
        let it = memo(move || id.get().and_then(|i| v.store.note(i)));
        let of = move |f: fn(&Note) -> &str| move || it.with(|n| n.as_ref().map_or(String::new(), |n| f(n).to_string()));
        let when = move || it.with(|n| n.as_ref().map_or(String::new(), |n| when(n.time(), today.get())));
        let name = rich(move || {
            let (t, title) = (theme(), of(|n| &n.title)());
            let marks = v.shown.with(|s| s.query.marks(&title));
            marked(&title, &marks, &t)
        });
        // Words around what was found, or else how it begins.
        let found = memo(move || id.get().and_then(|i| { let s = v.shown.get(); it.with(|_| ()); if s.query.words.is_empty() { None } else { v.store.snippet(i, &s.query) } }));
        let words = rich(move || match found.get() {
            Some((s, marks)) => marked(&s, &marks, &theme()),
            None => Rich::new().text(&of(|n| &n.preview)()),
        });
        let on = move || v.picked.has(i);
        let ink = move |soft: bool| { let t = theme(); let i = t.face(Part::Item, State { on: on(), ..Default::default() }).ink; if soft { if i == t.ink { t.dim } else { i.a(0.78) } } else { i } };
        let el = col().gap(2.0).children([
            row().align(Align::Center).gap(8.0).children([
                name.themed(|e, t| _ = e.font(t.text.control.size, 620.0).family(t.font)).color(move || ink(false)).one_line().grow(),
                note(when).color(move || ink(true)).one_line().shrink(0.0),
            ]),
            words.themed(|e, t| _ = e.font(t.text.note.size.max(12.0), 400.0).line_height(1.4).family(t.font)).color(move || ink(true)).max_lines(2),
        ]);
        el.label(of(|n| &n.title));
        let what = move || {
            let (all, own) = (v.chosen(), id.peek());
            if own.is_some_and(|o| all.contains(&o)) { all } else { own.into_iter().collect() }
        };
        el.drag_source(move || Dragged(what()), move || {
            let n = what().len();
            let words = if n > 1 { format!("{n} notes") } else { it.with(|n| n.as_ref().map_or(String::new(), |n| n.title.to_string())) };
            let el = row().align(Align::Center).gap(8.0).pad(12.0, 8.0).radius(10.0).max_w(260.0);
            el.bg(theme().raised).border(1.0, theme().line).shadow(theme().shadow, 8.0, 24.0).children([icon(NOTES).size(16.0, 16.0).color(theme().accent.ink), body(words).one_line()])
        });
        el.context_menu(move || {
            let ids = what();
            let (a, b) = (ids.clone(), ids);
            let to: Vec<AppMenuItem> = std::iter::once("".into()).chain(v.store.folders.with(|f| f.to_vec())).map(|f: Arc<str>| {
                let ids = a.clone();
                item(if f.is_empty() { "No folder".into() } else { f.replace('/', " / ") }, move || v.store.move_notes(&ids, &f))
            }).collect();
            vec![item("Open", move || v.start_writing()), submenu("Move to", to), separator(), item("Delete", move || v.store.remove(&b)).danger()]
        });
        el.align_self(Align::Stretch).pad_each(0.0, 11.0, 0.0, 0.0)
    }

    // ---- The note ----

    fn page(self) -> El {
        let v = self;
        // Several, one, or none.
        let what = memo(move || { let n = v.picked.len(); if n > 1 { Err(n) } else { Ok(v.current.get()) } });
        col().swap(what, move |w| match w {
            Err(n) => empty(NOTES, format!("{} notes", grouped(n)), "Drag them to a folder, or").child(button("Delete them", move || v.delete()).danger()).grow().command("Delete these notes", "ctrl+backspace", move || v.delete()),
            Ok(None) => empty(PEN, "No note is open", "Choose one, or write a new one.").child(button("New note", move || v.new_note()).primary()).grow(),
            Ok(Some(id)) => v.writing(id),
        }.grow())
    }
    fn writing(self, id: Id) -> El {
        let v = self;
        let Some(buffer) = untrack(|| v.store.open(id)) else {
            if !v.store.ready.peek() {
                return col();
            }
            return empty(icons::WARN, "It cannot be read", "The file may be gone, or not be yours to read.");
        };
        let pen = markdown_editor(&buffer).label("Note").hint("Write something");
        let room = pen.measured();
        // Lines stay short enough to be read, in the middle of the room there is.
        style(pen, v.prefs, move || {
            let (w, size) = (room.get().0, v.prefs.size.get());
            let x = ((w - size * 44.0) / 2.0).max(if w < 520.0 { 26.0 } else { 48.0 });
            (x, 30.0, x, 90.0)
        });
        let e = pen.editing();
        let q = v.shown.with(|s| s.query.words.first().cloned());
        if let Some(q) = q {
            e.find(Find::new(q));
        }
        effect(move || {
            let t = theme();
            pen.find_colors(t.accent.soft, t.accent.soft);
        });
        v.pen.set(Some(pen));
        on_cleanup(move || if v.pen.peek() == Some(pen) { v.pen.set(None) });
        if v.write.peek() {
            v.write.set(false);
            // A new one waits for its title.
            if &*buffer.peek().line(0).trim_end_matches('\n') == "# " {
                e.select(2..2);
            }
            pen.autofocus();
        }
        let (path, b) = (memo(move || v.store.note(id).map(|n| n.path.clone())), buffer.clone());
        let place = move || path.get().map_or(String::new(), |p| if folder_of(&p).is_empty() { "No folder".into() } else { folder_of(&p).replace('/', " / ") });
        let words = memo(move || {
            let t = b.text();
            // Counting a book on every key would be felt.
            if t.len() > 300_000 { return format!("{:.1} MB", t.len() as f32 / 1e6) }
            let n: usize = { let s = crate::note::text_of(&t); s.split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).count() };
            if n == 1 { "1 word".into() } else { format!("{} words", grouped(n)) }
        });
        let saved = move || if v.store.is_saved(id) { "Saved".into() } else { "Saving".to_string() };
        let foot = row().align(Align::Center).gap(14.0).pad(18.0, 0.0).h(32.0).shrink(0.0).children([note(place).one_line().grow(), note(words).tabular().shrink(0.0), note(saved).min_w(42.0).shrink(0.0)]);
        col().children([pen.grow(), divider(), foot])
            .command("Delete this note", "ctrl+backspace", move || v.delete())
            .command("Bold", "ctrl+b", move || v.wrap("**"))
            .command("Italic", "ctrl+i", move || v.wrap("*"))
            .command("Strike through", "ctrl+shift+x", move || v.wrap("~~"))
            .command("Highlight", "ctrl+shift+h", move || v.wrap("=="))
            .command("Code", "ctrl+e", move || v.wrap("`"))
            .command("Tick or make a task", "ctrl+enter", move || if let Some(p) = v.pen.peek() { let e = p.editing(); tick(&e, untrack(|| e.cursor())) })
    }
}

/// A text with some places in it that stand out.
fn marked(s: &str, marks: &[Range<usize>], t: &Tokens) -> Rich {
    let (mut out, mut at) = (Rich::new(), 0);
    let strong = SpanStyle { background: Some(t.accent.soft), color: Some(t.accent.ink), weight: Some(620.0), radius: 3.0, ..Default::default() };
    for m in marks {
        out = out.text(&s[at..m.start]).span(&s[m.clone()], strong);
        at = m.end;
    }
    out.text(&s[at..])
}
/// 12345 as 12,345.
pub fn grouped(n: usize) -> String {
    let s = n.to_string();
    s.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(",")
}
/// When something was changed, as short as it can be said.
fn when(t: SystemTime, today: Date) -> String {
    let (d, time) = local_time(t);
    let month = |d: Date| &theme().names.months[d.month() as usize - 1][..3];
    match today.number() - d.number() {
        ..=0 => time.to_string(),
        1 => "Yesterday".into(),
        2..=6 => theme().names.weekdays[d.weekday() as usize].into(),
        _ if d.year() == today.year() => format!("{} {}", d.day(), month(d)),
        _ => format!("{} {}", month(d), d.year()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Start;
    use hayai::testing::TestApp;
    use std::{fs, path::PathBuf};

    struct Test {
        app: TestApp,
        at: PathBuf,
        store: Store,
    }
    impl Drop for Test {
        fn drop(&mut self) {
            // Otherwise what still waits to be saved brings the folder back.
            self.store.finish();
            _ = fs::remove_dir_all(&self.at);
        }
    }
    impl Test {
        fn new(name: &str, size: (f32, f32), files: &[(&str, &str)]) -> Test {
            let at = std::env::temp_dir().join(format!("hayai-notes-ui-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&at);
            for (i, (p, text)) in files.iter().enumerate() {
                let p = at.join("notes").join(p);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(&p, text).unwrap();
                fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3600 * (1 + i as u64))).unwrap();
            }
            let (root, mut store) = (at.clone(), None);
            let app = TestApp::new(size.0, size.1, || {
                let s = Store::new(Start::with(root.join("notes"), root.join("index")));
                store = Some(s);
                let m = Memory::open(root.join("state.json"));
                m.set("look", &"Hayai".to_string());
                let prefs = Prefs::new(&m);
                set_look(move || prefs.skin());
                notes(s, prefs, m)
            });
            let mut t = Test { app, at, store: store.unwrap() };
            t.until(|t| t.store.ready.peek());
            t.app.settle();
            t
        }
        fn until(&mut self, f: impl Fn(&Test) -> bool) {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while !f(self) {
                assert!(std::time::Instant::now() < end, "it never happened\n{}", self.app.tree());
                std::thread::sleep(Duration::from_millis(3));
                self.app.advance_ms(4);
            }
        }
        fn read(&self, p: &str) -> String {
            fs::read_to_string(self.at.join("notes").join(p)).unwrap_or_default()
        }
        fn pen(&self) -> El {
            self.app.get_role(Role::TextInput, "Note")
        }
        fn text(&self) -> String {
            crate::note::text_of(&self.pen().editing().buffer().peek())
        }
        fn rows(&self) -> Vec<String> {
            self.app.elements().iter().filter(|e| e.role == Role::ListItem && e.bounds.x > 150.0).filter_map(|e| Some(e.name.split('\n').next()?.to_string())).collect()
        }
    }
    const THREE: &[(&str, &str)] = &[("Tea.md", "# Tea\ngreen and black\n"), ("Work/Plan.md", "# Plan\nfor the week #later\n"), ("Work/In/Deep.md", "# Deep\nblack water\n")];

    #[test]
    fn a_note_from_the_first_key_to_the_file() {
        let mut t = Test::new("write", (1000.0, 700.0), THREE);
        assert_eq!(t.text(), THREE[0].1, "the newest one is open");
        t.app.keys("ctrl+n");
        t.app.settle();
        assert!(t.pen().is_focused());
        t.app.type_text("Soup");
        t.app.keys("enter");
        t.app.type_text("- salt");
        t.app.keys("enter");
        t.app.type_text("pepper");
        assert_eq!(t.text(), "# Soup\n- salt\n- pepper");
        // Its file is named when another one is opened.
        t.app.click(t.app.get("Tea"));
        t.until(|t| t.read("Soup.md") == "# Soup\n- salt\n- pepper");
        assert_eq!(t.text(), THREE[0].1);
        t.app.click(t.app.get("Soup"));
        t.app.settle();
        assert_eq!(t.text(), "# Soup\n- salt\n- pepper");
        t.app.assert_accessible();
    }

    #[test]
    fn a_quick_note_waits_until_it_is_saved() {
        let at = std::env::temp_dir().join(format!("hayai-notes-ui-quick-{}", std::process::id()));
        _ = fs::remove_dir_all(&at);
        let done = Rc::new(std::cell::RefCell::new(None));
        let open = || {
            let (root, m, done) = (at.join("notes"), Memory::open(at.join("quick.json")), done.clone());
            TestApp::new(480.0, 300.0, move || {
                let prefs = Prefs::new(&m);
                capture(root, prefs, m, move |p| *done.borrow_mut() = Some(p))
            })
        };
        let mut a = open();
        a.keys("ctrl+enter");
        a.type_text("Call the baker");
        a.settle();
        a.assert_accessible();
        let wait = |a: &mut TestApp, f: &dyn Fn() -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while !f() {
                assert!(std::time::Instant::now() < end, "it never happened");
                std::thread::sleep(Duration::from_millis(3));
                a.advance_ms(16);
            }
        };
        wait(&mut a, &|| fs::read_to_string(at.join("quick.json")).is_ok_and(|s| s.contains("Call the baker")));
        drop(a);
        // Opened again, what was not saved is still there.
        let mut a = open();
        assert_eq!(crate::note::text_of(&a.get_role(Role::TextInput, "Quick note").editing().buffer().peek()), "Call the baker");
        a.keys("ctrl+enter");
        wait(&mut a, &|| done.borrow().is_some());
        assert_eq!(fs::read_to_string(at.join("notes/Inbox/Call the baker.md")).unwrap(), "Call the baker");
        assert_eq!(fs::read_dir(at.join("notes/Inbox")).unwrap().count(), 1, "nothing was saved before there was something");
        _ = fs::remove_dir_all(&at);
    }

    #[test]
    fn searching_choosing_deleting_and_taking_back() {
        let mut t = Test::new("find", (1000.0, 700.0), THREE);
        assert_eq!(t.rows().len(), 3, "{:?}", t.rows());
        t.app.keys("ctrl+f");
        t.app.type_text("black");
        t.until(|t| t.rows().len() == 2);
        assert!(t.app.find("2 found").is_some());
        t.app.keys("down");
        t.app.keys("shift+down");
        t.app.settle();
        assert!(t.app.find("2 notes").is_some());
        t.app.keys("delete");
        t.until(|t| t.rows().is_empty() && t.app.find("Undo").is_some());
        assert!(!t.at.join("notes/Tea.md").exists() && t.at.join("notes/.trash/Tea.md").exists());
        // It comes in first.
        t.app.advance_ms(600);
        t.app.click(t.app.get_role(Role::Button, "Undo"));
        t.until(|t| t.rows().len() == 2);
        t.app.keys("ctrl+f");
        t.app.keys("escape");
        t.until(|t| t.rows().len() == 3 && t.at.join("notes/Work/In/Deep.md").exists());
        // The palette finds notes as well.
        t.app.keys("ctrl+k");
        t.app.settle();
        assert!(t.app.find_role(Role::ListItem, if cfg!(target_os = "macos") { "New note ⌘N" } else { "New note Ctrl+N" }).is_some() && t.app.find("Delete this note").is_none());
        t.app.type_text("dee");
        t.app.settle();
        t.app.keys("enter");
        t.app.settle();
        assert!(t.text() == THREE[2].1 && t.pen().is_focused());
    }

    #[test]
    fn folders_filter_and_take_what_is_dragged() {
        let mut t = Test::new("folders", (1000.0, 700.0), THREE);
        t.app.click(t.app.get_role(Role::ListItem, "In"));
        t.app.settle();
        assert_eq!((t.rows().len(), t.text().as_str()), (1, THREE[2].1));
        t.app.click(t.app.get_role(Role::ListItem, "All notes"));
        t.app.settle();
        // The open one stays open where it is in the list.
        assert_eq!((t.rows().len(), t.text().as_str()), (3, THREE[2].1));
        let middle = |t: &Test, n: &str| { let b = t.app.get_role(Role::ListItem, n).bounds(); (b.x + b.w / 2.0, b.y + b.h / 2.0) };
        let (from, to) = (middle(&t, "Tea"), middle(&t, "Work"));
        t.app.drag(from, to);
        t.until(|t| t.read("Work/Tea.md") == THREE[0].1);
        t.app.click(t.app.get_role(Role::ListItem, "later"));
        t.app.settle();
        assert_eq!(t.text(), THREE[1].1);
        // Of a tag, new notes have it.
        t.app.keys("ctrl+n");
        t.app.settle();
        t.app.type_text("Soon");
        t.until(|t| t.store.list(&Place::load("#later")).len() == 2);
        assert_eq!(t.text(), "# Soon\n\n#later\n");
    }

    #[test]
    fn a_narrow_window_shows_one_after_the_other() {
        let mut t = Test::new("narrow", (420.0, 700.0), THREE);
        assert!(t.app.find_role(Role::TextInput, "Note").is_none() && t.app.find_role(Role::ListItem, "All notes").is_none());
        t.app.click(t.app.get("Plan"));
        t.app.settle();
        assert_eq!(t.text(), THREE[1].1);
        t.app.click(t.app.get("Back"));
        t.app.settle();
        assert_eq!(t.app.elements().iter().filter(|e| e.role == Role::ListItem).count(), 3);
        t.app.click(t.app.get("Sidebar"));
        t.app.settle();
        t.app.click(t.app.get_role(Role::ListItem, "Work"));
        t.app.settle();
        assert_eq!(t.app.elements().iter().filter(|e| e.role == Role::ListItem).count(), 2);
    }

    #[test]
    fn numbers_and_days() {
        assert_eq!([grouped(0), grouped(999), grouped(1000), grouped(1234567)], ["0", "999", "1,000", "1,234,567"]);
        let now = SystemTime::now();
        let ago = |days: u64| when(now - Duration::from_secs(days * 86400), Date::today());
        assert!(ago(0).contains(':') && ago(1) == "Yesterday" && ago(3).ends_with("day") && ago(1000).contains("20"), "{} {}", ago(3), ago(1000));
    }

    /// `cargo test -p hayai-notes --release -- --ignored speed --nocapture`, with 10,000 notes made by the example in `NOTES`.
    #[test]
    #[ignore = "only prints numbers"]
    fn speed() {
        let root = PathBuf::from(std::env::var_os("NOTES").expect("NOTES=<folder>"));
        let index = std::env::temp_dir().join(format!("hayai-notes-speed-{}", std::process::id()));
        let time = |what: &str, n: u32, f: &mut dyn FnMut()| {
            let mut all: Vec<Duration> = (0..n).map(|_| { let t = std::time::Instant::now(); f(); t.elapsed() }).collect();
            all.sort();
            println!("{what:34} {:>9.3?} median, {:>9.3?} worst of {n}", all[all.len() / 2], all[all.len() - 1]);
        };
        let mut store = None;
        let mut app = TestApp::new(1180.0, 760.0, || {
            let s = Store::new(Start::with(root.clone(), index.clone()));
            store = Some(s);
            let m = Memory::open(index.with_extension("json"));
            notes(s, Prefs::new(&m), m)
        });
        let s = store.unwrap();
        let t = std::time::Instant::now();
        while !s.ready.peek() {
            app.update();
            std::thread::sleep(Duration::from_micros(200));
        }
        println!("{} notes read in {:.1?}", s.counts().2, t.elapsed());
        app.settle();
        s.finish();
        time("reading the index", 20, &mut || _ = Start::with(root.clone(), index.clone()));
        time("listing all", 50, &mut || _ = s.list(&Place::All));
        time("counting folders and tags", 50, &mut || _ = s.counts());
        for q in ["t", "tea", "tea window garden", "nowhere to be found"] {
            time(&format!("found by {q:?}"), 30, &mut || {
                let done = Rc::new(Cell::new(false));
                let d = done.clone();
                s.find(Place::All, Query::new(q), move |_| d.set(true));
                while !done.get() {
                    app.update();
                }
            });
        }
        app.get_role(Role::TextInput, "Note").focus();
        app.settle();
        time("a letter in a note, app side", 60, &mut || {
            app.type_text("e");
            app.update();
        });
        let v = s.version.peek();
        time("until it is saved and listed", 1, &mut || while s.version.peek() == v {
            app.update();
        });
        time("the list after a save, app side", 30, &mut || {
            s.version.update(|v| *v += 1);
            app.update();
        });
        app.keys("ctrl+f");
        time("a key in the search field, app side", 30, &mut || app.type_text("e"));
        _ = fs::remove_file(&index);
        _ = fs::remove_file(index.with_extension("json"));
    }
}
