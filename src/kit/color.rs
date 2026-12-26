//! Choosing a colour.

use super::*;
use crate::{app::Side, input::*, scene::Cursor};
use std::cell::Cell;

/// Hue in turns, saturation and brightness from 0 to 1.
type Hsv = [f32; 3];

fn from_hsv([h, s, v]: Hsv, a: f32) -> Color {
    let part = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let [r, g, b] = [part(5.0), part(3.0), part(1.0)].map(|c| (c * 255.0).round() as u32);
    rgb(r << 16 | g << 8 | b).a(a)
}
/// What grey leaves open is taken from `old`, so the hue stays while someone drags through black and white.
fn to_hsv(c: Color, old: Hsv) -> (Hsv, f32) {
    let [r, g, b, a] = c.f();
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 { old[0] } else if max == r { ((g - b) / d).rem_euclid(6.0) / 6.0 } else if max == g { ((b - r) / d + 2.0) / 6.0 } else { ((r - g) / d + 4.0) / 6.0 };
    ([h, if max == 0.0 { old[1] } else { d / max }, max], a)
}
/// "#F0452A", with two more digits when it is see-through.
fn hex(c: Color) -> String {
    let [r, g, b, a] = c.0.to_le_bytes();
    if a == 255 { format!("#{r:02X}{g:02X}{b:02X}") } else { format!("#{r:02X}{g:02X}{b:02X}{a:02X}") }
}
fn parse(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    match s.len() {
        3 => Some(rgb((v >> 8 & 15) * 0x110000 | (v >> 4 & 15) * 0x1100 | (v & 15) * 0x11)),
        6 => Some(rgb(v)),
        8 => Some(Color(v.swap_bytes())),
        _ => None,
    }
}

