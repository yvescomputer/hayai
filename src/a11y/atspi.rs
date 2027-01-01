//! Linux: answers screen readers over AT-SPI, which is a set of D-Bus interfaces on a bus of its own.
//!
//! One thread sleeps until something turns accessibility on (`org.a11y.Status`). Then it joins the
//! accessibility bus and asks the app thread for the tree. Questions are answered from a copy, on the
//! bus's thread, so a busy app does not make a screen reader wait. Only requests to do something go
//! to the app thread.

use super::*;
use crate::{
    app::post,
    platform::linux_dbus::{Bus, Msg, SIGNAL, V, session},
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, mpsc::{Receiver, Sender, channel, sync_channel}},
    time::Duration,
};

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const PATH: &str = "/org/a11y/atspi/accessible/";
const NOTHING: &str = "/org/a11y/atspi/null";
const CACHE: &str = "/org/a11y/atspi/cache";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const LAUNCHER: &str = "org.a11y.Bus";

enum Note {
    /// Somebody wants the tree, or nobody does any more.
    Wanted(bool),
    /// The service that knows started, stopped, or changed its mind.
    Ask,
    /// With the number of the tree it belongs to: news of an earlier one may come late.
    Changed(u32, Update),
}

/// Starts listening for assistive technology, some time after launch so that costs nothing.
pub(crate) fn start() {
    let forced = std::env::var("HAYAI_A11Y").ok();
    if forced.as_deref() == Some("0") {
        return;
    }
    let forced = forced.is_some();
    _ = std::thread::Builder::new().name("a11y".into()).stack_size(256 << 10).spawn(move || {
        std::thread::sleep(Duration::from_millis(if forced { 0 } else { 400 }));
        let (tx, rx) = channel();
        if forced {
            _ = tx.send(Note::Wanted(true));
        }
        if let Err(e) = run(tx, rx, forced) {
            if std::env::var_os("HAYAI_TRACE").is_some() {
                eprintln!("hayai: accessibility: {e}");
            }
        }
    });
}

