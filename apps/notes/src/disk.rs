//! Everything that touches files, on a thread of its own: reading the folder, noticing changes, saving. Orders are carried out
//! one after the other, so nothing can overtake a save.

use crate::note::{Note, file_name, fold, folder_of, millis, name_of, read, text_of};
use hayai::{Mailbox, Rope, write_file};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::{Receiver, RecvTimeoutError, Sender, channel}},
    time::{Duration, Instant},
};

/// Typing has to pause this long before it is saved, but no change waits longer than `LONGEST`.
const PAUSE: Duration = Duration::from_millis(250);
const LONGEST: Duration = Duration::from_millis(1500);
/// Where deleted notes go, in the folder of the notes.
pub const TRASH: &str = ".trash";

/// What the app wants.
pub enum Do {
    /// These changed, or anything may have if there are none.
    Look(Vec<PathBuf>),
    /// The app shows the text of a note, and this is the hash of it: tell when the file changes.
    Open(Arc<str>, u64),
    /// A text to be saved, and the hash of the file it was made from.
    Save { path: Arc<str>, text: Rope, base: u64 },
    /// Nobody writes in it any more. A new one now gets its name from what is in it.
    Leave(Arc<str>),
    /// Notes and folders to other places.
    Move(Vec<(Arc<str>, Arc<str>)>),
    NewFolder(Arc<str>),
    /// Notes or folders to the trash.
    Remove(Vec<Arc<str>>),
    /// Back from there: where it lies in the trash, and where it was.
    Restore(Vec<(Arc<str>, Arc<str>)>),
    /// Everything up to here is done, and what waited is saved.
    Finish(Sender<()>),
}
/// What there is to know for the app.
pub enum News {
    /// Notes that are new or changed, with their folded text, and those that are gone. `first`: there are no others.
    Notes { found: Vec<(Note, Arc<str>)>, gone: Vec<Arc<str>>, folders: Vec<Arc<str>>, first: bool },
    /// The file of a note that was opened has another text now.
    Outside { path: Arc<str>, text: String },
    Saved { note: Note, body: Arc<str>, hash: u64 },
    Moved(Vec<(Arc<str>, Arc<str>)>),
    /// For taking it back: where they lie now, and where they were.
    Removed(Vec<(Arc<str>, Arc<str>)>),
    /// Someone else wrote into the same note at the same time. Theirs is kept in a file next to it.
    Both { path: Arc<str>, other: Arc<str> },
    Failed(String),
}

pub fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
pub fn is_note(p: &str) -> bool {
    !name_of(p).starts_with('.') && [".md", ".markdown", ".txt"].iter().any(|e| p.len() > e.len() && p.is_char_boundary(p.len() - e.len()) && p[p.len() - e.len()..].eq_ignore_ascii_case(e))
}
/// Nothing in it but the marks of a heading.
pub fn is_blank(text: &str) -> bool {
    text.chars().all(|c| c == '#' || c.is_whitespace())
}
/// Of a new note that has no name yet.
pub fn is_fresh(path: &str) -> bool {
    name_of(path).starts_with("New note ")
}

struct Waiting {
    text: Rope,
    base: u64,
    first: Instant,
    last: Instant,
}

pub struct Disk {
    root: PathBuf,
    index: PathBuf,
    news: Box<dyn Fn(News) + Send>,
    /// When files were last changed and how large they were, to read only what is new.
    known: HashMap<Arc<str>, Note>,
    folders: Vec<Arc<str>>,
    /// Where notes went, for orders that were given before the app knew.
    moved: HashMap<Arc<str>, Arc<str>>,
    /// Hash of what this app last wrote to a file.
    wrote: HashMap<Arc<str>, u64>,
    /// Notes the app has a text of, with the hash of the file as the app knows it.
    open: HashMap<Arc<str>, u64>,
    waiting: BTreeMap<Arc<str>, Waiting>,
    index_is_old: bool,
    /// Everything was looked at once.
    looked: bool,
}

/// Starts the thread. It ends when the sender is gone, or with `Finish`.
pub fn start(root: PathBuf, index: PathBuf, news: Mailbox<News>, orders: Receiver<Do>) {
    let disk = Disk::new(root, index, Box::new(move |n| news.send(n)));
    _ = std::thread::Builder::new().name("disk".into()).spawn(move || disk.run(orders));
}

