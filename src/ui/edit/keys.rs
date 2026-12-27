//! Which key does what, for each platform. Knows nothing about fields, so both sets can be tested anywhere.

use crate::input::{Key, KeyEvent, Mods};

/// A place relative to the cursor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum Go {
    /// One character as seen on screen, whatever the direction of the text.
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    /// Of the line on screen. In code, `LineStart` first goes to where the indentation ends.
    LineStart,
    LineEnd,
    ParagraphStart,
    ParagraphEnd,
    Start,
    End,
}

/// What a text field can be told to do, by a key or by the app. See `Editing::run`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum EditCommand {
    Move(Go),
    /// Moves the end of the selection.
    Select(Go),
    SelectAll,
    /// The whole line, and with every further call the next one.
    SelectLine,
    /// Deletes the selection, or up to a place.
    Delete(Go),
    /// A new line, or `on_submit` in a single line.
    Enter,
    /// A new line even where Enter submits.
    NewLine,
    Indent,
    Outdent,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    /// One cursor, nothing selected.
    Calm,
    // For code.
    /// Selects the word, then also the next place that says the same.
    AddNext,
    /// Selects every place that says the same.
    AddAll,
    AddCursorAbove,
    AddCursorBelow,
    MoveLinesUp,
    MoveLinesDown,
    CopyLinesUp,
    CopyLinesDown,
    DeleteLines,
    JoinLines,
    LineBelow,
    LineAbove,
    ToggleComment,
    /// To the bracket that belongs to the one at the cursor.
    MatchingBracket,
}

use EditCommand::*;

impl EditCommand {
    /// What a key means in text on this platform, for editors of one's own. `code` also has the keys of code editors.
    pub fn of_key(k: &KeyEvent, code: bool) -> Option<EditCommand> {
        command(cfg!(target_os = "macos"), code, k)
    }
}

/// `code` also has the keys of code editors.
pub(crate) fn command(mac: bool, code: bool, k: &KeyEvent) -> Option<EditCommand> {
    let Mods { shift, ctrl, alt, meta } = k.mods;
    let go = |g| if shift { Select(g) } else { Move(g) };
    // The key for commands, the one for words, and whether any other is held.
    let (cmd, word, plain) = if mac { (meta, alt, !ctrl && !meta && !alt) } else { (ctrl, ctrl, !ctrl && !meta && !alt) };
    let only_cmd = cmd && !alt && !(if mac { ctrl } else { meta });
    let only_word = word && !(if mac { ctrl || meta } else { alt || meta });
    let only_alt = alt && !ctrl && !meta;
    if code {
        let both = cmd && alt && !(if mac { ctrl } else { meta });
        match k.key {
            Key::Up if both => return Some(AddCursorAbove),
            Key::Down if both => return Some(AddCursorBelow),
            Key::Up if only_alt => return Some(if shift { CopyLinesUp } else { MoveLinesUp }),
            Key::Down if only_alt => return Some(if shift { CopyLinesDown } else { MoveLinesDown }),
            Key::Char('d') if only_cmd && !shift => return Some(AddNext),
            Key::Char('l') if only_cmd => return Some(if shift { AddAll } else { SelectLine }),
            Key::Char('k') if only_cmd && shift => return Some(DeleteLines),
            Key::Char('j') if only_cmd && !shift => return Some(JoinLines),
            Key::Char('/') if only_cmd => return Some(ToggleComment),
            Key::Char('\\') if only_cmd && shift => return Some(MatchingBracket),
            Key::Enter if only_cmd => return Some(if shift { LineAbove } else { LineBelow }),
            Key::Char(']') if only_cmd => return Some(Indent),
            Key::Char('[') if only_cmd => return Some(Outdent),
            _ => {}
        }
    }
    Some(match k.key {
        Key::Left if only_word => go(Go::WordLeft),
        Key::Right if only_word => go(Go::WordRight),
        Key::Left if plain => go(Go::Left),
        Key::Right if plain => go(Go::Right),
        Key::Up if plain => go(Go::Up),
        Key::Down if plain => go(Go::Down),
        Key::PageUp if plain => go(Go::PageUp),
        Key::PageDown if plain => go(Go::PageDown),
        Key::Backspace if only_word => Delete(Go::WordLeft),
        Key::Delete if only_word => Delete(Go::WordRight),
        Key::Backspace if plain => Delete(Go::Left),
        Key::Delete if plain && shift && !mac => Cut,
        Key::Delete if plain => Delete(Go::Right),
        Key::Enter if shift && plain => NewLine,
        Key::Enter if plain => Enter,
        Key::Escape if plain && !shift => Calm,
        Key::Char('a') if only_cmd && !shift => SelectAll,
        Key::Char('c') if only_cmd && !shift => Copy,
        Key::Char('x') if only_cmd && !shift => Cut,
        Key::Char('v') if only_cmd => Paste,
        Key::Char('z') if only_cmd => if shift { Redo } else { Undo },
        Key::Char('y') if only_cmd && !shift && !mac => Redo,
        _ if mac => return on_mac(k, only_cmd, only_alt, shift),
        Key::Home if only_cmd => go(Go::Start),
        Key::End if only_cmd => go(Go::End),
        Key::Home if plain => go(Go::LineStart),
        Key::End if plain => go(Go::LineEnd),
        Key::Up if only_cmd => go(Go::ParagraphStart),
        Key::Down if only_cmd => go(Go::ParagraphEnd),
        Key::Insert if only_cmd && !shift => Copy,
        Key::Insert if plain && shift => Paste,
        _ => return None,
    })
}

