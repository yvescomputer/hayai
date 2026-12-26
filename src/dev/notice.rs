//! What the window says about the code: compile errors, panics, and that a reload worked.

use super::{as_tool, kit::{self, *}, source};
use crate::{text::Font, base::*, scene::WindowId, task::{Timer, after}, ui::*};
use std::{cell::RefCell, mem::ManuallyDrop, time::Duration};

#[derive(Default, Clone, Debug)]
pub struct Problem {
    pub text: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    /// The lines around it. The faulty part sits between \x01 and \x02.
    pub source: String,
    pub label: String,
    pub help: String,
    pub compiler: bool,
}

#[derive(Default)]
struct Notices {
    problems: Option<Panel>,
    toast: Option<(Panel, Timer)>,
}
// Never dropped: at the end of the thread the tree is already gone.
thread_local!(static ON_SCREEN: ManuallyDrop<RefCell<Notices>> = ManuallyDrop::default());

pub fn panicked(mut p: Problem) {
    let ours = format!("{}/", env!("CARGO_MANIFEST_DIR"));
    if p.text.starts_with("signal used after its scope") {
        // Threads of an older version may still report back. Nothing the author can or should fix.
        return;
    }
    if p.source.is_empty() && !p.file.is_empty() && !p.file.starts_with(&ours) {
        let text = std::fs::read_to_string(source::path(&p.file)).unwrap_or_default();
        let from = (p.line as usize).saturating_sub(3);
        p.source = text.lines().enumerate().skip(from).take(5)
            .map(|(i, l)| if i + 1 == p.line as usize { format!("{}\t{}\x01{}\x02\n", i + 1, &l[..l.len() - l.trim_start().len()], l.trim()) } else { format!("{}\t{l}\n", i + 1) }).collect();
    }
    show(vec![p]);
}

pub fn clear() {
    let _gone = ON_SCREEN.with(|n| n.borrow_mut().problems.take());
}

pub fn show(list: Vec<Problem>) {
    clear();
    if !list.is_empty() {
        let p = kit::show(WindowId(0), || everywhere().center().pad(28.0, 28.0).bg(rgb(0x07080A).a(0.55)).child(card(&list)));
        ON_SCREEN.with(|n| n.borrow_mut().problems = Some(p));
    }
}

fn card(list: &[Problem]) -> El {
    let compiler = list[0].compiler;
    let what = match (compiler, list.len()) {
        (true, 1) => "Does not compile".to_string(),
        (true, n) => format!("Does not compile: {n} errors"),
        _ => "The app panicked".to_string(),
    };
    let hint = if compiler { "The app below is the last version that worked. Save a fix and this goes away." } else { "Save a change to run the new version." };
    let head = row().align(Align::Center).gap(10.0).pad_each(22.0, 16.0, 14.0, 14.0).children([
        col().size(8.0, 8.0).radius(4.0).bg(RED),
        label(what, 14.0, 640.0, INK),
        col().grow(),
        button("Hide", clear),
    ]);
    let mut rows = vec![];
    for (i, p) in list.iter().take(12).enumerate() {
        if i > 0 {
            rows.push(col().h(1.0).bg(LINE));
        }
        rows.push(problem(p));
    }
    if list.len() > 12 {
        rows.push(label(format!("and {} more in the terminal", list.len() - 12), 13.0, 440.0, DIM));
    }
    let body = col().scroll().pad(22.0, 18.0).gap(18.0).children(rows);
    let foot = row().pad(22.0, 12.0).child(text(hint).font(12.0, 440.0).color(FAINT));
    let card = col().w(760.0).clip().radius(20.0).smooth(0.6).material(Material { tint: rgb(0x15161B).a(0.94), ..glass() })
        .shadow(rgb(0x000000).a(0.5), 18.0, 60.0);
    // As tall as its content, but never taller than the window.
    card.max_h(ui(|u| u.win(WindowId(0)).map_or(600.0, |w| (w.size.1 - 56.0).max(160.0))));
    card.children([head, col().h(1.0).bg(LINE), body.shrink(1.0).min_h(0.0), col().h(1.0).bg(LINE), foot])
}

/// A piece of a line of code. Spaces at its ends have no width of their own, so they become boxes.
fn mono(s: &str, c: Color) -> [El; 3] {
    let space = |n: usize| col().w(n as f32 * 7.5);
    let (start, end) = (s.trim_start(), s.trim_end());
    [space(s.len() - start.len()), label(s.trim(), 12.5, 440.0, c).family(Font::MONO), space(if start.is_empty() { 0 } else { s.len() - end.len() })]
}

fn problem(p: &Problem) -> El {
    let mut v = vec![text(p.text.clone()).font(16.0, 600.0).color(INK).line_height(1.35)];
    if !p.file.is_empty() {
        v.push(label(format!("{}:{}:{}", p.file, p.line, p.col), 13.0, 520.0, ACCENT));
    }
    if !p.source.is_empty() {
        let lines = p.source.lines().map(|l| {
            let (n, code) = l.split_once('\t').unwrap_or(("", l));
            let bad = code.contains('\x01');
            let mut parts = vec![label(n, 12.5, 440.0, if bad { RED } else { FAINT }).family(Font::MONO).w(38.0).text_align(1.0), col().w(14.0)];
            let (a, rest) = code.split_once('\x01').unwrap_or((code, ""));
            let (b, c) = rest.split_once('\x02').unwrap_or((rest, ""));
            // Far to the right the place would be out of sight.
            let far = if bad { a.chars().count().saturating_sub(64) } else { 0 };
            let short: String = if far > 0 { std::iter::once('\u{2026}').chain(a.chars().skip(far)).collect() } else { a.into() };
            let a = short.as_str();
            let color = if bad { INK } else { DIM };
            parts.extend(mono(a, color));
            if !b.is_empty() {
                parts.push(row().radius(4.0).bg(RED.a(0.24)).pad(2.0, 0.0).children(mono(b, rgb(0xFFD9DC))));
            }
            parts.extend(mono(c, color));
            row().h(21.0).align(Align::Center).children(parts.into_iter().map(|p| p.shrink(0.0)))
        });
        v.push(col().pad(4.0, 10.0).radius(11.0).smooth(0.6).bg(rgb(0x000000).a(0.32)).clip().children(lines));
    }
    for (s, c) in [(&p.label, RED), (&p.help, GREEN)] {
        if !s.is_empty() {
            v.push(text(s.clone()).font(13.0, 480.0).color(c));
        }
    }
    col().gap(8.0).children(v)
}

/// Says something briefly at the bottom.
pub fn toast(s: String) {
    let hide = || ON_SCREEN.with(|n| n.borrow_mut().toast.take());
    if let Some((_gone, t)) = hide() {
        t.stop();
    }
    let p = kit::show(WindowId(0), || {
        everywhere().child(
            row().pin(None, None, None, Some(18.0)).h(32.0).center().gap(8.0).pad(14.0, 0.0).radius(16.0).material(glass()).shadow(rgb(0x000000).a(0.4), 6.0, 20.0)
                .children([col().size(7.0, 7.0).radius(3.5).bg(GREEN), label(s, 12.5, 560.0, INK)]),
        )
    });
    let t = as_tool(|| after(Duration::from_millis(1400), move || drop(hide())));
    ON_SCREEN.with(|n| n.borrow_mut().toast = Some((p, t)));
}
