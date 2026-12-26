//! Everything the app can do, found by typing a few letters of it.

use super::*;
use crate::{a11y::announce, app::this_window, input::*, motion::Motion, scene::Cursor, text::SpanStyle};

/// How well `want` fits `name`, and where its letters are. Letters may be left out; those at the start of words and those
/// that follow each other count more.
fn fits(want: &str, name: &str) -> Option<(i32, Vec<usize>)> {
    let letters: Vec<(usize, char)> = name.char_indices().collect();
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let start = |i: usize| i == 0 || !letters[i - 1].1.is_alphanumeric() || letters[i].1.is_uppercase() && letters[i - 1].1.is_lowercase();
    let want: Vec<char> = want.chars().filter(|c| !c.is_whitespace()).map(low).collect();
    if want.len() > letters.len() {
        return None;
    }
    // For each letter that is looked for: the best sum with it at each place, and where the one before was.
    let mut best: Vec<Vec<(i32, usize)>> = vec![];
    for (w, c) in want.iter().enumerate() {
        let mut row = vec![(i32::MIN, 0); letters.len()];
        let mut far = (i32::MIN, 0);
        for i in w..letters.len() {
            // The best one that is not right before this one.
            if let Some(b) = best.last().filter(|_| i >= 2).map(|b| b[i - 2]).filter(|b| b.0 > far.0) {
                far = (b.0, i - 2);
            }
            if low(letters[i].1) != *c {
                continue;
            }
            let own = if start(i) { 10 } else { 1 };
            row[i] = if w == 0 { (own - (i as i32).min(8) / 2, i) } else {
                let near = best[w - 1][i - 1].0;
                let (a, b) = (if near == i32::MIN { near } else { near + 8 }, if far.0 == i32::MIN { far.0 } else { far.0 - 1 });
                if a.max(b) == i32::MIN { continue }
                (a.max(b) + own, if a >= b { i - 1 } else { far.1 })
            };
        }
        best.push(row);
    }
    let Some(last) = best.last() else { return Some((0, vec![])) };
    let mut at = (0..last.len()).rev().max_by_key(|i| last[*i].0).filter(|i| last[*i].0 > i32::MIN)?;
    // Of two that fit equally well, the shorter one says it better.
    let score = last[at].0 * 100 - letters.len() as i32;
    let mut out = vec![];
    for row in best.iter().rev() {
        out.push(letters[at].0);
        at = row[at].1;
    }
    out.reverse();
    Some((score, out))
}

/// Whether every piece that was found begins a word, as in "New f". Letters picked from the middle are a guess.
fn whole(name: &str, at: &[usize]) -> bool {
    let after = |i: usize| name[i..].chars().next().map_or(i, |c| i + c.len_utf8());
    at.iter().enumerate().all(|(n, i)| n > 0 && after(at[n - 1]) == *i || !name[..*i].chars().next_back().is_some_and(char::is_alphanumeric))
}

/// One line of the list: a command, and where the letters are that were looked for.
#[derive(Clone)]
struct Hit(Command, Vec<usize>);
impl PartialEq for Hit {
    fn eq(&self, o: &Hit) -> bool {
        (&self.0.name, &self.0.keys, &self.1) == (&o.0.name, &o.0.keys, &o.1)
    }
}
type More = Rc<dyn Fn(&str) -> Vec<Command>>;

/// Opens a list of everything the window can do right now: every `command`, and what is in its [`menus`]. A few letters
/// find one, Enter does it. `page().command("Commands", "ctrl+k", open_palette)`
pub fn open_palette() {
    open_palette_with(|_| vec![])
}

/// The same with more to find below the commands, such as files: `more` gets what was typed, and says what fits it, the best first.
/// `open_palette_with(move |want| files_like(want).map(|f| Command::new(f.name(), f.folder(), move || open(f))).collect())`
pub fn open_palette_with(more: impl Fn(&str) -> Vec<Command> + 'static) {
    let more: More = Rc::new(more);
    let mut all: Vec<Command> = vec![];
    for c in commands(this_window()) {
        if !c.name.is_empty() && !all.iter().any(|a| a.name == c.name) {
            all.push(c);
        }
    }
    let t = theme();
    let place = overlay(Anchor::Window).within(Align::Center, Align::Start).margin(64.0).modal(t.shade.a(t.shade.f()[3] * 0.4));
    let slot: Rc<OnceCell<Overlay>> = Rc::default();
    let s = slot.clone();
    // Closed first, so that what the command opens or gives the keyboard to stays.
    let run = move |c: Command| {
        if let Some(o) = s.get() {
            o.close();
        }
        c.run();
    };
    _ = slot.set(place.motion(Motion::FADE.up(-8.0).scale(0.98).spring(Spring { response: 0.2, damping: 1.0 })).open(move || panel(all, more, Rc::new(run))));
}