fn on_mac(k: &KeyEvent, cmd: bool, alt: bool, shift: bool) -> Option<EditCommand> {
    let go = |g| if shift { Select(g) } else { Move(g) };
    let ctrl = k.mods.ctrl && !k.mods.meta && !k.mods.alt;
    Some(match k.key {
        Key::Left if cmd => go(Go::LineStart),
        Key::Right if cmd => go(Go::LineEnd),
        Key::Up if cmd => go(Go::Start),
        Key::Down if cmd => go(Go::End),
        Key::Home => go(Go::Start),
        Key::End => go(Go::End),
        Key::Up if alt => go(Go::ParagraphStart),
        Key::Down if alt => go(Go::ParagraphEnd),
        Key::Backspace if cmd => Delete(Go::LineStart),
        Key::Delete if cmd => Delete(Go::LineEnd),
        Key::Backspace if ctrl => Delete(Go::Left),
        // The keys every text field on a Mac has from Emacs.
        Key::Char(c) if ctrl => match c {
            'a' => go(Go::ParagraphStart),
            'e' => go(Go::ParagraphEnd),
            'b' => go(Go::Left),
            'f' => go(Go::Right),
            'p' => go(Go::Up),
            'n' => go(Go::Down),
            'h' => Delete(Go::Left),
            'd' => Delete(Go::Right),
            'k' => Delete(Go::ParagraphEnd),
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(mac: bool, code: bool, s: &str) -> Option<EditCommand> {
        let mut mods = Mods::default();
        let mut key = Key::Other(0);
        for p in s.split('+') {
            match p {
                "shift" => mods.shift = true,
                "ctrl" => mods.ctrl = true,
                "alt" => mods.alt = true,
                "cmd" => mods.meta = true,
                "left" => key = Key::Left,
                "right" => key = Key::Right,
                "up" => key = Key::Up,
                "down" => key = Key::Down,
                "home" => key = Key::Home,
                "back" => key = Key::Backspace,
                "del" => key = Key::Delete,
                "ins" => key = Key::Insert,
                "enter" => key = Key::Enter,
                c => key = Key::Char(c.chars().next().unwrap()),
            }
        }
        command(mac, code, &KeyEvent { key, text: None, mods, down: true, repeat: false })
    }

    #[test]
    fn keys_of_linux_and_windows() {
        let p = |s| press(false, false, s);
        assert_eq!(p("left"), Some(Move(Go::Left)));
        assert_eq!(p("ctrl+shift+left"), Some(Select(Go::WordLeft)));
        assert_eq!(p("ctrl+home"), Some(Move(Go::Start)));
        assert_eq!(p("shift+home"), Some(Select(Go::LineStart)));
        assert_eq!(p("ctrl+back"), Some(Delete(Go::WordLeft)));
        assert_eq!((p("ctrl+ins"), p("shift+ins"), p("shift+del")), (Some(Copy), Some(Paste), Some(Cut)));
        assert_eq!((p("ctrl+y"), p("ctrl+shift+z"), p("ctrl+z")), (Some(Redo), Some(Redo), Some(Undo)));
        assert_eq!((p("alt+left"), p("cmd+a"), p("ctrl+alt+a"), p("ctrl+s")), (None, None, None, None));
    }

    #[test]
    fn keys_of_macs() {
        let p = |s| press(true, false, s);
        assert_eq!(p("alt+left"), Some(Move(Go::WordLeft)));
        assert_eq!(p("cmd+left"), Some(Move(Go::LineStart)));
        assert_eq!(p("cmd+shift+down"), Some(Select(Go::End)));
        assert_eq!(p("alt+back"), Some(Delete(Go::WordLeft)));
        assert_eq!(p("cmd+back"), Some(Delete(Go::LineStart)));
        assert_eq!((p("ctrl+a"), p("cmd+a"), p("ctrl+k")), (Some(Move(Go::ParagraphStart)), Some(SelectAll), Some(Delete(Go::ParagraphEnd))));
        assert_eq!((p("cmd+shift+z"), p("cmd+y"), p("ctrl+c")), (Some(Redo), None, None));
    }

    #[test]
    fn keys_for_code() {
        assert_eq!(press(false, true, "alt+up"), Some(MoveLinesUp));
        assert_eq!(press(false, true, "ctrl+alt+down"), Some(AddCursorBelow));
        assert_eq!(press(true, true, "cmd+alt+down"), Some(AddCursorBelow));
        assert_eq!(press(true, true, "cmd+d"), Some(AddNext));
        assert_eq!(press(false, false, "ctrl+d"), None);
        assert_eq!(press(false, true, "ctrl+enter"), Some(LineBelow));
        assert_eq!(press(false, true, "ctrl+left"), Some(Move(Go::WordLeft)));
    }
}
