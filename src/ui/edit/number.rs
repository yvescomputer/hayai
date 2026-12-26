//! Fields for numbers: typed, stepped with the arrow keys, or dragged.

use super::*;
use crate::input::PointerButton;
use std::ops::RangeInclusive;

/// As many digits after the point as the step has.
fn digits(step: f64) -> usize {
    if !step.is_finite() {
        return 0;
    }
    (0..9).find(|n| { let v = step.abs() * 10f64.powi(*n as i32); (v - v.round()).abs() < 1e-6 }).unwrap_or(9)
}
fn show(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if s.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { s.trim_start_matches('-').into() } else { s }
}
/// What was typed, with a point or a comma.
fn read(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").replace('\u{2212}', "-").parse().ok().filter(|v: &f64| v.is_finite())
}

/// A field for a number. Up and Down change it by `step`, with Shift by ten of them, and so does dragging sideways.
/// The signal always holds a number inside `range`; what is typed counts as soon as it is one.
#[track_caller]
pub fn number(value: Signal<f64>, range: RangeInclusive<f64>, step: f64) -> El {
    let (min, max) = (*range.start(), *range.end());
    assert!(min <= max, "a number cannot be in {range:?}");
    let n = digits(step).max(digits(min)).max(digits(max));
    let text = signal(show(value.peek(), n));
    let el = input(text).filter(|c| c.is_ascii_digit() || ".,-\u{2212}+".contains(c)).cursor(Cursor::ResizeH);
    let set = move |v: f64| {
        let k = 10f64.powi(n as i32);
        let v = if step > 0.0 && (v * k).is_finite() { (v * k).round() / k } else { v };
        let v = v.clamp(min, max);
        if value.peek() != v {
            value.set(v);
        }
    };
    let tidy = move || {
        let s = show(value.peek(), n);
        if text.peek() != s {
            text.set(s);
        }
    };
    // Someone else set the number: show it, unless it is what is being typed.
    effect(move || {
        let v = value.get();
        if read(&text.peek()).map(|t| t.clamp(min, max)) != Some(v) {
            text.set(show(v, n));
        }
    });
    let f = Field::of(el).unwrap();
    {
        let h = &mut *f.hooks.borrow_mut();
        h.changed = Some(Rc::new(move |t| if let Some(v) = read(&t.to_string()) { set(v) }));
        h.left = Some(Rc::new(tidy));
        h.step = Some(Rc::new(move |by| {
            set(value.peek() + by * step);
            tidy();
        }));
        h.submit = Some(Rc::new(move |_| tidy()));
    }
    // A press that moves changes the number, and one that does not begins to edit.
    let press: Rc<Cell<Option<(f32, f64, bool)>>> = Rc::default();
    el.on_event(move |e| match e {
        Event::Down(p) if p.button == PointerButton::Left && p.clicks == 1 && !el.editing().typing() => {
            press.set(Some((p.wx, value.peek(), false)));
            true
        }
        Event::Move(p) => {
            let Some((x, from, moved)) = press.get() else { return false };
            let by = ((p.wx - x) / 4.0).trunc() as f64;
            if moved || by != 0.0 {
                press.set(Some((x, from, true)));
                set(from + by * step * if p.mods.shift { 10.0 } else { 1.0 });
                tidy();
            }
            true
        }
        Event::Up(_) | Event::Cancel => {
            let Some((.., moved)) = press.take() else { return false };
            if moved {
                tidy();
            } else {
                el.editing().typed_in(true);
            }
            el.editing().run(EditCommand::SelectAll);
            true
        }
        _ => false,
    });
    // The arrows of the pointer turn into a text cursor while the field is being edited.
    el.on_focus(move |on| if !on { el.editing().typed_in(false) });
    effect(move || {
        let v = value.get();
        el.semantics(|s| (s.role, s.number, s.step) = (Role::SpinButton, Some((v, min, max)), Some(step)));
    });
    el.on_assist(move |a| {
        let Assist::SetNumber(v) = a else { return false };
        set(*v);
        tidy();
        true
    })
}

impl Editing {
    /// The number is being typed: a press then places the cursor instead of dragging the number.
    fn typing(&self) -> bool {
        self.0.st.borrow().typing
    }
    fn typed_in(&self, on: bool) {
        self.0.st.borrow_mut().typing = on;
        El(self.0.outer.get()).cursor(if on { Cursor::Text } else { Cursor::ResizeH });
    }
}
