//! All notes as the app knows them, on its own thread. It is told by the disk what is there, and tells it what to write.

use crate::{
    disk::{self, Do, News, TRASH, hash, is_below, is_blank, is_fresh, join, read_index},
    note::{Id, Note, Query, fold, folder_of, name_of, read, text_of},
};
use hayai::{kit::*, *};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc::{Sender, channel}},
    time::{Duration, SystemTime},
};

/// Which notes are shown.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    All,
    Folder(Arc<str>),
    Tag(Arc<str>),
}
impl Place {
    pub fn name(&self) -> String {
        match self {
            Place::All => "All notes".into(),
            Place::Folder(p) => name_of(p).into(),
            Place::Tag(t) => format!("#{t}"),
        }
    }
    fn has(&self, n: &Note) -> bool {
        match self {
            Place::All => true,
            Place::Folder(f) => is_below(n.folder(), f),
            Place::Tag(t) => n.tags.iter().any(|n| is_below(n, t)),
        }
    }
    pub fn save(&self) -> String {
        match self {
            Place::All => String::new(),
            Place::Folder(p) => format!("/{p}"),
            Place::Tag(t) => format!("#{t}"),
        }
    }
    pub fn load(s: &str) -> Place {
        match s.split_at_checked(1) {
            Some(("/", p)) => Place::Folder(p.into()),
            Some(("#", t)) => Place::Tag(t.into()),
            _ => Place::All,
        }
    }
}

/// A note with its text in small letters, which is not there before the files have been read.
type Entry = (Id, Arc<Note>, Option<Arc<str>>);

/// The text of a note that is or was in the editor.
struct Open {
    buffer: TextBuffer,
    /// Hash of the file it belongs to.
    base: Cell<u64>,
    /// There is something in it that is not saved.
    dirty: Signal<bool>,
    /// Hash of a text that came from the file and needs no saving.
    given: Cell<Option<u64>>,
    _scope: Scope,
}

pub struct Inner {
    pub root: PathBuf,
    orders: Sender<Do>,
    next: Cell<Id>,
    notes: RefCell<HashMap<Id, Entry>>,
    ids: RefCell<HashMap<Arc<str>, Id>>,
    open: RefCell<HashMap<Id, Rc<Open>>>,
    /// Goes up when anything about the notes changes.
    pub(crate) version: Signal<u64>,
    /// All notes, newest first.
    sorted: Signal<Rc<Vec<Entry>>>,
    pub folders: Signal<Rc<Vec<Arc<str>>>>,
    /// The files have been read.
    pub ready: Signal<bool>,
    /// What went wrong and what can be taken back, for the window to say.
    pub said: Signal<Option<Said>>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Said {
    Failed(String),
    /// Where they lie now, and where they were.
    Removed(Vec<(Arc<str>, Arc<str>)>),
    Both(Arc<str>, Arc<str>),
}

/// There is one for as long as the app runs.
#[derive(Clone, Copy)]
pub struct Store(&'static Inner);
impl std::ops::Deref for Store {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        self.0
    }
}

/// What is known before the first window: read by `main` in a moment, whatever the number of notes.
pub struct Start {
    root: PathBuf,
    index: PathBuf,
    known: Option<(Vec<Note>, Vec<Arc<str>>)>,
}
/// A short name for a folder of notes, for what is remembered of it.
pub fn mark_of(root: &std::path::Path) -> String {
    let mut h = DefaultHasher::new();
    root.hash(&mut h);
    format!("{:016x}", h.finish())
}
impl Start {
    pub fn new(root: PathBuf) -> Start {
        let index = cache_folder("hayai-notes").join(format!("{}.index", mark_of(&root)));
        Start::with(root, index)
    }
    /// With another place for what the app remembers of the folder.
    pub fn with(root: PathBuf, index: PathBuf) -> Start {
        Start { known: read_index(&index), root, index }
    }
}

impl Store {
    /// Call it inside `run` or a test.
    pub fn new(s: Start) -> Store {
        let (orders, gets) = channel();
        let (notes, folders) = s.known.unwrap_or_default();
        let version = signal(0);
        let store = Store(Box::leak(Box::new(Inner {
            root: s.root.clone(), orders, next: Cell::new(0), notes: Default::default(), ids: Default::default(), open: Default::default(), version, sorted: signal(Rc::default()),
            folders: signal(Rc::new(folders)), ready: signal(false), said: signal(None),
        })));
        notes.into_iter().for_each(|n| _ = store.put(n, None));
        effect(move || {
            version.get();
            let mut all: Vec<Entry> = store.notes.borrow().values().cloned().collect();
            all.sort_unstable_by(|a, b| b.1.modified.cmp(&a.1.modified).then_with(|| a.1.path.cmp(&b.1.path)));
            store.sorted.set(Rc::new(all));
        });
        let first = std::fs::create_dir_all(&s.root);
        if let Err(e) = first {
            store.said.set(Some(Said::Failed(format!("Could not open “{}”: {e}", s.root.display()))));
        }
        disk::start(s.root.clone(), s.index, mailbox(move |n| store.hear(n)), gets);
        // It starts by saying that anything may have changed, so everything is read once. Not while the first picture is made, if
        // that can already show something.
        let wait = if store.notes.borrow().is_empty() { Duration::ZERO } else { Duration::from_millis(40) };
        let root = s.root;
        after(wait, move || watch_files(root, move |paths| store.order(Do::Look(paths))));
        let last = store.orders.clone();
        at_end(move || {
            let (done, wait) = channel();
            if last.send(Do::Finish(done)).is_ok() {
                _ = wait.recv_timeout(Duration::from_secs(5));
            }
        });
        store
    }
    fn order(&self, o: Do) {
        _ = self.orders.send(o);
    }
    fn changed(&self) {
        self.version.update(|v| *v += 1);
    }

