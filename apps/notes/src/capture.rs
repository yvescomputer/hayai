//! A small window for a thought that should not get lost. What is written in it stays until it is saved.

use crate::{disk::is_blank, live::*, note::{file_name, read, text_of}, prefs::Prefs};
use hayai::{kit::*, *};
use std::{io, path::{Path, PathBuf}, rc::Rc};

/// The folder quick notes go to.
pub const INBOX: &str = "Inbox";

pub fn window(look: Look) -> WindowOptions {
    look.app_window(WindowOptions { title: "Quick note".into(), app_id: "hayai-notes".into(), width: 480, height: 300, min_size: Some((320, 200)), ..Default::default() })
}

/// Makes a note of a text, named after its first line.
pub fn save(root: &Path, text: &str) -> io::Result<PathBuf> {
    let name = file_name(&read("Note.md", text, 0).title);
    let folder = root.join(INBOX);
    let path = (1..).map(|n| folder.join(if n == 1 { format!("{name}.md") } else { format!("{name} {n}.md") })).find(|p| !p.exists()).unwrap();
    write_file(&path, text).map(|_| path)
}

/// `done` is called with the new file, after it is written.
pub fn capture(root: PathBuf, prefs: Prefs, memory: Memory, done: impl Fn(PathBuf) + 'static) -> El {
    let (draft, done) = (memory.signal("draft", String::new), Rc::new(done));
    let text = TextBuffer::from(draft);
    let (el, win, busy) = (markdown_editor(&text), this_window(), signal(false));
    style(el, prefs, || (18.0, 16.0, 18.0, 16.0));
    let b = text.clone();
    let none = memo(move || is_blank(&text_of(&b.text())));
    let store = move || {
        if none.peek() || busy.peek() {
            return;
        }
        busy.set(true);
        let (text, root, done) = (text_of(&text.peek()), root.clone(), done.clone());
        background(move || save(&root, &text), move |r| {
            busy.set(false);
            match r {
                Ok(p) => {
                    draft.set(String::new());
                    done(p);
                    close_window(win);
                }
                Err(e) => _ = toast("Could not save").about(e.to_string()).mood(Mood::Bad).seconds(None).show(),
            }
        });
    };
    let s = Rc::new(store);
    let (a, b) = (s.clone(), s);
    let foot = row().align(Align::Center).gap(8.0).pad_each(18.0, 0.0, 14.0, 14.0).children([
        note(format!("Goes to {INBOX}")).grow(),
        button("Save", move || a()).primary().disabled(none).tip("Save", "ctrl+enter"),
    ]);
    app_window("Quick note", None, [], col().children([el.hint("What is on your mind?").label("Quick note").autofocus().grow(), foot]))
        .shortcut("ctrl+enter", move || b()).shortcut("escape", move || close_window(win))
}

/// Colours, letters and room for an editor, from the look and what the user chose. `room`: left, top, right, bottom.
pub fn style(el: El, prefs: Prefs, room: impl Fn() -> (f32, f32, f32, f32) + 'static) {
    effect(move || {
        let (t, size) = (theme(), prefs.size.get());
        el.font(size, 400.0).line_height(1.6).family(prefs.letters(&t)).color(t.ink).caret(t.accent.fill, 2.0).selection_bg(t.selection).hint_color(t.faint);
        el.highlight(live_markdown(Paint::new(&t, size)));
    });
    effect(move || {
        let (l, t, r, b) = room();
        el.pad_each(l, t, r, b);
    });
    el.focus_ring(false);
}