/// An area for saturation and brightness, a bar for the hue, one for the opacity if `alpha`, and a field for the hex code.
#[cfg_attr(feature = "dev", track_caller)]
pub fn color_picker(color: Signal<Color>, alpha: bool) -> El {
    let (first, a) = to_hsv(color.peek(), [0.0; 3]);
    let (hsv, a) = (signal(first), signal(if alpha { a } else { 1.0 }));
    effect(move || {
        let c = color.get();
        untrack(|| if from_hsv(hsv.get(), a.get()) != c {
            let (h, o) = to_hsv(c, hsv.get());
            hsv.set(h);
            a.set(if alpha { o } else { 1.0 });
        });
    });
    let put = move |h: Hsv, o: f32| {
        hsv.set(h);
        a.set(o);
        color.set(from_hsv(h, o));
    };
    let pure = move || from_hsv([hsv.get()[0], 1.0, 1.0], 1.0);

    let area = col().h(150.0).radius(10.0).cursor(Cursor::Crosshair).focusable().role(Role::Slider).label(|| theme().names.color);
    let room = area.measured();
    let knob = knob(move || from_hsv(hsv.get(), 1.0));
    effect(move || {
        let ([_, s, v], (w, h)) = (hsv.get(), room.get());
        knob.offset((s * w - 9.0, (1.0 - v) * h - 9.0));
    });
    area.children([
        col().fill().radius(10.0).bg(move || Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, rgb(0xFFFFFF)), (1.0, pure())])).click_through(),
        col().fill().radius(10.0).bg(Fill::vertical(rgb(0).a(0.0), rgb(0))).click_through(), knob,
    ]);
    let to = move |x: f32, y: f32| {
        let (w, h) = room.peek();
        put([hsv.peek()[0], (x / w.max(1.0)).clamp(0.0, 1.0), 1.0 - (y / h.max(1.0)).clamp(0.0, 1.0)], a.peek());
    };
    area.number(move || ((hsv.get()[1] * 100.0).round() as f64, 0.0, 100.0)).value(move || format!("{:.0} %, {:.0} %", hsv.get()[1] * 100.0, hsv.get()[2] * 100.0));
    let held = Cell::new(false);
    area.on_event(move |e| match e {
        Event::Down(p) if p.button == PointerButton::Left => {
            held.set(true);
            to(p.x, p.y);
            true
        }
        Event::Move(p) if held.get() => {
            to(p.x, p.y);
            true
        }
        Event::Up(_) | Event::Cancel => held.replace(false),
        Event::Key(k) => {
            let by = if k.mods.shift { 0.1 } else { 0.01 };
            let [h, s, v] = hsv.peek();
            let (s, v) = match k.key {
                Key::Left => (s - by, v),
                Key::Right => (s + by, v),
                Key::Up => (s, v + by),
                Key::Down => (s, v - by),
                _ => return false,
            };
            if k.down {
                put([h, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0)], a.peek());
            }
            true
        }
        _ => false,
    });

    // Two halves: a gradient has room for four colours.
    let half = |from: usize| col().grow().bg(Fill::linear((0.0, 0.0), (1.0, 0.0), &[0, 1, 2, 3].map(|i| (i as f32 / 3.0, from_hsv([(from + i) as f32 / 6.0, 1.0, 1.0], 1.0)))));
    let hue = rail(|| theme().names.hue, 360.0, "\u{b0}", move || hsv.get()[0], pure, move |v| { let [_, s, b] = hsv.peek(); put([v, s, b], a.peek()) });
    let hue = hue.0.child(hue.1.clip().child(row().fill().children([half(0), half(3)])));
    let mut bars = vec![hue];
    if alpha {
        let o = rail(|| theme().names.opacity, 100.0, " %", move || a.get(), move || from_hsv(hsv.get(), a.get()).over(rgb(0xFFFFFF)), move |v| put(hsv.peek(), v));
        let fade = move || { let c = from_hsv(hsv.get(), 1.0); Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, c.a(0.0)), (1.0, c)]) };
        bars.push(o.0.child(o.1.clip().child(chequer().fill()).child(col().fill().radius(7.0).bg(fade))));
    }

    // Typing changes the colour as soon as it is one; anything else goes when the field is left.
    let code = signal(hex(color.peek()));
    let field = field::text_field(code).label(|| theme().names.color).w(104.0);
    effect(move || {
        let c = color.get();
        untrack(|| if parse(&code.get()) != Some(c) { code.set(hex(c)) });
    });
    field.on_change(move |s| if let Some(c) = parse(&s.to_string()).filter(|_| s.len() >= 6) {
        color.set(if alpha { c } else { c.a(1.0) });
    });
    field.on_focus(move |on| if !on { code.set(hex(color.peek())) });
    let now = swatch(move || color.get()).size(30.0, 30.0);
    fit(col().role(Role::Group), |t| Room { gap: t.size.gap + 4.0, w: 232.0.into(), ..Default::default() })
        .child(area).child(row().align(Align::Center).gap(12.0).children([now, col().grow().gap(9.0).children(bars)])).child(field)
}

/// A button with a colour on it that opens a [`color_picker`].
#[cfg_attr(feature = "dev", track_caller)]
pub fn color_well(color: Signal<Color>, alpha: bool) -> El {
    let open = signal(false);
    let el = row().hug().shrink(0.0).cursor(Cursor::Arrow).role(Role::Button);
    let now = control(el, |t, _| t.ink);
    fit(el, |t| Room { w: (t.size.control[1] * 1.4).into(), h: t.size.control[1].into(), pad: [4.0; 4], ..Default::default() });
    wear(el, move |t| Face { scale: 1.0, ..t.face(Part::Button(Kind::Plain), State { open: open.get(), ..now.get().state }) });
    let inside = swatch(move || color.get()).radius(0.0).grow();
    effect(move || _ = inside.radius((theme().radius.control - 4.0).max(0.0)));
    el.label(|| theme().names.color).value(move || hex(color.get())).expanded(open).on_click(move || open.update(|o| *o = !*o)).child(inside).popup_at(open, Side::Below, Align::Start, move || color_picker(color, alpha))
}