fn panel(all: Vec<Command>, more: More, run: Rc<dyn Fn(Command)>) -> El {
    let (want, lit) = (signal(String::new()), signal(0usize));
    let hits: Signal<Rc<Vec<Hit>>> = memo(move || want.with(|w| {
        let mut out: Vec<(i32, usize, Vec<usize>)> = all.iter().enumerate().filter_map(|(i, c)| fits(w, &c.name).map(|(s, at)| (s, i, at))).collect();
        if !w.trim().is_empty() {
            out.sort_by_key(|f| (-f.0, f.1));
        }
        // Guesses come last: Enter should not do something nobody wrote.
        let (sure, guess): (Vec<_>, Vec<_>) = out.into_iter().map(|(_, i, at)| Hit(all[i].clone(), at)).partition(|h| whole(&h.0.name, &h.1));
        let more = more(w).into_iter().map(|c| {
            let at = fits(w, &c.name).map_or(vec![], |f| f.1);
            Hit(c, at)
        });
        Rc::new(sure.into_iter().chain(more).chain(guess).collect())
    }));
    let count = move || hits.with(|h| h.len());
    let go: Rc<dyn Fn()> = Rc::new(move || if let Some(c) = hits.with(|h| h.get(lit.peek()).map(|h| h.0.clone())) { run(c) });

    let (height, enter) = (theme().size.row.max(34.0), go.clone());
    let rows = list(count, height, move |i| {
        let el = row().align(Align::Center).role(Role::ListItem).cursor(Cursor::Arrow).keep_focus();
        fit(el, |t| Room { pad: [t.size.field_pad, 0.0, t.size.field_pad, 0.0], gap: t.size.gap, ..Default::default() });
        let face = move |t: &Tokens| t.face(Part::Row, State { focus: lit.get() == i, ..Default::default() });
        wear(el, face);
        el.on_event(move |e| {
            if let Event::Move(_) = e {
                lit.set(i);
            }
            false
        });
        let go = go.clone();
        let hit = memo(move || hits.with(|h| h.get(i).cloned()));
        let words = rich(move || {
            let (t, mut out) = (theme(), Rich::new());
            let Some(Hit(Command { name, .. }, at)) = hit.get() else { return out };
            let strong = SpanStyle { weight: Some(700.0), color: Some(if face(&t).ink == t.ink { t.accent.ink } else { face(&t).ink }), ..Default::default() };
            for (b, c) in name.char_indices() {
                let s = &name[b..b + c.len_utf8()];
                out = if at.contains(&b) { out.span(s, strong) } else { out.text(s) };
            }
            out
        });
        let words = inked(typed(words.one_line(), |t| Words { weight: t.text.body.weight, ..t.text.control }), move |t| face(t).ink);
        let keys = inked(typed(text(move || hit.get().map_or(String::new(), |h| h.0.keys)).one_line(), |t| t.text.note), move |t| if face(t).ink == t.ink { t.dim } else { face(t).ink.a(0.75) });
        el.selected(move || lit.get() == i).on_click(move || {
            lit.set(i);
            go();
        }).children([words.grow(), keys])
    });
    effect(move || rows.show_row(lit.get()));
    let pad = theme().size.popup_pad;
    let rows = rows.pad(pad, pad).role(Role::List).contain_scroll().label(|| theme().names.commands).h(move || (count() as f32 * height + 2.0 * pad).min(8.5 * height + pad)).visible(move || count() > 0);
    let none = note(|| theme().names.nothing).pad(17.0, 13.0).visible(move || count() == 0);

    let field = inked(typed(input(want).hint(|| theme().names.commands).grow(), |t| Words { size: t.text.body.size + 2.0, ..t.text.body }), |t| t.ink).focus_ring(false).autofocus();
    effect(move || {
        let t = theme();
        field.hint_color(t.faint).caret(t.accent.fill, 1.5).selection_bg(t.selection);
    });
    field.role(Role::ComboBox).label(|| theme().names.commands).expanded(true).on_change(move |_| lit.set(0)).on_event(move |e| {
        let Event::Key(k) = e else { return false };
        let n = untrack(count);
        let to = match k.key {
            _ if k.mods != Mods::default() => return false,
            Key::Down => (lit.peek() + 1) % n.max(1),
            Key::Up => (lit.peek() + n.max(1) - 1) % n.max(1),
            Key::PageDown => (lit.peek() + 8).min(n.max(1) - 1),
            Key::PageUp => lit.peek().saturating_sub(8),
            Key::Enter => {
                if k.down {
                    enter();
                }
                return true;
            }
            _ => return false,
        };
        if k.down {
            lit.set(to);
            if let Some(c) = hits.with(|h| h.get(to).map(|h| h.0.name.clone())) {
                announce(c, Say::Now);
            }
        }
        true
    });
    let top = fit(row().align(Align::Center).h(50.0), |_| Room { h: 50.0.into(), pad: [17.0, 0.0, 17.0, 0.0], gap: 11.0, ..Default::default() }).children([glyph(icons::SEARCH, |t| t.dim), field]);
    let line = col().h(1.0).bg(|| theme().line);
    wear(col().w(560.0).clip().role(Role::Dialog).label(|| theme().names.commands), |t| t.face(Part::Popup, State::default())).children([top, line, rows, none])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_find_what_people_mean() {
        let best = |want: &str| {
            let mut all: Vec<(i32, &str)> = ["Open file", "Open folder", "Close all files", "Toggle sidebar", "Format document", "Go to line", "New from template"].into_iter().filter_map(|n| fits(want, n).map(|f| (-f.0, n))).collect();
            all.sort();
            all.first().map(|a| a.1)
        };
        assert_eq!([best("of"), best("fold"), best("file"), best("side"), best("fd"), best("gtl"), best("caf"), best("xyz")], [Some("Open file"), Some("Open folder"), Some("Open file"), Some("Toggle sidebar"), Some("Format document"), Some("Go to line"), Some("Close all files"), None]);
        assert_eq!(fits("of", "Open file").unwrap().1, [0, 5]);
        assert_eq!(fits("ile", "Open file").unwrap().1, [6, 7, 8]);
        assert_eq!(fits("", "Open").unwrap().1, [0usize; 0]);
        let sure = |want: &str, n: &str| whole(n, &fits(want, n).unwrap().1);
        assert_eq!([sure("of", "Open file"), sure("ope fi", "Open file"), sure("", "Open"), sure("dee", "Delete this"), sure("ile", "Open file")], [true, true, true, false, false]);
        assert_eq!((fits("open file now", "Open"), fits("ü", "Grün").unwrap().1), (None, vec![2]));
    }
}
