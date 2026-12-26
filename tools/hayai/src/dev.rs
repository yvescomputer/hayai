//! `hayai dev`: runs the app and swaps in new code whenever a file is saved.

use crate::{compile::{self, Compiling, Paths, Problem, Recipe}, project::{Pick, Project}, say, tweak, watch::Watch};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Change {
    App,
    /// Another crate, or what cargo reads.
    Rest,
}

enum Event {
    File(PathBuf),
    /// Compiler run number n is done.
    Built(u32, Result<PathBuf, Vec<Problem>>),
    /// The program with this number ended.
    Ended(u32, bool),
}

struct Dev {
    project: Project,
    paths: Paths,
    args: Vec<String>,
    out: Sender<Event>,
    watch: Watch,
    kinds: HashMap<PathBuf, Change>,
    recipe: Option<Recipe>,
    /// What the files of the app said when it was last compiled.
    compiled: HashMap<PathBuf, String>,
    tweaked: bool,
    run: u32,
    compiler: Option<Child>,
    started: Instant,
    app: Option<(u32, ChildStdin)>,
    apps: u32,
    /// The host has to be started again instead of getting new code.
    restart: bool,
    saved_at: SystemTime,
}

pub fn run(pick: &Pick, args: Vec<String>) -> Result<(), String> {
    if cfg!(windows) {
        return Err("live reload does not work on Windows yet. Use: cargo run".into());
    }
    let project = Project::find(pick)?;
    let paths = Paths::new(&project);
    let (out, events) = channel();
    let watch = Watch::new(out.clone(), Event::File)?;
    say("hayai dev", &format!("{} {}", project.title(), project.version));
    // Left over from earlier runs.
    for e in fs::read_dir(&paths.work).into_iter().flatten().flatten() {
        let n = e.file_name();
        if n.to_string_lossy().contains("app-") {
            _ = fs::remove_file(e.path());
        }
    }
    let mut d = Dev {
        project, paths, args, out, watch, kinds: HashMap::new(), recipe: None, compiled: HashMap::new(), tweaked: false, run: 0, compiler: None,
        started: Instant::now(), app: None, apps: 0, restart: true, saved_at: SystemTime::now(),
    };
    d.build(Change::Rest);
    d.go(events)
}

impl Dev {
    fn go(&mut self, events: Receiver<Event>) -> Result<(), String> {
        loop {
            let mut changed: Vec<PathBuf> = vec![];
            let mut next = events.recv().ok();
            while let Some(e) = next {
                match e {
                    Event::File(p) => {
                        if changed.is_empty() {
                            self.saved_at = fs::metadata(&p).and_then(|m| m.modified()).unwrap_or_else(|_| SystemTime::now());
                        }
                        changed.push(p);
                    }
                    Event::Built(n, r) if n == self.run => self.built(r)?,
                    Event::Built(..) => {}
                    Event::Ended(n, fine) => {
                        if self.app.as_ref().is_some_and(|a| a.0 == n) {
                            self.app = None;
                            self.restart = true;
                            if fine {
                                return Ok(());
                            }
                            say("stopped", "The app crashed. It starts again with the next change.");
                        }
                    }
                }
                next = events.try_recv().ok();
            }
            let Some(kind) = changed.iter().filter_map(|p| self.kinds.get(p)).copied().max_by(|a, b| a.partial_cmp(b).unwrap()) else { continue };
            // A file that is new since the last compilation, or not Rust, cannot be compared.
            if kind == Change::App && changed.iter().all(|p| self.compiled.contains_key(p)) && self.tweak() {
                continue;
            }
            self.build(kind);
        }
    }

    /// Hands changed values to the running app. False if more than values changed.
    fn tweak(&mut self) -> bool {
        if self.app.is_none() || self.restart || self.compiler.is_some() || self.compiled.is_empty() {
            return false;
        }
        let cwd = &self.recipe.as_ref().unwrap().cwd;
        let mut msg = vec!["tweak".to_string(), micros(self.saved_at)];
        for (p, old) in &self.compiled {
            let Ok(now) = fs::read_to_string(p) else { return false };
            if now == *old {
                continue;
            }
            let Some(t) = tweak::changes(old, &now) else { return false };
            let file = p.strip_prefix(cwd).unwrap_or(p).to_string_lossy().into_owned();
            msg.extend(t.into_iter().flat_map(|t| [file.clone(), t.line.to_string(), t.col.to_string(), t.value]));
        }
        let any = msg.len() > 2;
        // Saved without a change: nothing to do. Changed back: the app has to hear that too.
        if any || self.tweaked {
            self.send(&msg);
        }
        self.tweaked = any;
        true
    }

    fn build(&mut self, kind: Change) {
        if let Some(mut c) = self.compiler.take() {
            _ = c.kill();
            _ = c.wait();
        }
        self.run += 1;
        self.started = Instant::now();
        if let Err(p) = self.start_build(kind) {
            self.failed(p);
        }
    }