/// A colour as it is, on squares if it can be seen through.
fn swatch(c: impl Fn() -> Color + 'static) -> El {
    let c = memo(c);
    col().radius(8.0).clip().child_if(move || c.get().0 >> 24 < 255, || chequer().fill()).child(col().fill().bg(move || c.get())).child(col().fill().click_through().radius(8.0).border(1.0, rgb(0x808080).a(0.35)))
}
fn chequer() -> El {
    canvas(|p| {
        let (w, h) = (p.w(), p.h());
        p.rect(0.0, 0.0, w, h, 0.0, rgb(0xFFFFFF));
        for y in 0..(h / 5.0).ceil() as i32 {
            for x in (y % 2..(w / 5.0).ceil() as i32).step_by(2) {
                p.rect(x as f32 * 5.0, y as f32 * 5.0, 5.0, 5.0, 0.0, rgb(0xCFCFCF));
            }
        }
    })
}
fn knob(c: impl Fn() -> Color + 'static) -> El {
    col().size(18.0, 18.0).pin(Some(0.0), Some(0.0), None, None).radius(9.0).bg(c).border(2.5, rgb(0xFFFFFF)).shadow(rgb(0).a(0.45), 1.0, 4.0).layer().click_through()
}
/// A bar from 0 to 1, and what its background goes on. `whole` and `unit` are for what is read out.
fn rail(name: impl Fn() -> &'static str + 'static, whole: f32, unit: &'static str, at: impl Fn() -> f32 + Copy + 'static, ink: impl Fn() -> Color + 'static, set: impl Fn(f32) + 'static) -> (El, El) {
    let el = row().h(18.0).align(Align::Center).focusable().role(Role::Slider).label(name).radius(9.0);
    let room = el.measured();
    let knob = knob(ink).z(1);
    effect(move || _ = knob.offset((at() * (room.get().0 - 18.0).max(0.0), 0.0)));
    el.number(move || ((at() * whole).round() as f64, 0.0, whole as f64)).value(move || format!("{:.0}{unit}", at() * whole));
    let held = Cell::new(false);
    el.on_event(move |e| {
        let to = |x: f32| set(((x - 9.0) / (room.peek().0 - 18.0).max(1.0)).clamp(0.0, 1.0));
        match e {
            Event::Down(p) if p.button == PointerButton::Left => {
                held.set(true);
                to(p.x);
            }
            Event::Move(p) if held.get() => to(p.x),
            Event::Up(_) | Event::Cancel => held.set(false),
            Event::Assist(Assist::SetNumber(v)) => set((*v as f32 / whole).clamp(0.0, 1.0)),
            Event::Key(k) => match step_of(k, false) {
                Some(by) => if k.down { set((untrack(at) + by as f32 / whole).clamp(0.0, 1.0)) },
                None => return false,
            },
            _ => return false,
        }
        true
    });
    let groove = col().h(14.0).grow().radius(7.0).click_through();
    (el.child(knob), groove)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_there_and_back() {
        for i in 0..4096u32 {
            let c = rgb((i >> 8) * 0x110000 | (i >> 4 & 15) * 0x1100 | (i & 15) * 0x11);
            let (h, a) = to_hsv(c, [0.3, 0.4, 0.5]);
            assert_eq!((from_hsv(h, a), parse(&hex(c))), (c, Some(c)), "{h:?}");
        }
        assert_eq!(to_hsv(rgb(0x808080), [0.3, 0.4, 0.5]).0[0], 0.3);
        assert_eq!((parse("f80"), parse(" #ff880080 "), parse("#12345"), parse("red")), (Some(rgb(0xFF8800)), Some(rgb(0xFF8800).a(0.5)), None, None));
        assert_eq!((hex(rgb(0xFF8800)), hex(rgb(0xFF8800).a(0.5))), ("#FF8800".into(), "#FF880080".into()));
    }
}