impl Disk {
    pub fn new(root: PathBuf, index: PathBuf, news: Box<dyn Fn(News) + Send>) -> Disk {
        Disk { root, index, news, known: HashMap::new(), folders: vec![], moved: HashMap::new(), wrote: HashMap::new(), open: HashMap::new(), waiting: BTreeMap::new(), index_is_old: false, looked: false }
    }
    pub fn run(mut self, orders: Receiver<Do>) {
        loop {
            let due = self.waiting.values().map(|w| (w.last + PAUSE).min(w.first + LONGEST)).min();
            let next = match due {
                None => orders.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(d) => orders.recv_timeout(d.saturating_duration_since(Instant::now())),
            };
            match next {
                Ok(o) => self.carry_out(o),
                Err(RecvTimeoutError::Timeout) => self.save_due(Instant::now()),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.finish();
    }

    fn tell(&self, n: News) {
        (self.news)(n)
    }
    fn failed(&self, what: &str, path: &str, e: io::Error) {
        self.tell(News::Failed(format!("{what} “{}”: {e}", name_of(path))));
    }
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// Where a note is that was at a place when the app last heard of it.
    fn now_at(&self, mut path: Arc<str>) -> Arc<str> {
        while !self.at(&path).exists() && let Some(p) = self.moved.get(&path) {
            path = p.clone();
        }
        path
    }

    pub fn carry_out(&mut self, o: Do) {
        match o {
            Do::Look(paths) => self.look(paths),
            Do::Open(path, h) => {
                let path = self.now_at(path);
                self.open.insert(path.clone(), h);
                // It may have changed after the app read it and before this order came. Then a look has seen that already, and
                // did not know that anybody wanted to hear about it.
                if let Ok(b) = fs::read(self.at(&path)) {
                    self.changed_outside(&path, &String::from_utf8_lossy(&b));
                }
            }
            Do::Save { path, text, base } => {
                let path = self.now_at(path);
                let now = Instant::now();
                self.open.entry(path.clone()).or_insert(base);
                let w = self.waiting.entry(path).or_insert(Waiting { text: text.clone(), base, first: now, last: now });
                (w.text, w.last, w.base) = (text, now, base);
            }
            Do::Leave(path) => {
                let path = self.now_at(path);
                self.save_one(&path);
                self.name(&path);
            }
            Do::Move(all) => {
                let done = all.into_iter().filter_map(|(from, to)| {
                    self.save_below(&from);
                    let to = self.free(&to);
                    match self.rename(&from, &to) {
                        Ok(()) => Some((from, to)),
                        Err(e) => {
                            self.failed("Could not move", &from, e);
                            None
                        }
                    }
                }).collect();
                self.tell(News::Moved(done));
                self.look_for_folders();
            }
            Do::NewFolder(path) => {
                if let Err(e) = fs::create_dir_all(self.at(&path)) {
                    self.failed("Could not make the folder", &path, e);
                }
                self.look_for_folders();
            }
            Do::Remove(all) => {
                let done = all.into_iter().filter_map(|from| {
                    self.save_below(&from);
                    let to = self.free(&format!("{TRASH}/{}", name_of(&from)));
                    // One that was never saved has no file.
                    if !self.at(&from).exists() {
                        return None;
                    }
                    match self.rename(&from, &to) {
                        Ok(()) => Some((to, from)),
                        Err(e) => {
                            self.failed("Could not delete", &from, e);
                            None
                        }
                    }
                }).collect();
                self.tell(News::Removed(done));
                self.look_for_folders();
            }
            Do::Restore(all) => {
                for (from, to) in all {
                    let to = self.free(&to);
                    if let Err(e) = self.rename(&from, &to) {
                        self.failed("Could not bring back", &to, e);
                    }
                }
                self.look(vec![]);
            }
            Do::Finish(done) => {
                self.finish();
                _ = done.send(());
            }
        }
    }

    fn finish(&mut self) {
        for p in self.waiting.keys().cloned().collect::<Vec<_>>() {
            self.save_one(&p);
        }
        for p in self.open.keys().filter(|p| is_fresh(p)).cloned().collect::<Vec<_>>() {
            self.name(&p);
        }
        self.write_index();
    }

    // ---- Saving ----

    fn save_due(&mut self, now: Instant) {
        for p in self.waiting.iter().filter(|(_, w)| now >= (w.last + PAUSE).min(w.first + LONGEST)).map(|w| w.0.clone()).collect::<Vec<_>>() {
            self.save_one(&p);
        }
    }
    fn save_below(&mut self, path: &str) {
        for p in self.waiting.keys().filter(|p| is_below(p, path)).cloned().collect::<Vec<_>>() {
            self.save_one(&p);
        }
    }
    fn save_one(&mut self, path: &Arc<str>) {
        let Some(w) = self.waiting.remove(path) else { return };
        let (file, text) = (self.at(path), text_of(&w.text));
        let new = hash(&text);
        // Whoever wrote to the file since we read it would lose that.
        if let Ok(theirs) = fs::read_to_string(&file) {
            let h = hash(&theirs);
            if h != new && h != w.base && self.wrote.get(path) != Some(&h) {
                let (stem, end) = path.rsplit_once('.').unwrap_or((path, "md"));
                let other = self.free(&format!("{stem} (changed elsewhere).{end}"));
                if let Err(e) = write_file(self.at(&other), &theirs) {
                    // Then neither may be written over. It is tried again.
                    self.waiting.insert(path.clone(), Waiting { first: Instant::now(), last: Instant::now() + Duration::from_secs(5), ..w });
                    return self.failed("Could not save", path, e);
                }
                self.tell(News::Both { path: path.clone(), other: other.clone() });
                self.look(vec![self.at(&other)]);
            }
        }
        if let Err(e) = write_file(&file, &text) {
            self.failed("Could not save", path, e);
            // A disk that is full may have room again later.
            let now = Instant::now();
            self.waiting.insert(path.clone(), Waiting { first: now + Duration::from_secs(5), last: now + Duration::from_secs(5), ..w });
            return;
        }
        self.wrote.insert(path.clone(), new);
        self.open.insert(path.clone(), new);
        let note = read(path, &text, modified(&file));
        self.known.insert(path.clone(), note.clone());
        self.index_is_old = true;
        self.tell(News::Saved { note, body: fold(&text).into(), hash: new });
    }
    /// A new note is called what it says in its first line.
    fn name(&mut self, path: &Arc<str>) {
        self.open.remove(path);
        if !is_fresh(path) {
            return;
        }
        let Ok(text) = fs::read_to_string(self.at(path)) else { return };
        if is_blank(&text) {
            _ = fs::remove_file(self.at(path));
            self.known.remove(path);
            return self.tell(News::Notes { found: vec![], gone: vec![path.clone()], folders: self.folders.clone(), first: false });
        }
        let name = format!("{}.md", file_name(&read("Note.md", &text, 0).title));
        let to = self.free(&join(folder_of(path), &name));
        if self.rename(path, &to).is_ok() {
            self.tell(News::Moved(vec![(path.clone(), to)]));
        }
    }

    /// The same place, or one next to it that is not taken.
    fn free(&self, path: &str) -> Arc<str> {
        let (stem, end) = if is_note(path) { path.rsplit_once('.').map(|(s, e)| (s, format!(".{e}"))).unwrap() } else { (path, String::new()) };
        (1..).map(|n| if n == 1 { path.to_string() } else { format!("{stem} {n}{end}") }).find(|p| !self.at(p).exists()).unwrap().into()
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        let (a, b) = (self.at(from), self.at(to));
        fs::create_dir_all(b.parent().unwrap_or(&self.root))?;
        fs::rename(a, b)?;
        for k in self.known.keys().filter(|k| is_below(k, from)) {
            self.moved.insert(k.clone(), format!("{to}{}", &k[from.len()..]).into());
        }
        self.moved.remove(to);
        let moved = |p: &Arc<str>| -> Option<Arc<str>> { is_below(p, from).then(|| format!("{to}{}", &p[from.len()..]).into()) };
        fn all<T>(m: &mut HashMap<Arc<str>, T>, moved: impl Fn(&Arc<str>) -> Option<Arc<str>>) {
            for (old, new) in m.keys().filter_map(|k| Some((k.clone(), moved(k)?))).collect::<Vec<_>>() {
                let v = m.remove(&old).unwrap();
                m.insert(new, v);
            }
        }
        all(&mut self.wrote, moved);
        all(&mut self.open, moved);
        if to.starts_with(TRASH) {
            self.known.retain(|k, _| !is_below(k, from));
        } else {
            all(&mut self.known, moved);
            self.known.iter_mut().filter(|(k, _)| is_below(k, to)).for_each(|(k, n)| n.path = k.clone());
        }
        self.index_is_old = true;
        Ok(())
    }

    // ---- Looking ----

    fn inside(&self, p: &Path) -> Option<Arc<str>> {
        let p = p.strip_prefix(&self.root).ok()?;
        Some(p.iter().map(|n| n.to_string_lossy()).collect::<Vec<_>>().join("/").into())
    }
    fn look_for_folders(&mut self) {
        let mut all = (vec![], vec![]);
        walk(&self.root, "", &mut all);
        all.0.sort();
        if self.folders != all.0 {
            self.folders = all.0;
            self.tell(News::Notes { found: vec![], gone: vec![], folders: self.folders.clone(), first: false });
        }
    }

    /// Tells the app what is in a file now, if it has a text of it that is different. What this app wrote itself is no news to it.
    fn changed_outside(&mut self, path: &Arc<str>, text: &str) {
        let h = hash(text);
        if self.open.get(path).is_some_and(|o| *o != h) && !self.waiting.contains_key(path) && self.wrote.get(path) != Some(&h) {
            self.open.insert(path.clone(), h);
            self.tell(News::Outside { path: path.clone(), text: text.into() });
        }
    }

    pub fn look(&mut self, paths: Vec<PathBuf>) {
        let all = paths.is_empty();
        let first = all && !self.looked;
        self.looked |= all;
        let mut files: Vec<(Arc<str>, i64, u64)> = vec![];
        let mut gone: HashSet<Arc<str>> = HashSet::new();
        let old_folders = self.folders.clone();
        if all {
            let mut both = (vec![], vec![]);
            walk(&self.root, "", &mut both);
            (self.folders, files) = both;
            self.folders.sort();
            let there: HashSet<&Arc<str>> = files.iter().map(|f| &f.0).collect();
            gone.extend(self.known.keys().filter(|k| !there.contains(k)).cloned());
        }
        for p in &paths {
            let Some(rel) = self.inside(p).filter(|r| !r.is_empty() && !r.split('/').any(|n| n.starts_with('.'))) else { continue };
            match fs::metadata(p) {
                Ok(m) if m.is_dir() => {
                    let mut both = (vec![rel.clone()], vec![]);
                    walk(p, &rel, &mut both);
                    self.folders.extend(both.0);
                    files.extend(both.1);
                }
                Ok(m) if is_note(&rel) => files.push((rel, m.modified().map_or(0, millis), m.len())),
                Ok(_) => {}
                Err(_) => {
                    self.folders.retain(|f| !is_below(f, &rel));
                    gone.extend(self.known.keys().filter(|k| is_below(k, &rel)).cloned());
                }
            }
        }
        self.folders.sort();
        self.folders.dedup();
        files.sort();
        files.dedup();
        // The first time bodies are needed as well, so everything is read.
        files.retain(|f| self.known.get(&f.0).is_none_or(|k| (k.modified, k.size) != (f.1, f.2)));
        let found = read_all(&self.root, &files);
        gone.iter().for_each(|g| _ = self.known.remove(g));
        for (n, text, _) in &found {
            self.known.insert(n.path.clone(), n.clone());
            self.changed_outside(&n.path, text);
        }
        if all || !found.is_empty() || !gone.is_empty() || old_folders != self.folders {
            self.index_is_old = true;
            self.tell(News::Notes { found: found.into_iter().map(|f| (f.0, f.2)).collect(), gone: gone.into_iter().collect(), folders: self.folders.clone(), first });
        }
        if all {
            self.write_index();
        }
    }

    // ---- The index: what the lists show, for the first picture of the next start ----

    fn write_index(&mut self) {
        if !std::mem::take(&mut self.index_is_old) {
            return;
        }
        let mut notes: Vec<&Note> = self.known.values().collect();
        notes.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
        let mut out = INDEX.to_vec();
        let mut put = |s: &str| {
            out.extend((s.len() as u32).to_le_bytes());
            out.extend(s.as_bytes());
        };
        put(&self.folders.join("\n"));
        for n in notes {
            put(&n.path);
            put(&n.title);
            put(&n.preview);
            put(&n.tags.join(" "));
            put(&n.modified.to_string());
            put(&n.size.to_string());
        }
        // Without it the next start only takes a moment longer.
        _ = write_file(&self.index, out);
    }
}

const INDEX: &[u8] = b"hayai-notes 1\n";
/// Notes, newest first, and folders, as they were at the end of the last run.
pub fn read_index(file: &Path) -> Option<(Vec<Note>, Vec<Arc<str>>)> {
    let data = fs::read(file).ok()?;
    let mut rest = data.strip_prefix(INDEX)?;
    let mut next = || {
        let (n, r) = rest.split_first_chunk::<4>()?;
        let (s, r) = r.split_at_checked(u32::from_le_bytes(*n) as usize)?;
        rest = r;
        std::str::from_utf8(s).ok()
    };
    let folders = next()?.split('\n').filter(|f| !f.is_empty()).map(Into::into).collect();
    let mut notes = vec![];
    // Few tags, many notes.
    let mut tags: HashMap<&str, Arc<str>> = HashMap::new();
    while let Some(path) = next() {
        notes.push(Note {
            path: path.into(), title: next()?.into(), preview: next()?.into(),
            tags: next()?.split(' ').filter(|t| !t.is_empty()).map(|t| tags.entry(t).or_insert_with(|| t.into()).clone()).collect(),
            modified: next()?.parse().ok()?, size: next()?.parse().ok()?,
        });
    }
    Some((notes, folders))
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}
/// Whether something is this folder or file, or in it.
pub fn is_below(path: &str, of: &str) -> bool {
    path.strip_prefix(of).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}
fn modified(p: &Path) -> i64 {
    fs::metadata(p).and_then(|m| m.modified()).map_or(0, millis)
}

type Files = Vec<(Arc<str>, i64, u64)>;
/// All folders and notes in a folder, but for hidden ones.
fn walk(dir: &Path, rel: &str, out: &mut (Vec<Arc<str>>, Files)) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        // A name that is no text cannot be shown either.
        let Some(name) = name.to_str().filter(|n| !n.starts_with('.')) else { continue };
        let path = join(rel, name);
        // Links to folders could go round in circles.
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            out.0.push(path.as_str().into());
            walk(&e.path(), &path, out);
        } else if is_note(name) && let Ok(m) = fs::metadata(e.path()) && m.is_file() {
            out.1.push((path.into(), m.modified().map_or(0, millis), m.len()));
        }
    }
}
/// Reads notes, with several threads if there are many: their words, their text, and that folded.
fn read_all(root: &Path, files: &[(Arc<str>, i64, u64)]) -> Vec<(Note, String, Arc<str>)> {
    let one = |f: &(Arc<str>, i64, u64)| {
        // Other encodings than UTF-8 are read as well as can be, and only saved when something is written.
        let text = String::from_utf8_lossy(&fs::read(root.join(&*f.0)).ok()?).into_owned();
        let mut n = read(&f.0, &text, f.1);
        (n.path, n.size) = (f.0.clone(), f.2);
        let body = fold(&text).into();
        Some((n, text, body))
    };
    let threads = (files.len() / 200).clamp(1, 6);
    if threads == 1 {
        return files.iter().filter_map(one).collect();
    }
    std::thread::scope(|s| {
        let all: Vec<_> = files.chunks(files.len().div_ceil(threads)).map(|c| s.spawn(move || c.iter().filter_map(one).collect::<Vec<_>>())).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    })
}

/// For tests and other places without an app: a disk whose news go into a channel.
pub fn quiet(root: PathBuf) -> (Disk, Receiver<News>) {
    let (to, news) = channel();
    let index = root.join(".index");
    (Disk::new(root, index, Box::new(move |n| _ = to.send(n))), news)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_between_reading_and_opening_is_told() {
        let root = std::env::temp_dir().join(format!("hayai-notes-between-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.md");
        fs::write(&file, "old").unwrap();
        let (mut disk, news) = quiet(root.clone());
        disk.carry_out(Do::Look(vec![]));
        // The app has read the file for opening it, but the order is still behind one to look.
        fs::write(&file, "newer").unwrap();
        disk.carry_out(Do::Look(vec![file]));
        disk.carry_out(Do::Open("a.md".into(), hash("old")));
        let told: Vec<String> = news.try_iter().filter_map(|n| if let News::Outside { text, .. } = n { Some(text) } else { None }).collect();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(told, ["newer"]);
    }
}