    /// A note that is new or has changed. Returns whether anything has.
    fn put(&self, n: Note, body: Option<Arc<str>>) -> (Id, bool) {
        let id = *self.ids.borrow_mut().entry(n.path.clone()).or_insert_with(|| {
            self.next.set(self.next.get() + 1);
            self.next.get()
        });
        let mut notes = self.notes.borrow_mut();
        let old = notes.get(&id);
        let same = old.is_some_and(|o| *o.1 == n && (o.2 == body || body.is_none()));
        if !same {
            let body = body.or_else(|| old?.2.clone());
            notes.insert(id, (id, Arc::new(n), body));
        }
        (id, !same)
    }
    fn drop_note(&self, id: Id) {
        if let Some(n) = self.notes.borrow_mut().remove(&id) {
            self.ids.borrow_mut().remove(&n.1.path);
        }
        self.open.borrow_mut().remove(&id);
    }
    fn moved(&self, from: &str, to: &str) {
        let all: Vec<Entry> = self.notes.borrow().values().filter(|n| is_below(&n.1.path, from)).cloned().collect();
        for (id, note, body) in all {
            let path: Arc<str> = format!("{to}{}", &note.path[from.len()..]).into();
            let mut ids = self.ids.borrow_mut();
            ids.remove(&note.path);
            // What was found there meanwhile is the same note.
            if let Some(other) = ids.insert(path.clone(), id).filter(|o| *o != id) {
                self.notes.borrow_mut().remove(&other);
            }
            self.notes.borrow_mut().insert(id, (id, Arc::new(Note { path, ..(*note).clone() }), body));
        }
    }