fn run(tx: Sender<Note>, rx: Receiver<Note>, forced: bool) -> Result<(), String> {
    let bus = session()?;
    if !forced {
        let t = tx.clone();
        bus.listen(&format!("sender='{LAUNCHER}',interface='{PROPS}',member='PropertiesChanged'"), move |m| {
            m.interface != PROPS || m.path != "/org/a11y/bus" || t.send(Note::Ask).is_ok()
        })?;
        let t = tx.clone();
        bus.listen(&format!("sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{LAUNCHER}'"), move |m| {
            m.member != "NameOwnerChanged" || m.body.first().and_then(V::str) != Some(LAUNCHER) || t.send(Note::Ask).is_ok()
        })?;
        _ = tx.send(Note::Ask);
    }
    let mut on: Option<(Arc<Bus>, Arc<Mutex<App>>)> = None;
    let mut tree = 0;
    while let Ok(mut n) = rx.recv() {
        if let Note::Ask = n {
            // Asking the service itself would start it, on systems where nobody needs it.
            let dbus = "org.freedesktop.DBus";
            let runs = bus.call(dbus, "/org/freedesktop/DBus", dbus, "NameHasOwner", vec![LAUNCHER.into()]).unwrap_or_default();
            let asks = |what: &str| {
                bus.call(LAUNCHER, "/org/a11y/bus", PROPS, "Get", vec!["org.a11y.Status".into(), what.into()])
                    .is_ok_and(|v| v.first().map(V::inner) == Some(&V::Bool(true)))
            };
            n = Note::Wanted(runs.first() == Some(&V::Bool(true)) && (asks("IsEnabled") || asks("ScreenReaderEnabled")));
        }
        match n {
            Note::Wanted(true) if on.is_none() => match join(&bus) {
                Ok(o) => {
                    on = Some(o);
                    tree += 1;
                    let (tx, n) = (tx.clone(), tree);
                    post(move || ui(|u| u.start_a11y(move |u| _ = tx.send(Note::Changed(n, u)))));
                }
                Err(e) if forced => return Err(e),
                Err(_) => {}
            },
            Note::Wanted(false) => {
                if let Some((bus, _)) = on.take() {
                    bus.close();
                    post(|| ui(|u| u.stop_a11y()));
                }
            }
            Note::Changed(n, u) if n == tree => {
                if let Some((bus, app)) = &on {
                    // Applied as a whole before anybody hears of it: they ask back at once.
                    let events = app.lock().unwrap().update(u);
                    for e in events {
                        _ = bus.send(e);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn join(session: &Bus) -> Result<(Arc<Bus>, Arc<Mutex<App>>), String> {
    let address = match std::env::var("AT_SPI_BUS_ADDRESS") {
        Ok(a) if !a.is_empty() => a,
        _ => session.call(LAUNCHER, "/org/a11y/bus", LAUNCHER, "GetAddress", vec![])?.first().and_then(V::str).unwrap_or_default().to_string(),
    };
    let bus = Bus::connect(&address)?;
    let title = std::env::current_exe().ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
    let app = Arc::new(Mutex::new(App { bus: bus.name.clone(), title, ..Default::default() }));
    let a = app.clone();
    bus.serve(move |m| App::answer(&a, m));
    let me = V::Struct(vec![bus.name.as_str().into(), V::Path(ROOT.into())]);
    let desktop = bus.call("org.a11y.atspi.Registry", ROOT, "org.a11y.atspi.Socket", "Embed", vec![me])?;
    app.lock().unwrap().desktop = desktop.into_iter().next();
    Ok((bus, app))
}

/// The copy of the tree that questions are answered from.
#[derive(Default)]
struct App {
    bus: String,
    title: String,
    desktop: Option<V>,
    items: Items,
    /// Window items, in the order they opened.
    windows: Vec<u32>,
    active: Option<(u32, u32)>,
    lit: Option<u32>,
    started: bool,
}

// ---- What things are called ----

fn role(i: &Item) -> u32 {
    use Role::*;
    match i.is.role {
        None => 67,
        Window => 23,
        Group | RadioGroup | TabPanel => 39,
        Label => 29,
        Paragraph => 73,
        Heading => 83,
        Button => 43,
        Toggle => 62,
        Link => 88,
        Checkbox => 7,
        Radio => 44,
        Switch => 130,
        Slider => 51,
        SpinButton => 52,
        Progress => 42,
        TextInput => match &i.is.text {
            Some(t) if t.password => 40,
            Some(t) if t.multiline => 61,
            _ => 79,
        },
        ComboBox => 11,
        List => 31,
        ListItem | ListBoxOption => 32,
        ListBox => 98,
        Tree => 65,
        TreeItem => 91,
        Tab => 37,
        TabList => 38,
        Toolbar => 63,
        MenuBar => 34,
        Menu => 33,
        MenuItem => 35,
        MenuItemCheckbox => 8,
        MenuItemRadio => 45,
        Dialog => 16,
        Alert | AlertDialog => 2,
        Status => 54,
        Tooltip => 64,
        Image => 27,
        Table => 55,
        Row => 90,
        Cell => 56,
        ColumnHeader => 57,
        Separator => 50,
        ScrollArea => 49,
        Region => 110,
    }
}

/// Names of the state bits we use, by bit.
const STATES: [(u32, &str); 26] = [
    (1, "active"), (3, "busy"), (4, "checked"), (5, "collapsed"), (7, "editable"), (8, "enabled"), (9, "expandable"), (10, "expanded"),
    (11, "focusable"), (12, "focused"), (16, "modal"), (17, "multi-line"), (20, "pressed"), (22, "selectable"), (23, "selected"), (24, "sensitive"),
    (25, "showing"), (26, "single-line"), (30, "visible"), (32, "indeterminate"), (33, "required"), (36, "invalid-entry"), (38, "selectable-text"),
    (41, "checkable"), (42, "has-popup"), (43, "read-only"),
];

/// Without "showing", which depends on where everything around it is.
fn states(i: &Item, active: Option<(u32, u32)>) -> u64 {
    let s = &i.is;
    let text = s.text.as_deref();
    let toggle = s.role == Role::Toggle;
    let on = s.checked == Some(true);
    let bits = [
        (1, active.is_some_and(|a| a.0 == i.id)),
        (3, s.busy),
        (4, on && !toggle),
        (5, s.expanded == Some(false)),
        (7, i.can.edit),
        (8, !s.disabled),
        (9, s.expanded.is_some()),
        (10, s.expanded == Some(true)),
        (11, i.can.focus),
        (12, active.is_some_and(|a| a.1 == i.id && a.0 != i.id)),
        (16, s.modal),
        (17, text.is_some_and(|t| t.multiline)),
        (20, on && toggle),
        (22, s.selected.is_some()),
        (23, s.selected == Some(true)),
        (24, !s.disabled),
        (26, text.is_some_and(|t| !t.multiline)),
        (30, true),
        (32, s.mixed),
        (33, s.required),
        (36, s.invalid),
        (38, text.is_some()),
        (41, s.checked.is_some()),
        (42, s.role == Role::ComboBox),
        (43, s.readonly),
    ];
    bits.iter().filter(|b| b.1).fold(0, |a, b| a | 1 << b.0)
}

fn secret(i: &Item) -> bool {
    i.is.text.as_ref().is_some_and(|t| t.password)
}
/// Text on its way out: of a password only the length.
fn say(i: &Item, s: &str) -> V {
    if secret(i) { "\u{2022}".repeat(s.chars().count()).as_str().into() } else { s.into() }
}

/// The text of an item that has one: what a field holds, or what a label says. A password as it is, so that
/// positions fit: only `say` may pass it on.
fn text(i: &Item) -> Option<&str> {
    match (&i.is.text, i.is.role) {
        (Some(t), _) => Some(&t.text),
        (_, Role::Label | Role::Paragraph | Role::Heading | Role::Status | Role::Alert | Role::TextInput) => Some(&i.name),
        _ => None,
    }
}

fn actions(i: &Item) -> Vec<(&'static str, Assist)> {
    let mut a = vec![];
    if i.can.click {
        a.push(("click", Assist::Click));
    }
    if i.can.expand {
        a.push(if i.is.expanded == Some(true) { ("collapse", Assist::Collapse) } else { ("expand", Assist::Expand) });
    }
    if i.can.step {
        a.push(("increment", Assist::Increment));
        a.push(("decrement", Assist::Decrement));
    }
    if i.can.focus {
        a.push(("focus", Assist::Focus));
    }
    a
}

fn interfaces(i: Option<&Item>) -> Vec<&'static str> {
    let Some(i) = i else { return vec!["org.a11y.atspi.Accessible", "org.a11y.atspi.Application"] };
    let mut v = vec!["org.a11y.atspi.Accessible", "org.a11y.atspi.Component"];
    if i.can != Can::default() {
        v.push("org.a11y.atspi.Action");
    }
    if text(i).is_some() {
        v.push("org.a11y.atspi.Text");
    }
    if i.can.edit {
        v.push("org.a11y.atspi.EditableText");
    }
    if i.is.number.is_some() {
        v.push("org.a11y.atspi.Value");
    }
    if chooses(i.is.role) {
        v.push("org.a11y.atspi.Selection");
    }
    match i.is.role {
        Role::Table => v.push("org.a11y.atspi.Table"),
        Role::Cell | Role::ColumnHeader => v.push("org.a11y.atspi.TableCell"),
        _ => {}
    }
    v
}
fn chooses(r: Role) -> bool {
    matches!(r, Role::List | Role::ListBox | Role::Tree | Role::TabList | Role::Menu | Role::Table | Role::ComboBox)
}

// ---- Positions in text: characters outside, bytes inside ----

fn byte(s: &str, chars: i32) -> usize {
    if chars < 0 {
        return s.len();
    }
    s.char_indices().nth(chars as usize).map_or(s.len(), |c| c.0)
}
fn chars(s: &str, byte: usize) -> i32 {
    s.char_indices().take_while(|c| c.0 < byte).count() as i32
}

/// The character, word, sentence, line or paragraph around a byte of the text.
fn piece(s: &str, at: usize, unit: u32, lines: &[TextLine]) -> (usize, usize) {
    let at = at.min(s.len());
    let ends: Vec<usize> = match unit {
        0 => return (at, at + s[at..].chars().next().map_or(0, char::len_utf8)),
        // From the start of a word to the start of the next one.
        1 => {
            let mut before = ' ';
            s.char_indices().filter(|&(_, c)| {
                let start = !c.is_whitespace() && (before.is_whitespace() || c.is_alphanumeric() != before.is_alphanumeric());
                before = c;
                start
            }).map(|c| c.0).collect()
        }
        2 => s.char_indices().zip(s.char_indices().skip(1)).filter(|((_, a), (_, b))| matches!(a, '.' | '!' | '?' | '\n') && b.is_whitespace())
            .map(|((_, _), (i, b))| i + b.len_utf8()).collect(),
        3 if !lines.is_empty() => lines.iter().map(|l| l.range.start).collect(),
        _ => s.match_indices('\n').map(|m| m.0 + 1).collect(),
    };
    let from = ends.iter().copied().rfind(|e| *e <= at).unwrap_or(0);
    (from, ends.iter().copied().find(|e| *e > at).unwrap_or(s.len()))
}

/// Where a range of a text is, relative to its element. None if the lines do not cover it.
fn extent(s: &str, lines: &[TextLine], from: usize, to: usize) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for l in lines {
        let (a, b) = (from.max(l.range.start), to.min(l.range.end));
        if a > b || (a == b && from != to) {
            continue;
        }
        let count = |b: usize| s.get(l.range.start..b).map_or(0, |s| s.chars().count());
        let all = count(l.range.end).max(1) as f32;
        // Without stops, a guess by length.
        let (a, b) = (count(a), count(b));
        let (x0, x1) = match l.stops.get(a..=b) {
            // Directions may change on the way, so the ends are not the outermost places.
            Some(s) => s.iter().fold((f32::MAX, f32::MIN), |(p, q), x| (p.min(*x), q.max(*x))),
            None => (l.rect.w * a as f32 / all, l.rect.w * b as f32 / all),
        };
        let r = Rect { x: l.rect.x + x0, y: l.rect.y, w: x1 - x0, h: l.rect.h };
        out = Some(out.map_or(r, |o| {
            let (x0, y0) = (o.x.min(r.x), o.y.min(r.y));
            Rect { x: x0, y: y0, w: (o.x + o.w).max(r.x + r.w) - x0, h: (o.y + o.h).max(r.y + r.h) - y0 }
        }));
    }
    out
}

// ---- Answers ----

type Answer = Result<Vec<V>, String>;

fn int(v: f32) -> V {
    V::I32(v.round() as i32)
}
fn arg(m: &Msg, i: usize) -> i32 {
    m.body.get(i).and_then(V::num).unwrap_or(0.0) as i32
}

/// Has the app thread do something and waits a little for the outcome.
fn ask<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tx, rx) = sync_channel(1);
    post(move || _ = tx.send(f()));
    rx.recv_timeout(Duration::from_millis(300)).ok()
}
fn act(id: u32, what: Assist) -> Answer {
    let done = ask(move || ui(|u| u.item_node(id)).is_some_and(|n| assist(El(n), what)));
    // Without an answer in time it will still happen.
    Ok(vec![V::Bool(done.unwrap_or(true))])
}

impl App {
    fn path(id: u32) -> String {
        format!("{PATH}{id}")
    }
    /// How others find an item: our address on the bus and the path.
    fn at(&self, id: Option<u32>) -> V {
        V::Struct(vec![self.bus.as_str().into(), V::Path(id.map_or(ROOT.into(), Self::path))])
    }
    fn nothing() -> V {
        V::Struct(vec!["".into(), V::Path(NOTHING.into())])
    }
    fn some(&self, id: Option<u32>) -> V {
        id.map_or_else(Self::nothing, |i| self.at(Some(i)))
    }
    fn children<'a>(&'a self, i: Option<&'a Item>) -> &'a [u32] {
        i.map_or(&self.windows, |i| &i.children)
    }
    fn state(&self, i: &Item) -> u64 {
        let (_, seen) = self.items.place(i.id);
        states(i, self.active) | if seen.w > 0.0 && seen.h > 0.0 { 1 << 25 } else { 0 }
    }
    fn index(&self, i: Option<&Item>) -> i32 {
        let Some(i) = i else { return -1 };
        self.children(i.parent.and_then(|p| self.items.get(p))).iter().position(|c| *c == i.id).map_or(-1, |p| p as i32)
    }

    fn answer(app: &Mutex<App>, m: &Msg) -> Answer {
        let a = app.lock().unwrap();
        if m.path == CACHE {
            return if m.member == "GetItems" { Ok(vec![a.all()]) } else { Err("no such method".into()) };
        }
        let id = if m.path == ROOT { None } else {
            let id = m.path.strip_prefix(PATH).and_then(|p| p.parse().ok()).filter(|i| a.items.get(*i).is_some());
            Some(id.ok_or("this element is gone")?)
        };
        let i = id.and_then(|i| a.items.get(i));
        let none = || Err(format!("{} has no {}", m.interface, m.member));
        match m.interface.strip_prefix("org.a11y.atspi.").unwrap_or(&m.interface) {
            PROPS => {
                let text = |n: usize| m.body.get(n).and_then(V::str).unwrap_or_default();
                match m.member.as_str() {
                    "Get" => a.property(i, text(0), text(1)).map(|v| vec![V::Var(Box::new(v))]).ok_or(format!("no property {}", text(1))),
                    "GetAll" => {
                        let all = a.properties(text(0)).iter().filter_map(|n| Some((n, a.property(i, text(0), n)?)));
                        Ok(vec![V::Array("{sv}".into(), all.map(|(k, v)| V::Entry(Box::new(((*k).into(), V::Var(Box::new(v)))))).collect())])
                    }
                    "Set" => match (text(1), id) {
                        ("CurrentValue", Some(id)) => {
                            let v = m.body.get(2).and_then(V::num).ok_or("not a number")?;
                            drop(a);
                            act(id, Assist::SetNumber(v)).map(|_| vec![])
                        }
                        _ => Ok(vec![]),
                    },
                    _ => none(),
                }
            }
            "org.freedesktop.DBus.Peer" if m.member == "Ping" => Ok(vec![]),
            "org.freedesktop.DBus.Introspectable" => {
                let all: String = interfaces(i).iter().map(|i| format!("<interface name=\"{i}\"/>")).collect();
                Ok(vec![format!("<node>{all}</node>").as_str().into()])
            }
            "Accessible" => a.accessible(i, m).map_or_else(none, |v| Ok(vec![v])),
            "Application" if i.is_none() => Ok(vec!["".into()]),
            interface => {
                let Some(i) = i.cloned() else { return none() };
                match interface {
                    "Component" => a.component(&i, m).unwrap_or_else(|act_| { drop(a); act_.map_or_else(none, |w| act(i.id, w)) }),
                    "Action" => {
                        let all = actions(&i);
                        let n = arg(m, 0) as usize;
                        let s = |s: &str| Ok(vec![s.into()]);
                        match m.member.as_str() {
                            "GetActions" => Ok(vec![V::Array("(sss)".into(), all.iter().map(|x| V::Struct(vec![x.0.into(), "".into(), i.keys.as_str().into()])).collect())]),
                            "GetName" | "GetLocalizedName" => s(all.get(n).map_or("", |a| a.0)),
                            "GetDescription" => s(""),
                            "GetKeyBinding" => s(if n == 0 { &i.keys } else { "" }),
                            "DoAction" => {
                                drop(a);
                                all.into_iter().nth(n).map_or(Ok(vec![V::Bool(false)]), |x| act(i.id, x.1))
                            }
                            _ => none(),
                        }
                    }
                    "Text" => a.text(&i, m).unwrap_or_else(|act_| { drop(a); act_.map_or_else(none, |w| act(i.id, w)) }),
                    "EditableText" => {
                        drop(a);
                        edit(&i, m).unwrap_or_else(none)
                    }
                    "Table" => a.table(&i, m).map_or_else(none, Ok),
                    "TableCell" => a.cell(&i, m).map_or_else(none, Ok),
                    "Selection" => a.selection(&i, m).unwrap_or_else(|c| { drop(a); c.map_or_else(|| Ok(vec![V::Bool(false)]), |c| act(c, Assist::Click)) }),
                    _ => none(),
                }
            }
        }
    }

    fn properties(&self, interface: &str) -> &'static [&'static str] {
        match interface.strip_prefix("org.a11y.atspi.").unwrap_or_default() {
            "Accessible" => &["Name", "Description", "Parent", "ChildCount", "Locale", "AccessibleId", "HelpText"],
            "Application" => &["ToolkitName", "Version", "ToolkitVersion", "AtspiVersion", "Id"],
            "Action" => &["NActions"],
            "Text" => &["CharacterCount", "CaretOffset"],
            "Value" => &["MinimumValue", "MaximumValue", "MinimumIncrement", "CurrentValue", "Text"],
            "Selection" => &["NSelectedChildren"],
            "Table" => &["NRows", "NColumns", "Caption", "Summary", "NSelectedRows", "NSelectedColumns"],
            "TableCell" => &["Position", "RowSpan", "ColumnSpan", "Table"],
            _ => &[],
        }
    }

    fn property(&self, i: Option<&Item>, interface: &str, name: &str) -> Option<V> {
        let s = |s: &str| Some(V::from(s));
        let interface = interface.strip_prefix("org.a11y.atspi.").unwrap_or_default();
        Some(match (interface, name) {
            ("Accessible", "Name") => return s(i.map_or(&self.title, |i| &i.name)),
            ("Accessible", "Description") => return s(i.and_then(|i| i.is.description.as_deref()).unwrap_or_default()),
            ("Accessible", "Parent") => match i {
                Some(i) => self.at(i.parent),
                None => self.desktop.clone().unwrap_or_else(Self::nothing),
            },
            ("Accessible", "ChildCount") => V::I32(self.children(i).len() as i32),
            ("Accessible", "Locale" | "AccessibleId" | "HelpText") => return s(""),
            ("Application", "ToolkitName") => return s("Hayai"),
            ("Application", "Version" | "ToolkitVersion") => return s(env!("CARGO_PKG_VERSION")),
            ("Application", "AtspiVersion") => return s("2.1"),
            ("Application", "Id") => V::I32(0),
            ("Action", "NActions") => V::I32(actions(i?).len() as i32),
            ("Text", "CharacterCount") => V::I32(text(i?)?.chars().count() as i32),
            ("Text", "CaretOffset") => V::I32(i?.is.text.as_ref().map_or(-1, |t| chars(&t.text, t.caret))),
            ("Value", "Text") => return s(i?.is.value.as_deref().unwrap_or_default()),
            ("Value", _) => {
                let (now, min, max) = i?.is.number?;
                V::F64(match name {
                    "MinimumValue" => min,
                    "MaximumValue" => max,
                    "CurrentValue" => now,
                    "MinimumIncrement" => i?.is.step.unwrap_or(0.0),
                    _ => return None,
                })
            }
            ("Table", "Caption" | "Summary") => Self::nothing(),
            ("Table", "NRows") => V::I32(self.size(i?).0),
            ("Table", "NColumns") => V::I32(self.size(i?).1),
            ("Table", "NSelectedRows") => V::I32(self.chosen(i?).count() as i32),
            ("Table", "NSelectedColumns") => V::I32(0),
            ("TableCell", "RowSpan" | "ColumnSpan") => V::I32(1),
            ("TableCell", "Table") => self.some(self.cell_place(i?).map(|p| p.0.id)),
            ("TableCell", "Position") => self.cell_place(i?).map(|p| V::Struct(vec![V::I32(p.1), V::I32(p.2)]))?,
            ("Selection", "NSelectedChildren") => V::I32(self.chosen(i?).count() as i32),
            _ => return None,
        })
    }

    fn accessible(&self, i: Option<&Item>, m: &Msg) -> Option<V> {
        Some(match m.member.as_str() {
            "GetChildAtIndex" => self.some(self.children(i).get(arg(m, 0) as usize).copied()),
            "GetChildren" => V::Array("(so)".into(), self.children(i).iter().map(|c| self.at(Some(*c))).collect()),
            "GetIndexInParent" => V::I32(self.index(i)),
            "GetRole" => V::U32(i.map_or(75, role)),
            "GetRoleName" | "GetLocalizedRoleName" => match i {
                Some(i) => words(&format!("{:?}", i.is.role)).as_str().into(),
                None => "application".into(),
            },
            "GetState" => {
                let s = i.map_or(1 << 8 | 1 << 24 | 1 << 25 | 1 << 30, |i| self.state(i));
                V::Array("u".into(), vec![V::U32(s as u32), V::U32((s >> 32) as u32)])
            }
            "GetAttributes" => {
                let mut a = vec![("toolkit", "Hayai".to_string())];
                if let Some(i) = i {
                    let s = &i.is;
                    if s.level > 0 {
                        a.push(("level", s.level.to_string()));
                    }
                    if let Some((n, of)) = s.place {
                        a.extend([("posinset", n.to_string()), ("setsize", of.to_string())]);
                    }
                    if !i.keys.is_empty() {
                        a.push(("keyshortcuts", i.keys.clone()));
                    }
                    if let Some(v) = &s.value {
                        a.push(("valuetext", v.clone()));
                    }
                    if s.role == Role::Region {
                        // Landmarks are of many kinds, and this says which.
                        a.push(("xml-roles", "region".into()));
                    }
                    if s.live != Say::Nothing {
                        a.push(("live", if s.live == Say::Now { "assertive" } else { "polite" }.into()));
                    }
                }
                V::Array("{ss}".into(), a.into_iter().map(|(k, v)| V::Entry(Box::new((k.into(), v.as_str().into())))).collect())
            }
            "GetRelationSet" => {
                let label = i.and_then(|i| i.is.labelled_by).and_then(|el| self.items.0.values().find(|i| i.el == el));
                let names = |i: &Item| self.items.0.values().filter(|o| o.is.labelled_by == Some(i.el)).map(|o| self.at(Some(o.id))).collect::<Vec<_>>();
                let mut all = vec![];
                for (kind, to) in [(1, i.map(names).unwrap_or_default()), (2, label.map(|l| self.at(Some(l.id))).into_iter().collect())] {
                    if !to.is_empty() {
                        all.push(V::Struct(vec![V::U32(kind), V::Array("(so)".into(), to)]));
                    }
                }
                V::Array("(ua(so))".into(), all)
            }
            "GetApplication" => self.at(None),
            "GetInterfaces" => V::strings(interfaces(i)),
            _ => return None,
        })
    }

    /// Err: something for the app thread to do, or nothing at all.
    fn component(&self, i: &Item, m: &Msg) -> Result<Answer, Option<Assist>> {
        let r = self.items.place(i.id).0;
        // Wayland does not tell where a window is, so "on the screen" is "in the window", as in other toolkits.
        let r = if arg(m, 0) == 2 && m.member != "Contains" && m.member != "GetAccessibleAtPoint" {
            Rect { x: i.rect.x, y: i.rect.y, ..r }
        } else {
            r
        };
        let z = super::zoomed();
        let (x, y) = (arg(m, 0) as f32 / z, arg(m, 1) as f32 / z);
        let int = |v: f32| int(v * z);
        Ok(Ok(match m.member.as_str() {
            "GetExtents" => vec![V::Struct(vec![int(r.x), int(r.y), int(r.w), int(r.h)])],
            "GetPosition" => vec![int(r.x), int(r.y)],
            "GetSize" => vec![int(r.w), int(r.h)],
            "Contains" => vec![V::Bool(x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)],
            "GetAccessibleAtPoint" => vec![self.some(self.items.at(i.id, x, y))],
            "GetLayer" => vec![V::U32(if i.parent.is_none() { 7 } else { 3 })],
            "GetMDIZOrder" => vec![V::I16(0)],
            "GetAlpha" => vec![V::F64(1.0)],
            "GrabFocus" => return Err(Some(Assist::Focus)),
            "ScrollTo" | "ScrollToPoint" => return Err(Some(Assist::ScrollIntoView)),
            _ => return Err(None),
        }))
    }

    fn text(&self, i: &Item, m: &Msg) -> Result<Answer, Option<Assist>> {
        let s = text(i).ok_or(None)?;
        let t = i.is.text.as_deref();
        let lines = t.map_or(&[][..], |t| &t.lines);
        let (from, to) = (byte(s, arg(m, 0)), byte(s, arg(m, 1)));
        let place = self.items.place(i.id).0;
        let whole = Rect { x: 0.0, y: 0.0, w: place.w, h: place.h };
        let z = super::zoomed();
        let shown = |r: Rect| vec![int((r.x + place.x) * z), int((r.y + place.y) * z), int(r.w * z), int(r.h * z)];
        let piece = |unit| if secret(i) && unit != 0 { (0, s.len()) } else { piece(s, from, unit, lines) };
        let part = |(a, b): (usize, usize)| vec![say(i, &s[a..b]), V::I32(chars(s, a)), V::I32(chars(s, b))];
        let chosen = t.map(|t| (t.anchor.min(t.caret), t.anchor.max(t.caret))).filter(|(a, b)| a != b);
        let end = V::I32(s.chars().count() as i32);
        let select = |a: usize, b: usize| Err(Some(Assist::Select { anchor: a, caret: b }));
        Ok(Ok(match m.member.as_str() {
            "GetText" => vec![say(i, &s[from..to.max(from)])],
            "GetStringAtOffset" => part(piece(arg(m, 1) as u32)),
            "GetTextAtOffset" => part(piece([0, 1, 1, 2, 2, 3, 3][(arg(m, 1) as usize).min(6)])),
            "GetCharacterAtOffset" => vec![V::I32(s[from..].chars().next().map_or(0, |c| if secret(i) { '\u{2022}' } else { c } as i32))],
            "GetCharacterExtents" => {
                let to = from + s[from..].chars().next().map_or(0, char::len_utf8);
                shown(extent(s, lines, from, to).unwrap_or(whole))
            }
            "GetRangeExtents" => shown(extent(s, lines, from, to).unwrap_or(whole)),
            "GetOffsetAtPoint" => {
                let (x, y) = (arg(m, 0) as f32 / z - place.x, arg(m, 1) as f32 / z - place.y);
                let hit = lines.iter().find(|l| y >= l.rect.y && y < l.rect.y + l.rect.h).and_then(|l| {
                    s[l.range.clone()].char_indices().map(|(b, c)| (l.range.start + b, l.range.start + b + c.len_utf8()))
                        .find(|(a, b)| extent(s, lines, *a, *b).is_some_and(|r| x >= r.x && x < r.x + r.w))
                });
                vec![V::I32(hit.map_or(-1, |h| chars(s, h.0)))]
            }
            "GetNSelections" => vec![V::I32(chosen.is_some() as i32)],
            "GetSelection" => {
                let (a, b) = chosen.unwrap_or_default();
                vec![V::I32(chars(s, a)), V::I32(chars(s, b))]
            }
            "SetCaretOffset" => return select(from, from),
            "AddSelection" => return select(from, to),
            "SetSelection" => return select(to, byte(s, arg(m, 2))),
            "RemoveSelection" => {
                let at = t.map_or(0, |t| t.caret);
                return select(at, at);
            }
            "GetAttributes" | "GetAttributeRun" => vec![V::Array("{ss}".into(), vec![]), V::I32(0), end],
            "GetDefaultAttributes" | "GetDefaultAttributeSet" => vec![V::Array("{ss}".into(), vec![])],
            "GetAttributeValue" => vec!["".into()],
            "ScrollSubstringTo" | "ScrollSubstringToPoint" => return Err(Some(Assist::ScrollIntoView)),
            _ => return Err(None),
        }))
    }

    fn chosen<'a>(&'a self, i: &'a Item) -> impl Iterator<Item = u32> + 'a {
        i.children.iter().copied().filter(|c| self.items.get(*c).is_some_and(|c| c.is.selected == Some(true)))
    }
    /// Err: the child to click.
    fn selection(&self, i: &Item, m: &Msg) -> Result<Answer, Option<u32>> {
        let n = arg(m, 0) as usize;
        let child = i.children.get(n).copied();
        Ok(Ok(vec![match m.member.as_str() {
            "GetSelectedChild" => self.some(self.chosen(i).nth(n)),
            "IsChildSelected" => V::Bool(child.is_some_and(|c| self.chosen(i).any(|s| s == c))),
            "SelectChild" => return Err(child),
            _ => return Err(None),
        }]))
    }

    // ---- Tables: rows know their number, columns count from the left ----

    fn cells<'a>(&'a self, row: &'a Item) -> impl Iterator<Item = &'a Item> + 'a {
        row.children.iter().filter_map(|c| self.items.get(*c)).filter(|c| matches!(c.is.role, Role::Cell | Role::ColumnHeader))
    }
    /// The rows that exist, with their numbers from 0. The one with the titles is -1.
    fn rows<'a>(&'a self, table: &'a Item) -> impl Iterator<Item = (i32, &'a Item)> + 'a {
        let mut n = -1;
        table.children.iter().filter_map(|c| self.items.get(*c)).filter(|r| r.is.role == Role::Row).map(move |r| {
            if self.cells(r).any(|c| c.is.role == Role::ColumnHeader) {
                return (-1, r);
            }
            n = r.is.place.map_or(n + 1, |p| p.0 as i32 - 1);
            (n, r)
        })
    }
    fn size(&self, table: &Item) -> (i32, i32) {
        let (mut rows, mut columns) = (0, 0);
        for (n, r) in self.rows(table) {
            rows = rows.max(r.is.place.map_or(n + 1, |p| p.1 as i32));
            columns = columns.max(self.cells(r).count() as i32);
        }
        (rows, columns)
    }
    fn at_cell<'a>(&'a self, table: &'a Item, row: i32, column: i32) -> Option<&'a Item> {
        let r = self.rows(table).find(|r| r.0 == row)?.1;
        self.cells(r).nth(usize::try_from(column).ok()?)
    }
    /// The table, row and column of a cell.
    fn cell_place(&self, cell: &Item) -> Option<(&Item, i32, i32)> {
        let row = self.items.get(cell.parent?)?;
        let table = self.items.get(row.parent?).filter(|t| t.is.role == Role::Table)?;
        let n = self.rows(table).find(|r| r.1.id == row.id)?.0;
        Some((table, n, self.cells(row).position(|c| c.id == cell.id)? as i32))
    }

    fn table(&self, i: &Item, m: &Msg) -> Option<Vec<V>> {
        let (a, b) = (arg(m, 0), arg(m, 1));
        let columns = self.size(i).1.max(1);
        let title = |c: i32| self.at_cell(i, -1, c);
        let chosen = |n: i32| self.rows(i).any(|r| r.0 == n && r.1.is.selected == Some(true));
        Some(vec![match m.member.as_str() {
            "GetAccessibleAt" => self.some(self.at_cell(i, a, b).map(|c| c.id)),
            "GetIndexAt" => V::I32(a.saturating_mul(columns).saturating_add(b)),
            "GetRowAtIndex" => V::I32(a / columns),
            "GetColumnAtIndex" => V::I32(a % columns),
            "GetRowExtentAt" | "GetColumnExtentAt" => V::I32(1),
            "GetColumnHeader" => self.some(title(a).map(|c| c.id)),
            "GetColumnDescription" => title(a).map_or("", |c| &c.name).into(),
            "GetRowHeader" => Self::nothing(),
            "GetRowDescription" => "".into(),
            "GetSelectedRows" => V::Array("i".into(), self.rows(i).filter(|r| r.1.is.selected == Some(true)).map(|r| V::I32(r.0)).collect()),
            "GetSelectedColumns" => V::Array("i".into(), vec![]),
            "IsRowSelected" | "IsSelected" => V::Bool(chosen(a)),
            "IsColumnSelected" => V::Bool(false),
            _ => return None,
        }])
    }

    fn cell(&self, i: &Item, m: &Msg) -> Option<Vec<V>> {
        let (table, row, column) = self.cell_place(i)?;
        let title = self.at_cell(table, -1, column).filter(|_| row >= 0).map(|c| self.at(Some(c.id)));
        Some(match m.member.as_str() {
            "GetColumnHeaderCells" => vec![V::Array("(so)".into(), title.into_iter().collect())],
            "GetRowHeaderCells" => vec![V::Array("(so)".into(), vec![])],
            "GetRowColumnSpan" => vec![V::Bool(true), V::I32(row), V::I32(column), V::I32(1), V::I32(1)],
            _ => return None,
        })
    }

    /// Everything at once, which saves clients thousands of questions.
    fn all(&self) -> V {
        let mut out = Vec::with_capacity(self.items.0.len() + 1);
        // (id, parent_id, index_in_parent, parent_origin, parent_clip)
        let mut todo: Vec<(Option<u32>, Option<u32>, i32, [f32; 2], Option<Rect>)> = vec![(None, None, -1, [0.0; 2], None)];
        while let Some((id, from, idx, origin, clip)) = todo.pop() {
            let i = id.and_then(|i| self.items.get(i));
            let kids = self.children(i);
            let (s, parent, child_idx, next_origin, next_clip) = match i {
                None => (
                    1 << 8 | 1 << 24 | 1 << 25 | 1 << 30,
                    self.desktop.clone().unwrap_or_else(Self::nothing),
                    -1,
                    [0.0; 2],
                    None,
                ),
                Some(i) => {
                    let (r, seen) = if i.parent == from {
                        let r = if i.parent.is_none() {
                            i.rect
                        } else {
                            Rect { x: origin[0] + i.rect.x, y: origin[1] + i.rect.y, w: i.rect.w, h: i.rect.h }
                        };
                        let seen = match clip {
                            Some(cl) if i.parent.is_some() => {
                                let (x0, y0) = (r.x.max(cl.x), r.y.max(cl.y));
                                let (x1, y1) = ((r.x + r.w).min(cl.x + cl.w), (r.y + r.h).min(cl.y + cl.h));
                                Rect { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0) }
                            }
                            _ => r,
                        };
                        (r, seen)
                    } else {
                        self.items.place(i.id)
                    };
                    let state = states(i, self.active) | if seen.w > 0.0 && seen.h > 0.0 { 1 << 25 } else { 0 };
                    let child_idx = if i.parent == from { idx } else { self.index(Some(i)) };
                    let next_origin = [r.x - i.scroll[0], r.y - i.scroll[1]];
                    let next_clip = if i.clips { Some(seen) } else { clip };
                    (state, self.at(i.parent), child_idx, next_origin, next_clip)
                }
            };
            for (k, &c) in kids.iter().enumerate().rev() {
                if self.items.get(c).is_some() {
                    todo.push((Some(c), id, k as i32, next_origin, next_clip));
                }
            }
            out.push(V::Struct(vec![
                self.at(id),
                self.at(None),
                parent,
                V::I32(child_idx),
                V::I32(kids.len() as i32),
                V::strings(interfaces(i)),
                i.map_or(self.title.as_str(), |i| &i.name).into(),
                V::U32(i.map_or(75, role)),
                i.and_then(|i| i.is.description.as_deref()).unwrap_or_default().into(),
                V::Array("u".into(), vec![V::U32(s as u32), V::U32((s >> 32) as u32)]),
            ]));
        }
        V::Array("((so)(so)(so)iiassusau)".into(), out)
    }

    // ---- News ----

    fn event(id: Option<u32>, group: &str, name: &str, detail: &str, d1: i32, d2: i32, any: V) -> Msg {
        Msg {
            kind: SIGNAL, path: id.map_or(ROOT.into(), Self::path), interface: format!("org.a11y.atspi.Event.{group}"), member: name.into(),
            body: vec![detail.into(), V::I32(d1), V::I32(d2), V::Var(Box::new(any)), V::Array("{sv}".into(), vec![])], ..Default::default()
        }
    }

    /// Takes over what changed and returns what to tell the others.
    fn update(&mut self, u: Update) -> Vec<Msg> {
        let mut out = vec![];
        let (before, lit) = (self.active, self.lit);
        (self.active, self.lit) = (u.active, u.lit);
        // Lost children are announced by what had them, so that comes before they are forgotten.
        let mut touched: BTreeSet<u32> = u.items.iter().map(|i| i.id).collect();
        let mut old: FxHashMap<u32, Item> = Default::default();
        for g in &u.gone {
            if let Some(i) = self.items.0.remove(g) {
                if self.windows.contains(g) {
                    self.windows.retain(|w| w != g);
                    out.push(Self::event(None, "Object", "ChildrenChanged", "remove", -1, 0, self.at(Some(*g))));
                }
                touched.remove(&i.id);
            }
        }
        for i in u.items {
            if i.parent.is_none() && !self.windows.contains(&i.id) {
                self.windows.push(i.id);
                out.push(Self::event(None, "Object", "ChildrenChanged", "add", self.windows.len() as i32 - 1, 0, self.at(Some(i.id))));
            }
            if let Some(o) = self.items.0.insert(i.id, i.clone()) {
                old.entry(i.id).or_insert(o);
            }
        }
        for id in touched {
            let (Some(o), Some(n)) = (old.get(&id), self.items.get(id)) else { continue };
            self.differences(o, n, before, &mut out);
        }
        // Focus and the window in use may change without anything else.
        if before != self.active {
            let mut ids: Vec<u32> = [before, self.active].into_iter().flatten().flat_map(|(w, f)| [w, f]).collect();
            ids.dedup();
            for id in ids {
                let Some(i) = self.items.get(id).filter(|_| !old.contains_key(&id)) else { continue };
                self.state_changes(i, states(i, before), states(i, self.active), &mut out);
            }
            let window = |a: Option<(u32, u32)>| a.map(|a| a.0);
            if window(before) != window(self.active) {
                for (w, name) in [(window(before), "Deactivate"), (window(self.active), "Activate")] {
                    if let Some(i) = w.and_then(|w| self.items.get(w)) {
                        out.push(Self::event(w, "Window", name, "", 0, 0, i.name.as_str().into()));
                    }
                }
            }
        }
        let renamed = self.lit.is_some_and(|l| old.get(&l).zip(self.items.get(l)).is_some_and(|(o, n)| o.name != n.name));
        if let Some((_, f)) = self.active.filter(|_| renamed || (before, lit) != (self.active, self.lit)) {
            match self.lit {
                Some(l) => out.push(Self::event(Some(f), "Object", "ActiveDescendantChanged", "", self.index(self.items.get(l)), 0, self.at(Some(l)))),
                // Back to the field itself, which never lost the focus.
                None if lit.is_some() && before == self.active => out.push(Self::event(Some(f), "Object", "StateChanged", "focused", 1, 0, V::I32(0))),
                None => {}
            }
        }
        for (text, how) in u.say {
            let to = self.active.map(|a| a.0).or(self.windows.first().copied());
            out.push(Self::event(to, "Object", "Announcement", "", if how == Say::Now { 2 } else { 1 }, 0, text.as_str().into()));
        }
        if !std::mem::replace(&mut self.started, true) {
            // Nobody knows anything yet, so only where we are is news.
            out.retain(|m| matches!(m.member.as_str(), "Activate" | "StateChanged" | "ActiveDescendantChanged") || m.path == ROOT);
        }
        out
    }

    fn state_changes(&self, i: &Item, was: u64, is: u64, out: &mut Vec<Msg>) {
        for (bit, name) in STATES.iter().filter(|(b, _)| (was ^ is) >> b & 1 == 1) {
            out.push(Self::event(Some(i.id), "Object", "StateChanged", name, (is >> bit & 1) as i32, 0, V::I32(0)));
        }
    }

    fn differences(&self, o: &Item, n: &Item, before: Option<(u32, u32)>, out: &mut Vec<Msg>) {
        let id = Some(n.id);
        let mut object = |name: &str, detail: &str, d1: i32, d2: i32, any: V| out.push(Self::event(id, "Object", name, detail, d1, d2, any));
        if o.children != n.children {
            if o.children.len() > 16 && n.children.len() > 16 {
                let mut was = FxHashSet::with_capacity_and_hasher(o.children.len(), Default::default());
                was.extend(o.children.iter().copied());
                let mut is = FxHashSet::with_capacity_and_hasher(n.children.len(), Default::default());
                is.extend(n.children.iter().copied());
                for (i, c) in o.children.iter().enumerate().filter(|c| !is.contains(c.1)) {
                    object("ChildrenChanged", "remove", i as i32, 0, self.at(Some(*c)));
                }
                for (i, c) in n.children.iter().enumerate().filter(|c| !was.contains(c.1)) {
                    object("ChildrenChanged", "add", i as i32, 0, self.at(Some(*c)));
                }
            } else {
                for (i, c) in o.children.iter().enumerate().filter(|c| !n.children.contains(c.1)) {
                    object("ChildrenChanged", "remove", i as i32, 0, self.at(Some(*c)));
                }
                for (i, c) in n.children.iter().enumerate().filter(|c| !o.children.contains(c.1)) {
                    object("ChildrenChanged", "add", i as i32, 0, self.at(Some(*c)));
                }
            }
        }
        if o.name != n.name {
            object("PropertyChange", "accessible-name", 0, 0, n.name.as_str().into());
        }
        if o.is.description != n.is.description {
            object("PropertyChange", "accessible-description", 0, 0, n.is.description.as_deref().unwrap_or_default().into());
        }
        if role(o) != role(n) {
            object("PropertyChange", "accessible-role", 0, 0, V::U32(role(n)));
        }
        if let Some((v, ..)) = n.is.number.filter(|_| o.is.number != n.is.number || o.is.value != n.is.value) {
            object("PropertyChange", "accessible-value", 0, 0, V::F64(v));
        }
        if let (Some(a), Some(b)) = (text(o), text(n)) {
            if a != b {
                // What is the same at the start and at the end stays out of it.
                let head: usize = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|c| c.0.len_utf8()).sum();
                let tail: usize = a[head..].chars().rev().zip(b[head..].chars().rev()).take_while(|(x, y)| x == y).map(|c| c.0.len_utf8()).sum();
                let at = chars(a, head);
                for (kind, part) in [("delete", &a[head..a.len() - tail]), ("insert", &b[head..b.len() - tail])] {
                    if !part.is_empty() {
                        object("TextChanged", kind, at, part.chars().count() as i32, say(n, part));
                    }
                }
            }
        }
        if let (Some(a), Some(b)) = (&o.is.text, &n.is.text) {
            if a.caret != b.caret {
                object("TextCaretMoved", "", chars(&b.text, b.caret), 0, V::I32(0));
            }
            if (a.anchor, a.caret) != (b.anchor, b.caret) && (a.anchor != a.caret || b.anchor != b.caret) {
                object("TextSelectionChanged", "", 0, 0, V::I32(0));
            }
        }
        if o.is.selected != n.is.selected {
            if let Some(p) = n.parent {
                out.push(Self::event(Some(p), "Object", "SelectionChanged", "", 0, 0, V::I32(0)));
            }
        }
        self.state_changes(n, states(o, before), states(n, self.active), out);
    }
}