    fn start_build(&mut self, kind: Change) -> Result<(), Vec<Problem>> {
        let fail = |e: String| vec![Problem { text: e, ..Default::default() }];
        if kind == Change::Rest || self.recipe.is_none() {
            let r = compile::everything(&self.project, &self.paths);
            // What to watch is known even if something does not compile.
            self.recipe = Recipe::read(&self.paths).ok().or(self.recipe.take());
            self.look_at_files();
            r?;
            // From here on it is about the app alone.
            self.started = Instant::now();
            let recipe = self.recipe.as_ref().ok_or_else(|| fail("the app does not use the crate hayai".into()))?;
            self.restart |= recipe.share(&self.paths).map_err(fail)?;
        }
        let recipe = self.recipe.as_ref().unwrap();
        self.compiled = self.kinds.iter().filter(|k| *k.1 == Change::App && k.0.extension().is_some_and(|e| e == "rs"))
            .filter_map(|k| Some((k.0.clone(), fs::read_to_string(k.0).ok()?))).collect();
        self.tweaked = false;
        let (mut child, lib, mirror) = recipe.app(&self.project, &self.paths, self.run).map_err(fail)?.parts();
        let (errors, out, n, root) = (child.stderr.take().unwrap(), self.out.clone(), self.run, recipe.cwd.clone());
        std::thread::spawn(move || {
            let r = Compiling::finish(errors, lib, mirror, &root);
            _ = out.send(Event::Built(n, r));
        });
        self.compiler = Some(child);
        Ok(())
    }

    fn built(&mut self, r: Result<PathBuf, Vec<Problem>>) -> Result<(), String> {
        let ok = self.compiler.take().is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
        match r {
            Ok(lib) if ok => {
                // Its own name for each version, because the old ones stay loaded.
                fs::rename(self.paths.fresh(), &lib).map_err(|e| e.to_string())?;
                let ms = self.started.elapsed().as_millis();
                self.look_at_files();
                if self.restart {
                    self.start(&lib)?;
                    say("running", &format!("compiled in {ms} ms. Save a file to change the app while it runs"));
                } else {
                    say("compiled", &format!("in {ms} ms"));
                    self.send(&["load".into(), lib.to_string_lossy().into_owned(), micros(self.saved_at)]);
                }
            }
            Ok(_) => self.failed(vec![Problem { text: "The compiler stopped. The terminal says why.".into(), ..Default::default() }]),
            Err(p) => self.failed(p),
        }
        Ok(())
    }

    fn failed(&mut self, problems: Vec<Problem>) {
        say("error", &format!("{}. Waiting for a change", match problems.len() { 1 => "1 problem".into(), n => format!("{n} problems") }));
        let mut msg = vec!["errors".to_string()];
        for p in problems {
            msg.extend([p.text, p.file, p.line.to_string(), p.col.to_string(), p.source, p.label, p.help]);
        }
        self.send(&msg);
        // The next save has to compile again, whatever it changes.
        self.compiled.clear();
    }

    fn send(&mut self, fields: &[String]) {
        let line: Vec<String> = fields.iter().map(|f| f.replace('\t', "\x1e").replace('\n', "\x1f")).collect();
        if let Some((_, io)) = &mut self.app {
            _ = writeln!(io, "{}", line.join("\t"));
            _ = io.flush();
        }
    }

    /// Starts the program that hosts the app. One that still runs first writes down its state.
    fn start(&mut self, lib: &Path) -> Result<(), String> {
        let state = self.paths.work.join("state");
        if self.app.is_some() {
            _ = fs::remove_file(&state);
            self.send(&["save".into(), state.to_string_lossy().into_owned()]);
            let until = Instant::now() + Duration::from_secs(2);
            while !state.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.apps += 1;
        let n = self.apps;
        let mut child = Command::new(self.paths.host()).args(&self.args).stdin(Stdio::piped())
            .env("HAYAI_DEV_APP", lib).env("HAYAI_DEV_STATE", state).env("HAYAI_DEV_ROOT", &self.recipe.as_ref().unwrap().cwd)
            .env("CARGO_MANIFEST_DIR", &self.project.root).spawn().map_err(|e| format!("cannot start the app: {e}"))?;
        self.app = Some((n, child.stdin.take().unwrap()));
        self.restart = false;
        let out = self.out.clone();
        std::thread::spawn(move || {
            let fine = child.wait().is_ok_and(|s| s.success());
            _ = out.send(Event::Ended(n, fine));
        });
        Ok(())
    }

    /// Finds out what the program is made of, and watches that.
    fn look_at_files(&mut self) {
        let p = &self.project;
        let mut kinds = HashMap::new();
        let deps = self.paths.cargo.join("debug").join("deps");
        let foreign = |f: &Path| f.starts_with(&p.target) || f.components().any(|c| c.as_os_str() == "registry" || c.as_os_str() == "checkouts");
        for e in fs::read_dir(deps).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "d")) {
            for f in compile::made_of(&e.path(), &p.workspace).into_iter().filter(|f| !foreign(f)) {
                if let Some(m) = f.ancestors().map(|a| a.join("Cargo.toml")).find(|m| m.exists()) {
                    kinds.insert(m, Change::Rest);
                }
                kinds.insert(f, Change::Rest);
            }
        }
        for m in [p.root.join("Cargo.toml"), p.workspace.join("Cargo.toml"), p.workspace.join("Cargo.lock")] {
            kinds.insert(m, Change::Rest);
        }
        let cwd = self.recipe.as_ref().map_or(p.workspace.as_path(), |r| &r.cwd);
        let copy = fs::canonicalize(&self.paths.work).unwrap_or_default();
        for f in compile::made_of(&self.paths.work.join("app.d"), cwd) {
            if !f.starts_with(&copy) {
                kinds.insert(f, Change::App);
            }
        }
        kinds.insert(fs::canonicalize(&p.main).unwrap_or(p.main.clone()), Change::App);
        self.watch.set(kinds.keys().cloned().collect::<HashSet<_>>());
        self.kinds = kinds;
    }
}

fn micros(t: SystemTime) -> String {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_micros().to_string()
}