    /// News from the disk.
    fn hear(&self, n: News) {
        match n {
            News::Notes { found, gone, folders, first } => {
                let mut changed = false;
                // Files that were moved by someone else keep their place in the app.
                for g in &gone {
                    let Some(old) = self.at(g) else { continue };
                    let to = found.iter().find(|f| f.0.modified == old.modified && f.0.size == old.size && f.0.title == old.title && !self.ids.borrow().contains_key(&f.0.path));
                    if let Some((new, _)) = to {
                        self.moved(g, &new.path);
                    } else if !self.is_dirty(g) {
                        let id = self.ids.borrow()[g];
                        self.drop_note(id);
                    }
                    changed = true;
                }
                if first {
                    let there: HashSet<&Arc<str>> = found.iter().map(|f| &f.0.path).collect();
                    let away: Vec<Id> = self.ids.borrow().iter().filter(|(p, _)| !there.contains(p) && !is_fresh(p)).map(|i| *i.1).collect();
                    changed |= !away.is_empty();
                    away.into_iter().for_each(|i| self.drop_note(i));
                }
                for (n, body) in found {
                    changed |= self.put(n, Some(body)).1;
                }
                if **self.folders.peek() != folders {
                    self.folders.set(Rc::new(folders));
                }
                if changed {
                    self.changed();
                }
                self.ready.set(true);
            }
            News::Outside { path, text } => {
                let Some(o) = self.opened(&path).filter(|o| !o.dirty.peek()) else { return };
                o.give(&text);
            }
            News::Saved { note, body, hash: h } => {
                if let Some(o) = self.opened(&note.path) {
                    o.base.set(h);
                    if hash(&text_of(&o.buffer.peek())) == h {
                        o.dirty.set(false);
                    }
                }
                self.put(note, Some(body));
                self.changed();
            }
            News::Moved(all) => {
                all.iter().for_each(|(a, b)| self.moved(a, b));
                self.changed();
            }
            News::Removed(all) => {
                for (_, was) in &all {
                    let ids: Vec<Id> = self.ids.borrow().iter().filter(|(p, _)| is_below(p, was)).map(|i| *i.1).collect();
                    ids.into_iter().for_each(|i| self.drop_note(i));
                }
                self.changed();
                if !all.is_empty() {
                    self.said.set(Some(Said::Removed(all)));
                }
            }
            News::Both { path, other } => self.said.set(Some(Said::Both(path, other))),
            News::Failed(s) => self.said.set(Some(Said::Failed(s))),
        }
    }

    // ---- What the lists show ----

    /// Notes of a place, newest first.
    pub fn list(&self, place: &Place) -> Rc<Vec<Id>> {
        self.sorted.with(|all| Rc::new(all.iter().filter(|n| place.has(&n.1)).map(|n| n.0).collect()))
    }
    /// The same for what is looked for, the best first. The work is done by other threads.
    pub fn find(&self, place: Place, q: Query, done: impl FnOnce(Rc<Vec<Id>>) + 'static) {
        let all: Vec<Entry> = self.sorted.with(|all| (**all).clone());
        background(move || find(&all, &place, &q), move |ids| done(Rc::new(ids)));
    }
    pub fn note(&self, id: Id) -> Option<Arc<Note>> {
        self.sorted.get();
        self.peek(id)
    }
    pub fn peek(&self, id: Id) -> Option<Arc<Note>> {
        self.notes.borrow().get(&id).map(|n| n.1.clone())
    }
    fn at(&self, path: &str) -> Option<Arc<Note>> {
        self.peek(*self.ids.borrow().get(path)?)
    }
    pub fn id_of(&self, path: &str) -> Option<Id> {
        self.ids.borrow().get(path).copied()
    }
    /// How many notes there are in each folder with those below it, and with each tag.
    pub fn counts(&self) -> (HashMap<Arc<str>, usize>, BTreeMap<Arc<str>, usize>, usize) {
        self.sorted.with(|all| {
            let (mut own, mut tags) = (HashMap::<&str, usize>::new(), BTreeMap::<Arc<str>, usize>::new());
            for n in all.iter() {
                *own.entry(n.1.folder()).or_default() += 1;
                n.1.tags.iter().for_each(|t| *tags.entry(t.clone()).or_default() += 1);
            }
            let folders = self.folders.with(|f| f.iter().map(|f| (f.clone(), own.iter().filter(|o| is_below(o.0, f)).map(|o| o.1).sum())).collect());
            (folders, tags, all.len())
        })
    }
    /// Notes whose title has all these words, newest first.
    pub fn named(&self, words: &str, most: usize) -> Vec<Arc<Note>> {
        let q = fold(words);
        let fits = |n: &Note| { let t = fold(&n.title); q.split_whitespace().all(|w| t.contains(w)) };
        self.sorted.with(|all| all.iter().filter(|n| fits(&n.1)).take(most).map(|n| n.1.clone()).collect())
    }
    /// The words around what was looked for in a note, and where they are in them.
    pub fn snippet(&self, id: Id, q: &Query) -> Option<(String, Vec<Range<usize>>)> {
        let n = self.peek(id)?;
        // Only rows in view ask for it, and the files have just been read.
        let text = match self.open.borrow().get(&id) {
            Some(o) => text_of(&o.buffer.peek()),
            None if n.size > 1 << 20 => return None,
            None => std::fs::read_to_string(self.root.join(&*n.path)).ok()?,
        };
        q.snippet(&text)
    }

