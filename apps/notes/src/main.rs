//! `hayai-notes [folder] [--capture]`: Markdown notes in a folder, or only the small window for a quick one.

use hayai::{Memory, data_folder, kit::*, state_folder};
use notes::{capture, prefs::Prefs, store::{Start, Store}, ui};
use std::path::PathBuf;

fn main() {
    let (flags, folders): (Vec<_>, Vec<_>) = std::env::args_os().skip(1).partition(|a| a.to_string_lossy().starts_with("--"));
    let quick = flags.iter().any(|f| f == "--capture");
    if flags.len() > quick as usize || folders.len() > 1 {
        eprintln!("usage: hayai-notes [folder] [--capture]\n\nNotes are Markdown files in the folder, {} if none is given.\n--capture opens only a small window for a quick note.", data_folder("hayai-notes").display());
        std::process::exit(2);
    }
    let folder = folders.into_iter().next().map_or_else(|| data_folder("hayai-notes"), PathBuf::from);
    let root = std::path::absolute(&folder).unwrap_or(folder);
    // Each folder remembers its own window, and the quick note has a file of its own, as it may run next to the other.
    let own = notes::store::mark_of(&root);
    let memory = Memory::open(state_folder("hayai-notes").join(if quick { "quick.json".into() } else { format!("{own}.json") }));
    let look = Prefs::look_of(&memory);
    if quick {
        return hayai::run(capture::window(look), move || {
            let prefs = Prefs::new(&memory);
            set_look(move || prefs.skin());
            capture::capture(root, prefs, memory, |_| ())
        });
    }
    // Read while the window opens.
    let start = Start::new(root);
    hayai::run(ui::window(look, &memory), move || {
        let prefs = Prefs::new(&memory);
        set_look(move || prefs.skin());
        ui::notes(Store::new(start), prefs, memory)
    });
}