fn edit(i: &Item, m: &Msg) -> Option<Answer> {
    let s = i.is.text.as_ref()?.text.clone();
    let at = |n: usize| byte(&s, arg(m, n));
    let string = |n: usize| m.body.get(n).and_then(V::str).unwrap_or_default().to_string();
    let replace = |a: usize, b: usize, with: String| {
        act(i.id, Assist::Select { anchor: a, caret: b })?;
        act(i.id, Assist::Insert(with))
    };
    Some(match m.member.as_str() {
        "SetTextContents" => act(i.id, Assist::SetText(string(0))),
        "InsertText" => replace(at(0), at(0), string(1)),
        "DeleteText" => replace(at(0), at(1), String::new()),
        _ => return None,
    })
}

/// "ListItem" to "list item".
fn words(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_of_text() {
        let s = "Größe ist 5. Ja!\nNeue Zeile";
        let get = |at: &str, unit| {
            let (a, b) = piece(s, s.find(at).unwrap(), unit, &[]);
            &s[a..b]
        };
        assert_eq!([get("ö", 0), get("ö", 1), get("st 5", 1), get("Ja", 2), get("Zei", 3)], ["ö", "Größe ", "ist ", "Ja!\n", "Neue Zeile"]);
        assert_eq!((chars(s, s.find("ist").unwrap()), byte(s, 6), byte(s, -1)), (6, s.find("ist").unwrap(), s.len()));
        assert_eq!(piece("", 0, 1, &[]), (0, 0));
    }

    #[test]
    fn extents_follow_the_lines() {
        let line = |a, b, y| TextLine { range: a..b, rect: Rect { x: 0.0, y, w: 30.0, h: 10.0 }, stops: vec![0.0, 10.0, 15.0, 30.0] };
        let l = [line(0, 3, 0.0), line(3, 6, 10.0)];
        assert_eq!(extent("abcdef", &l, 1, 2), Some(Rect { x: 10.0, y: 0.0, w: 5.0, h: 10.0 }));
        assert_eq!(extent("abcdef", &l, 1, 5), Some(Rect { x: 0.0, y: 0.0, w: 30.0, h: 20.0 }));
        assert_eq!(extent("abcdef", &l, 6, 6), Some(Rect { x: 30.0, y: 10.0, w: 0.0, h: 10.0 }));
    }

    #[test]
    fn the_row_the_arrows_are_at_is_told_by_the_field() {
        let item = |id: u32, parent: Option<u32>, children: &[u32], role: Role| Item {
            id, el: El(id), window: WindowId(0), parent, children: children.to_vec(), name: format!("n{id}"), is: Semantics { role, ..Default::default() },
            rect: Rect::default(), scroll: [0.0; 2], clips: false, can: Can::default(), keys: String::new(),
        };
        let mut a = App::default();
        let mut tell = |lit: Option<u32>, active: u32, items: Vec<Item>| -> Vec<(String, String, String, V)> {
            a.update(Update { items, active: Some((1, active)), lit, ..Default::default() }).into_iter().filter(|m| m.path == App::path(2))
                .map(|m| (m.member, m.body[0].str().unwrap().into(), format!("{:?}", m.body[1]), m.body[3].inner().clone())).collect()
        };
        let tree = vec![item(1, None, &[2, 3], Role::Window), item(2, Some(1), &[], Role::ComboBox), item(3, Some(1), &[4, 5], Role::ListBox), item(4, Some(3), &[], Role::ListBoxOption), item(5, Some(3), &[], Role::ListBoxOption)];
        let at = |id: u32| V::Struct(vec!["".into(), V::Path(App::path(id))]);
        let row = |n: i32, id: u32| ("ActiveDescendantChanged".to_string(), String::new(), format!("{:?}", V::I32(n)), at(id));
        assert_eq!(tell(Some(4), 2, tree).last(), Some(&row(0, 4)), "also to those who come later");
        assert_eq!(tell(Some(5), 2, vec![]), [row(1, 5)]);
        assert_eq!(tell(Some(5), 2, vec![]), []);
        let other = Item { name: "typed".into(), ..item(5, Some(3), &[], Role::ListBoxOption) };
        assert_eq!(tell(Some(5), 2, vec![other]), [row(1, 5)], "something else in the same row");
        assert_eq!(tell(None, 2, vec![]), [("StateChanged".into(), "focused".into(), format!("{:?}", V::I32(1)), V::I32(0))], "back to the field");
    }

    #[test]
    fn roles_have_the_numbers_of_atspi() {
        let of = |r: Role| role(&Item {
            id: 1, el: El(1), window: WindowId(0), parent: None, children: vec![], name: String::new(), is: Semantics { role: r, ..Default::default() },
            rect: Rect::default(), scroll: [0.0; 2], clips: false, can: Can::default(), keys: String::new(),
        });
        assert_eq!([Role::ListBox, Role::ListBoxOption, Role::MenuItemCheckbox, Role::MenuItemRadio, Role::AlertDialog, Role::Region].map(of), [98, 32, 8, 45, 2, 110]);
    }

    /// Others may ask anything at any time, also about things that are changing or gone.
    #[test]
    fn odd_questions_get_an_answer() {
        const WORDS: [&str; 8] = ["", "a", "Größe", "日本語 text", "\u{2022}\u{2022}\u{2022}", "one\ntwo\n", "e\u{301}.  Ja!\n\n", "\u{1F468}\u{200D}\u{1F469}"];
        const ROLES: [Role; 12] = [Role::ListBox, Role::Region, Role::Window, Role::Label, Role::TextInput, Role::Table, Role::Row, Role::Cell, Role::ColumnHeader, Role::List, Role::ListItem, Role::Slider];
        const ASK: [(&str, &str); 38] = [
            ("Accessible", "GetChildAtIndex"), ("Accessible", "GetChildren"), ("Accessible", "GetIndexInParent"), ("Accessible", "GetRole"), ("Accessible", "GetState"),
            ("Accessible", "GetAttributes"), ("Accessible", "GetRelationSet"), ("Accessible", "GetInterfaces"), ("Component", "GetExtents"), ("Component", "Contains"),
            ("Component", "GetAccessibleAtPoint"), ("Action", "GetName"), ("Action", "GetKeyBinding"), ("Text", "GetText"), ("Text", "GetStringAtOffset"),
            ("Text", "GetTextAtOffset"), ("Text", "GetCharacterAtOffset"), ("Text", "GetCharacterExtents"), ("Text", "GetRangeExtents"), ("Text", "GetOffsetAtPoint"),
            ("Text", "GetNSelections"), ("Text", "GetSelection"), ("Text", "GetAttributes"), ("Selection", "GetSelectedChild"), ("Selection", "IsChildSelected"),
            ("Table", "GetAccessibleAt"), ("Table", "GetIndexAt"), ("Table", "GetRowAtIndex"), ("Table", "GetColumnAtIndex"), ("Table", "GetColumnHeader"),
            ("Table", "GetColumnDescription"), ("Table", "GetSelectedRows"), ("Table", "IsSelected"), ("TableCell", "GetColumnHeaderCells"),
            ("TableCell", "GetRowColumnSpan"), ("Cache", "GetItems"), ("Properties", "GetAll"), ("Properties", "Get"),
        ];
        let mut dice = crate::testing::dice();
        for _ in 0..crate::testing::rounds(60) {
            let app = Mutex::new(App { bus: ":1.1".into(), ..Default::default() });
            for _ in 0..12 {
                let mut roll = |n: usize| dice(n);
                let some = |s: &str, n: usize| (0..=s.len()).cycle().skip(n).find(|i| s.is_char_boundary(*i)).unwrap();
                let items = (0..roll(8)).map(|_| {
                    let id = roll(12) as u32 + 1;
                    let words = format!("{}{}", WORDS[roll(8)], WORDS[roll(8)]);
                    let cut = some(&words, roll(20));
                    let line = |a: usize, b: usize, y: f32, stops: bool| TextLine {
                        range: a..b, rect: Rect { x: 0.0, y, w: 50.0, h: 10.0 }, stops: if stops { (0..=words[a..b].chars().count()).map(|i| i as f32 * 7.0).collect() } else { vec![] },
                    };
                    let field = TextContent {
                        anchor: some(&words, roll(20)), caret: some(&words, roll(20)), multiline: roll(2) == 0, password: roll(4) == 0,
                        lines: vec![line(0, cut, 0.0, roll(2) == 0), line(cut, words.len(), 10.0, roll(2) == 0)], text: words.clone(),
                    };
                    let is = Semantics {
                        role: ROLES[roll(12)], text: (roll(2) == 0).then(|| Box::new(field)), number: (roll(3) == 0).then_some((0.5, 0.0, 1.0)),
                        selected: [None, Some(true), Some(false)][roll(3)], place: (roll(3) == 0).then(|| (roll(4) as u32, roll(4) as u32)), ..Default::default()
                    };
                    Item {
                        id, el: El(id), window: WindowId(0), parent: (id > 1).then_some(id / 2), children: [id * 2, id * 2 + 1].into_iter().filter(|c| *c < 13).collect(), name: words, is,
                        rect: Rect { x: roll(100) as f32, y: 0.0, w: roll(200) as f32, h: 40.0 }, scroll: [0.0, roll(30) as f32], clips: roll(2) == 0, can: Can { click: roll(2) == 0, ..Default::default() }, keys: String::new(),
                    }
                }).collect();
                let gone = (0..roll(3)).map(|_| roll(12) as u32 + 1).collect();
                let active = (roll(3) > 0).then(|| (1, roll(12) as u32 + 1));
                for m in app.lock().unwrap().update(Update { items, gone, active, lit: (roll(2) == 0).then(|| roll(12) as u32 + 1), say: vec![] }) {
                    assert_eq!(m.sent().as_ref().map(|d| &d.body), Some(&m.body), "{} {}", m.interface, m.member);
                }
                for _ in 0..40 {
                    let (interface, member) = ASK[roll(ASK.len())];
                    let mut number = || V::I32([roll(12) as i32 - 2, i32::MAX, i32::MIN][if roll(12) > 0 { 0 } else { 1 + roll(2) }]);
                    let (mut body, mut path) = (vec![number(), number(), number()], format!("{PATH}{}", roll(13)));
                    let mut interface = format!("org.a11y.atspi.{interface}");
                    if member == "GetItems" {
                        path = CACHE.into();
                    } else if interface.ends_with("Properties") {
                        interface = PROPS.into();
                        let of = ["Accessible", "Text", "Table", "TableCell", "Value", "Selection", "Action"][roll(7)];
                        body = vec![format!("org.a11y.atspi.{of}").as_str().into(), ["Name", "Parent", "CaretOffset", "NRows", "Position", "CurrentValue"][roll(6)].into()];
                    } else if roll(8) == 0 {
                        path = ROOT.into();
                    }
                    if let Ok(body) = App::answer(&app, &Msg { path, interface, member: member.into(), body, ..Default::default() }) {
                        let m = Msg { kind: SIGNAL, path: "/".into(), body, ..Default::default() };
                        assert_eq!(m.sent().map(|d| d.body), Some(m.body));
                    }
                }
            }
        }
    }
}