    // ---- Editing ----

    fn opened(&self, path: &str) -> Option<Rc<Open>> {
        self.open.borrow().get(self.ids.borrow().get(path)?).cloned()
    }
    fn is_dirty(&self, path: &str) -> bool {
        self.opened(path).is_some_and(|o| o.dirty.peek())
    }
    /// The text of a note. What was written in it can be undone as long as the app runs.
    pub fn open(&self, id: Id) -> Option<TextBuffer> {
        let path = self.peek(id)?.path.clone();
        let known = self.open.borrow().get(&id).cloned();
        if let Some(o) = known.as_ref().filter(|o| o.dirty.peek()) {
            return Some(o.buffer.clone());
        }
        let text = match std::fs::read(self.root.join(&*path)) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(_) if is_fresh(&path) => "# ".into(),
            // It was there the last time. The list does not know better yet.
            Err(_) if !self.ready.peek() => return None,
            Err(e) => {
                self.said.set(Some(Said::Failed(format!("Could not open “{}”: {e}", name_of(&path)))));
                return None;
            }
        };
        let h = hash(&text);
        self.order(Do::Open(path, h));
        let o = known.unwrap_or_else(|| {
            let (me, buffer) = (*self, TextBuffer::from(text.as_str()));
            // It belongs to the store and not to the window that asked for it.
            let (dirty, keep) = untrack(|| scope(|| {
                let dirty = signal(false);
                let (b, first) = (buffer.clone(), Cell::new(true));
                effect(move || {
                    let text = b.text();
                    if !first.replace(false) {
                        untrack(|| me.written(id, text));
                    }
                });
                dirty
            }));
            let o = Rc::new(Open { buffer, base: Cell::new(h), dirty, given: Cell::new(None), _scope: keep });
            self.open.borrow_mut().insert(id, o.clone());
            o
        });
        o.give(&text);
        Some(o.buffer.clone())
    }
    /// The text changed, through typing or because the file did.
    fn written(&self, id: Id, text: Rope) {
        let Some(o) = self.open.borrow().get(&id).cloned() else { return };
        if o.given.take().is_some_and(|h| h == hash(&text_of(&text))) {
            return;
        }
        o.dirty.set(true);
        if let Some(n) = self.peek(id) {
            self.order(Do::Save { path: n.path.clone(), text, base: o.base.get() });
        }
    }
    /// Whether everything written in a note is on the disk.
    pub fn is_saved(&self, id: Id) -> bool {
        self.version.get();
        self.open.borrow().get(&id).is_none_or(|o| !o.dirty.get())
    }
    /// Nobody looks at the note any more.
    pub fn leave(&self, id: Id) {
        let Some(n) = self.peek(id) else { return };
        let blank = self.open.borrow().get(&id).is_some_and(|o| is_blank(&text_of(&o.buffer.peek())));
        self.order(Do::Leave(n.path.clone()));
        if is_fresh(&n.path) && blank {
            self.drop_note(id);
            self.changed();
        }
    }
    /// A note nobody has written in yet. Its file comes with the first words, and gets its name from them.
    pub fn new_note(&self, place: &Place) -> Id {
        let folder = match place {
            Place::Folder(f) => f,
            _ => "",
        };
        let (date, time) = local_time(SystemTime::now());
        let now = crate::note::millis(SystemTime::now());
        let path = join(folder, &format!("New note {date} {:02}{:02} {:05}.md", time.hour(), time.minute(), now % 60_000));
        let tag = if let Place::Tag(t) = place { vec![t.clone()] } else { vec![] };
        let id = self.put(Note { title: "New note".into(), modified: now, tags: tag, ..read(&path, "", now) }, None).0;
        self.changed();
        if let Place::Tag(t) = place && let Some(b) = self.open(id) {
            b.replace(0..b.peek().len(), &format!("# \n\n#{t}\n"));
        }
        id
    }
    /// Notes into a folder.
    pub fn move_notes(&self, ids: &[Id], folder: &str) {
        let all = ids.iter().filter_map(|i| self.peek(*i)).filter(|n| n.folder() != folder).map(|n| (n.path.clone(), join(folder, name_of(&n.path)).into())).collect::<Vec<_>>();
        if !all.is_empty() {
            self.order(Do::Move(all));
        }
    }
    /// Another name for a folder, or another place.
    pub fn rename_folder(&self, from: &str, to: &str) {
        if from != to && !is_below(to, from) {
            self.order(Do::Move(vec![(from.into(), to.into())]));
        }
    }
    pub fn new_folder(&self, path: &str) {
        self.order(Do::NewFolder(path.into()));
    }
    pub fn remove(&self, ids: &[Id]) {
        let all = ids.iter().filter_map(|i| self.peek(*i)).map(|n| n.path.clone()).collect::<Vec<_>>();
        // One without a file is just gone.
        ids.iter().filter(|i| self.peek(**i).is_some_and(|n| is_fresh(&n.path) && n.size == 0)).for_each(|i| self.drop_note(*i));
        self.changed();
        self.order(Do::Remove(all));
    }
    pub fn remove_folder(&self, path: &str) {
        self.order(Do::Remove(vec![path.into()]));
    }
    pub fn restore(&self, all: Vec<(Arc<str>, Arc<str>)>) {
        self.order(Do::Restore(all));
    }
    /// Waits until everything is written. For tests.
    pub fn finish(&self) {
        let (done, wait) = channel();
        self.order(Do::Finish(done));
        _ = wait.recv_timeout(Duration::from_secs(20));
    }
    pub fn trash(&self) -> PathBuf {
        self.root.join(TRASH)
    }
}

