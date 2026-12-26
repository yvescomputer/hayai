//! The app's source text as it was when the running code was compiled.

use std::{cell::RefCell, collections::HashMap, panic::Location, path::PathBuf, rc::Rc};

thread_local!(static FILES: RefCell<HashMap<&'static str, Rc<Vec<String>>>> = RefCell::default());

/// Paths in the program are relative to where the compiler ran.
pub fn path(file: &str) -> PathBuf {
    std::env::var_os("HAYAI_DEV_ROOT").map(PathBuf::from).unwrap_or_default().join(file)
}

/// Reads the file now if it was not read before, so its text stays what it was.
pub fn remember(at: &'static Location<'static>) -> Rc<Vec<String>> {
    if let Some(f) = FILES.with(|f| f.borrow().get(at.file()).cloned()) {
        return f;
    }
    let lines: Vec<String> = std::fs::read_to_string(path(at.file())).unwrap_or_default().lines().map(str::to_owned).collect();
    let lines = Rc::new(lines);
    FILES.with(|f| f.borrow_mut().insert(at.file(), lines.clone()));
    lines
}

/// New code is running: files are read again when needed.
pub fn forget() {
    FILES.with(|f| f.borrow_mut().clear());
}

/// Names a place in a way that survives lines being added above it.
pub fn place(at: &'static Location<'static>) -> String {
    let lines = remember(at);
    let line = lines.get(at.line() as usize - 1).map_or("", |l| l.trim());
    format!("{}|{line}", at.file())
}

/// Hayai's own source, as opposed to the app's.
pub fn is_ours(at: &Location) -> bool {
    at.file().starts_with(file!().trim_end_matches("dev/source.rs"))
}

/// Opens a place in the author's editor: `HAYAI_EDITOR` says how, for example `zed {file}:{line}`.
/// Without it, the place goes to the clipboard.
pub fn open(file: &str, line: u32) {
    let full = path(file).to_string_lossy().into_owned();
    let Ok(how) = std::env::var("HAYAI_EDITOR") else {
        crate::app::request(crate::scene::Request::CopyText(format!("{file}:{line}")));
        return super::notice::toast(format!("Copied {file}:{line}"));
    };
    let mut words = how.split_whitespace().map(|w| w.replace("{file}", &full).replace("{line}", &line.to_string()));
    if let Some(program) = words.next() {
        if let Err(e) = std::process::Command::new(&program).args(words).spawn() {
            super::notice::toast(format!("Cannot start {program}: {e}"));
        }
    }
}