impl Open {
    /// Shows what is in the file now.
    fn give(&self, text: &str) {
        let h = hash(text);
        self.base.set(h);
        if hash(&text_of(&self.buffer.peek())) != h {
            self.given.set(Some(h));
            self.buffer.set(text);
        }
    }
}

/// The search itself: several threads go through all texts.
pub fn find(all: &[Entry], place: &Place, q: &Query) -> Vec<Id> {
    let threads = (all.len() / 500).clamp(1, 6);
    let part = |c: &[Entry]| -> Vec<(u32, i64, Id)> {
        c.iter().filter(|n| place.has(&n.1)).filter_map(|n| Some((q.fits(&n.1, n.2.as_deref().unwrap_or(""))?, n.1.modified, n.0))).collect()
    };
    let mut hits = std::thread::scope(|s| {
        let all: Vec<_> = all.chunks(all.len().div_ceil(threads).max(1)).map(|c| s.spawn(move || part(c))).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect::<Vec<_>>()
    });
    hits.sort_unstable_by(|a, b| (b.0, b.1, b.2).cmp(&(a.0, a.1, a.2)));
    hits.into_iter().map(|h| h.2).collect()
}

/// The folder something is in, and what it is called: for "Work/2026" "Work" and "2026".
pub fn parts(path: &str) -> (&str, &str) {
    (folder_of(path), name_of(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hayai::testing::TestApp;
    use std::fs;

    /// A folder with a few notes, gone at the end.
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }
    struct Test {
        app: TestApp,
        store: Store,
        at: Folder,
    }
    impl Test {
        fn new(name: &str, files: &[(&str, &str)]) -> Test {
            let at = std::env::temp_dir().join(format!("hayai-notes-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&at);
            fs::create_dir_all(at.join("notes")).unwrap();
            let t = Folder(at);
            for (p, text) in files {
                t.write(p, text);
            }
            Test::on(t)
        }
        fn on(at: Folder) -> Test {
            let mut store = None;
            let app = TestApp::new(100.0, 100.0, || {
                store = Some(Store::new(Start::with(at.0.join("notes"), at.0.join("index"))));
                col()
            });
            let mut t = Test { app, store: store.unwrap(), at };
            t.until(|s| s.ready.peek());
            t
        }
        /// Waits for something that other threads bring about.
        #[track_caller]
        fn until(&mut self, f: impl Fn(Store) -> bool) {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                self.app.advance_ms(3);
                if f(self.store) {
                    return;
                }
                assert!(std::time::Instant::now() < end, "it never happened: {:?} {:?}", self.paths(), self.store.said.peek());
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        fn paths(&self) -> Vec<String> {
            let mut p: Vec<String> = self.store.ids.borrow().keys().map(|p| p.to_string()).collect();
            p.sort();
            p
        }
        fn id(&self, path: &str) -> Id {
            self.store.id_of(path).unwrap_or_else(|| panic!("no {path} in {:?}", self.paths()))
        }
        fn read(&self, p: &str) -> String {
            self.at.read(p)
        }
    }
    impl Folder {
        fn write(&self, p: &str, text: &str) {
            let p = self.0.join("notes").join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fn read(&self, p: &str) -> String {
            fs::read_to_string(self.0.join("notes").join(p)).unwrap_or_else(|e| format!("{e}"))
        }
    }
    fn text(b: &TextBuffer) -> String {
        text_of(&b.peek())
    }

    #[test]
    fn what_is_written_is_on_the_disk() {
        let mut t = Test::new("save", &[("a.md", "# One\n"), ("Work/b.md", "# Two #x\n")]);
        assert_eq!((t.paths(), t.store.folders.peek().len()), (vec!["Work/b.md".into(), "a.md".into()], 1));
        let id = t.id("a.md");
        let b = t.store.open(id).unwrap();
        b.replace(6..6, "more");
        t.app.update();
        assert!(!t.store.is_saved(id));
        t.until(|s| s.is_saved(id));
        assert_eq!((t.read("a.md").as_str(), &*t.store.peek(id).unwrap().preview), ("# One\nmore", "more"));
        // Undone, that is saved as well.
        assert!(b.undo());
        t.until(|s| s.is_saved(id) && s.peek(id).unwrap().preview.is_empty());
        assert_eq!(t.read("a.md"), "# One\n");
        // At the end nothing waits.
        b.replace(6..6, "last words");
        t.app.update();
        t.store.finish();
        assert_eq!(t.read("a.md"), "# One\nlast words");
        assert_eq!(fs::read_dir(t.at.0.join("notes")).unwrap().count(), 2);
    }

    #[test]
    fn changes_from_outside_arrive_and_nothing_is_lost() {
        let mut t = Test::new("outside", &[("a.md", "# One\nold\n"), ("b.md", "# Two\n")]);
        let id = t.id("a.md");
        let b = t.store.open(id).unwrap();
        t.at.write("a.md", "# One\nnew\n");
        t.until(|_| text(&b) == "# One\nnew\n");
        assert!(t.store.is_saved(id));
        // Both write at the same time: one keeps the name, the other is next to it.
        b.replace(0..0, "mine ");
        t.app.update();
        t.at.write("a.md", "# One\ntheirs\n");
        t.until(|s| s.is_saved(id) && s.id_of("a (changed elsewhere).md").is_some());
        assert_eq!((t.read("a.md").as_str(), t.read("a (changed elsewhere).md").as_str()), ("mine # One\nnew\n", "# One\ntheirs\n"));
        assert!(matches!(t.store.said.peek(), Some(Said::Both(..))));
        // A file that comes, one that is moved, and one that goes.
        t.at.write("Deep/er/c.md", "# Three\n");
        t.until(|s| s.id_of("Deep/er/c.md").is_some() && s.folders.peek().len() == 2);
        let two = t.id("b.md");
        fs::rename(t.at.0.join("notes/b.md"), t.at.0.join("notes/Deep/b.md")).unwrap();
        t.until(|s| s.id_of("Deep/b.md") == Some(two) && s.id_of("b.md").is_none());
        fs::remove_dir_all(t.at.0.join("notes/Deep")).unwrap();
        t.until(|s| s.folders.peek().is_empty() && s.peek(two).is_none());
        // A file that is deleted while somebody writes in it is there again.
        b.replace(0..0, "still ");
        t.app.update();
        fs::remove_file(t.at.0.join("notes/a.md")).unwrap();
        t.until(|s| s.is_saved(id));
        assert_eq!(t.read("a.md"), "still mine # One\nnew\n");
    }

    #[test]
    fn new_notes_get_their_name_from_what_is_in_them() {
        let mut t = Test::new("new", &[("Tea.md", "# Tea\n"), ("Work/x.md", "x")]);
        let id = t.store.new_note(&Place::Folder("".into()));
        let b = t.store.open(id).unwrap();
        b.replace(2..2, "Tea");
        t.app.update();
        t.store.leave(id);
        // Written on while its file gets another name.
        t.until(|s| s.id_of("Tea 2.md") == Some(id));
        b.replace(5..5, " and cake");
        t.app.update();
        t.until(|s| s.is_saved(id));
        assert_eq!((t.paths(), t.read("Tea 2.md")), (vec!["Tea 2.md".to_string(), "Tea.md".into(), "Work/x.md".into()], "# Tea and cake".into()));
        // An order that still has the old name reaches the note.
        let id = t.store.new_note(&Place::Folder("Work".into()));
        let b = t.store.open(id).unwrap();
        b.replace(2..2, "Quick");
        t.app.update();
        t.store.leave(id);
        t.store.finish();
        b.replace(7..7, "er");
        t.app.update();
        t.store.finish();
        assert_eq!(t.read("Work/Quick.md"), "# Quicker");
        assert_eq!(fs::read_dir(t.at.0.join("notes/Work")).unwrap().count(), 2);
        t.until(|s| s.id_of("Work/Quick.md") == Some(id));
        // Nothing was written: nothing stays.
        let id = t.store.new_note(&Place::All);
        t.store.open(id).unwrap();
        t.store.leave(id);
        t.store.finish();
        t.app.update();
        assert!(t.store.peek(id).is_none() && t.paths().len() == 4, "{:?}", t.paths());
    }

    #[test]
    fn moved_deleted_and_taken_back() {
        let mut t = Test::new("move", &[("a.md", "# A\n"), ("Work/a.md", "# B\n"), ("Work/In/c.md", "# C\n")]);
        let (a, c) = (t.id("a.md"), t.id("Work/In/c.md"));
        let b = t.store.open(a).unwrap();
        b.replace(4..4, "typed just before");
        t.app.update();
        t.store.move_notes(&[a], "Work");
        t.until(|s| s.id_of("Work/a 2.md") == Some(a));
        assert_eq!((t.read("Work/a 2.md").as_str(), t.read("Work/a.md").as_str()), ("# A\ntyped just before", "# B\n"));
        t.store.rename_folder("Work", "Play");
        t.until(|s| s.id_of("Play/In/c.md") == Some(c) && s.folders.peek().iter().any(|f| **f == *"Play/In") && s.folders.peek().len() == 2);
        // Typing goes on in the note, wherever it is now.
        b.replace(4..4, "and after ");
        t.app.update();
        t.until(|s| s.is_saved(a));
        assert_eq!(t.read("Play/a 2.md"), "# A\nand after typed just before");
        t.store.remove_folder("Play");
        t.until(|s| s.said.peek().is_some());
        assert!(t.paths().is_empty() && t.store.folders.peek().is_empty());
        let Some(Said::Removed(gone)) = t.store.said.peek() else { panic!() };
        t.store.restore(gone);
        t.until(|s| s.id_of("Play/In/c.md").is_some() && s.id_of("Play/a 2.md").is_some());
        assert_eq!(t.read("Play/a 2.md"), "# A\nand after typed just before");
    }

    #[test]
    fn the_next_start_knows_everything_at_once() {
        let mut t = Test::new("index", &[("a.md", "# One #x\nwords\n"), ("Work/b.md", "# Two\n")]);
        t.store.finish();
        t.app.update();
        let (notes, folders) = read_index(&t.at.0.join("index")).unwrap();
        assert_eq!((notes.len(), folders.len(), notes.iter().any(|n| *n == *t.store.peek(t.id("a.md")).unwrap())), (2, 1, true));
        // What changed while the app was not there is noticed.
        let at = Folder(t.at.0.clone());
        std::mem::forget(std::mem::replace(&mut t.at, Folder(PathBuf::from("/nonexistent"))));
        fs::remove_file(at.0.join("notes/a.md")).unwrap();
        at.write("new.md", "# New\n");
        let t = Test::on(at);
        assert_eq!(t.paths(), ["Work/b.md", "new.md"]);
        // Half an index is none.
        let i = t.at.0.join("index");
        let whole = fs::read(&i).unwrap();
        for n in [0, 5, 16, whole.len() / 2, whole.len() - 1] {
            fs::write(&i, &whole[..n]).unwrap();
            _ = read_index(&i);
        }
    }

    #[test]
    fn places_and_words_find_notes() {
        let mut t = Test::new("find", &[("a.md", "# Tea\nabout kyoto #trip/japan\n"), ("Work/b.md", "# Kyoto\nplan\n"), ("Work/In/c.md", "# Other\ntea in kyoto\n")]);
        let names = |s: Store, ids: &[Id]| ids.iter().map(|i| s.peek(*i).unwrap().title.to_string()).collect::<Vec<_>>().join(" ");
        let list = |p: &str| { let mut l = names(t.store, &t.store.list(&Place::load(p))).split(' ').map(String::from).collect::<Vec<_>>(); l.sort(); l.join(" ") };
        assert_eq!([list(""), list("/Work"), list("/Work/In"), list("#trip"), list("#tri")], ["Kyoto Other Tea", "Kyoto Other", "Other", "Tea", ""]);
        let found = Rc::new(RefCell::new(None));
        let mut find = |p: &str, q: &str| {
            let to = found.clone();
            t.store.find(Place::load(p), Query::new(q), move |ids| *to.borrow_mut() = Some(ids));
            t.until(|_| found.borrow().is_some());
            names(t.store, &found.take().unwrap())
        };
        assert_eq!([find("/Work", "kyoto"), find("", "kyoto tea #trip"), find("", "sake")], ["Kyoto Other", "Tea", ""]);
        assert!(find("", "kyoto").starts_with("Kyoto "), "one that is called so comes first");
        let id = t.id("Work/In/c.md");
        assert_eq!(t.store.snippet(id, &Query::new("kyoto")).unwrap(), ("tea in kyoto".into(), vec![7..12]));
        let (folders, tags, all) = t.store.counts();
        assert_eq!((folders["Work"], folders["Work/In"], tags["trip/japan"], all), (2, 1, 1, 3));
    }
}
