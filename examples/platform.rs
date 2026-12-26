//! What the desktop side can do: typing, clipboard, popups, dragging, dialogs. Prints every event it gets,
//! which is also what `bench/platform.sh` checks.
use hayai::*;
use std::{cell::{Cell, RefCell}, rc::Rc};

fn say(s: impl std::fmt::Display) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    _ = writeln!(o, "{s}");
}

fn color(name: &'static str, or: u32) -> Color {
    system().theme.get().and_then(|t| t.get(name)).unwrap_or(rgb(or))
}
fn ink() -> Color {
    color("foreground", 0xE8E9ED)
}
fn accent() -> Color {
    system().accent.get().unwrap_or(rgb(0xFF8F6E))
}

fn button(label: &'static str, f: impl Fn(El) + 'static) -> El {
    let b = row();
    b.h(34.0).pad(14.0, 0.0).center().radius(9.0).bg(move || ink().a(0.08)).hover_bg(move || ink().a(0.15)).focusable()
        .on_click(move || f(b)).label(label).child(text(label).font(13.0, 560.0).color(ink))
}

/// A line of text that is good enough to try typing with.
fn field(name: &'static str) -> El {
    let (value, draft) = (signal(String::new()), signal(String::new()));
    let el = row();
    let on = el.focused();
    let shown = move || {
        let (v, d) = (value.get(), draft.get());
        if v.is_empty() && d.is_empty() && !on.get() { "Type here".to_string() } else { format!("{v}{d}{}", if on.get() { "|" } else { "" }) }
    };
    el.on_focus(move |f| {
        let b = el.bounds();
        request(Request::ImeText(this_window(), Some((value.peek(), value.peek().len(), value.peek().len()))));
        request(Request::Ime(this_window(), f.then_some([b.x + 12.0, b.y, 2.0, b.h])));
    });
    el.on_event(move |e| {
        let add = |s: &str| {
            value.update(|v| v.push_str(s));
            say(format!("{name} = {:?}", value.peek()));
        };
        match e {
            Event::Key(k) if k.down => {
                let w = this_window();
                match (k.key, k.mods.command()) {
                    (Key::Char('c'), true) => request(Request::CopyText(value.peek())),
                    (Key::Char('v'), true) => request(Request::PasteText(w)),
                    (Key::Char('b'), true) => request(Request::PasteImage(w)),
                    (Key::Char('i'), true) => request(Request::CopySelection(value.peek())),
                    (Key::Backspace, _) => value.update(|v| _ = v.pop()),
                    _ => match &k.text {
                        Some(t) => add(t),
                        None => return false,
                    },
                }
            }
            Event::Paste(t) => {
                say(format!("paste {} bytes", t.len()));
                add(if t.len() < 200 { t } else { "" });
            }
            Event::PasteImage(i) => say(format!("image {} bytes", i.len())),
            Event::Ime(Ime::Commit(t)) => add(t),
            Event::Ime(Ime::Preedit { text, cursor }) => {
                say(format!("preedit {text:?} {cursor:?}"));
                draft.set(text.clone());
            }
            Event::Ime(Ime::DeleteAround { before, after }) => {
                say(format!("delete {before} {after}"));
                value.update(|v| v.truncate(v.len().saturating_sub(*before)));
            }
            Event::Down(p) if p.button == PointerButton::Middle => request(Request::PasteSelection(this_window())),
            _ => return false,
        }
        true
    });
    el.w(300.0).h(40.0).pad(12.0, 0.0).align(Align::Center).radius(10.0).focusable().cursor(Cursor::Text).role(Role::TextInput).label(name)
        .bg(move || ink().a(0.05)).border(1.0, move || if on.get() { accent() } else { ink().a(0.14) })
        .child(text(shown).font(14.0, 440.0).one_line().color(move || if on.get() { ink() } else { ink().a(0.7) }))
}

fn menu(parent: WindowId, anchor: Rect, side: Side, depth: u32) -> WindowId {
    let place = Place { side, gap: 4.0, margin: 24.0, ..Default::default() };
    let o = WindowOptions {
        width: 0, height: 0, background: Color::CLEAR, place, kind: WindowKind::Popup { parent, anchor: [anchor.x, anchor.y, anchor.w, anchor.h] },
        ..Default::default()
    };
    open_window(o, move || {
        let me = this_window();
        on_cleanup(move || say(format!("popup {} closed", me.0)));
        let item = move |label: &'static str| {
            let r = row();
            r.h(32.0).pad(12.0, 0.0).align(Align::Center).radius(7.0).hover_bg(|| ink().a(0.1)).label(label)
                .child(text(label).font(13.5, 500.0).color(ink))
                .on_click(move || {
                    say(format!("menu {label}"));
                    if label == "More" { _ = menu(this_window(), r.bounds(), Side::Right, depth + 1) } else { close_window(this_window()) }
                })
        };
        col().pad(24.0, 24.0).child(
            col().w(190.0).pad(5.0, 5.0).gap(1.0).radius(12.0).smooth(0.6).bg(|| color("lighter_background", 0x22242B)).border(1.0, || ink().a(0.12))
                .shadow(rgb(0).a(0.4), 6.0, 20.0)
                .children([item("New file"), item("Duplicate"), item("Rename"), item("More")]),
        )
        .on_event(|e| {
            if let Event::Key(k) = e {
                say(format!("popup key {:?} {}", k.key, k.down));
            }
            false
        })
    })
}

/// A ring.
fn icon() -> Icon {
    let dot = |i: usize| {
        let (x, y) = ((i % 64) as f32 - 31.5, (i / 64) as f32 - 31.5);
        let a = (8.0 - (x.hypot(y) - 22.0).abs()).clamp(0.0, 1.0);
        [0xFF, 0x8F, 0x6E, (a * 255.0) as u8]
    };
    Icon { size: 64, rgba: (0..64 * 64).flat_map(dot).collect::<Vec<u8>>().into() }
}

fn main() {
    let has = |a: &str| std::env::args().any(|x| x == a);
    let (clear, confirm) = (has("--clear"), has("--confirm"));
    let o = WindowOptions {
        title: "Platform".into(), app_id: "hayai-platform".into(), width: 760, height: 520, min_size: Some((420, 300)), confirm_close: confirm,
        background: if clear { Color::CLEAR } else { rgb(0x16171C) }, decorations: !has("--bare"), icon: Some(icon()), backdrop: if has("--frosted") { Backdrop::Acrylic } else { Backdrop::None }, ..Default::default()
    };
    run(o, move || {
        let w = this_window();
        let state = window_state(w);
        effect(move || say(format!("state {:?}", state.get())));
        effect(move || {
            let s = system();
            say(format!("system dark={} accent={:08x} motion={} text={} theme={}", s.dark.get(), s.accent.get().map_or(0, |c| c.0), !s.reduced_motion.get(), s.text_scale.get(), s.theme.get().is_some()));
        });
        effect(move || set_background(w, if clear { color("background", 0x16171C).a(0.6) } else { color("background", 0x16171C) }));
        let second = Rc::new(RefCell::new(0));
        let drop_box = row();
        let over = drop_box.on_drop(|d| say(format!("dropped {:?} {:?}", d.files, d.text)));
        let drag = row();
        let root = col();
        root.pad(24.0, 22.0).gap(16.0).children([
            text(move || format!("{}{}", if state.get().active { "In use" } else { "In the background" }, if state.get().maximized { ", maximised" } else { "" }))
                .font(18.0, 650.0).color(ink),
            row().wrap().gap(12.0).children([field("one"), field("two")]),
            row().wrap().gap(8.0).children([
                button("Menu", move |b| _ = menu(w, b.bounds(), Side::Below, 0)),
                button("Window", move |_| {
                    *second.borrow_mut() += 1;
                    let o = WindowOptions { title: format!("Window {}", second.borrow()), app_id: "hayai-second".into(), width: 320, height: 200, background: rgb(0x20232C), ..Default::default() };
                    open_window(o, || col().center().child(text("Another window").font(15.0, 500.0).color(ink)));
                }),
                button("Notify", move |_| {
                    Notification::new("Backup <done>", "3 files & 1 folder").button("Show").on_click(move |c| {
                        say(format!("clicked {c:?}"));
                        request(Request::Activate(w));
                    });
                }),
                button("Open", |_| FileDialog::open().many().filter("Images", &["png", "jpg"]).show(|f| say(format!("chosen {f:?}")))),
                button("Save", |_| FileDialog::save("notes.txt").show(|f| say(format!("save as {f:?}")))),
                button("Link", |_| request(Request::OpenUrl("https://example.org/".into()))),
                button("Full", move |_| request(Request::Fullscreen(w, !state.peek().fullscreen))),
            ]),
            row().wrap().gap(12.0).children([
                drop_box.size(300.0, 90.0).center().radius(12.0).bg(move || if over.get() { accent().a(0.2) } else { ink().a(0.04) })
                    .border(1.0, move || if over.get() { accent() } else { ink().a(0.12) }).label("drop").child(text("Drop files or text here").font(13.0, 480.0).color(|| ink().a(0.7))),
                drag.size(300.0, 90.0).center().radius(12.0).bg(move || ink().a(0.04)).cursor(Cursor::Grab).label("drag").child(text("Drag this to another app").font(13.0, 480.0).color(|| ink().a(0.7)))
                    .on_event(move |e| {
                        match e {
                            Event::Down(_) => {}
                            Event::Move(p) if p.clicks == 0 && drag_far(p) => {
                                request(Request::StartDrag(this_window(), DragData { text: Some("dragged text".into()), files: vec!["/etc/hostname".into(), "/etc/hosts".into()] }));
                            }
                            Event::Cancel => say("press taken away"),
                            _ => return false,
                        }
                        true
                    }),
            ]),
        ]);
        let asked = Cell::new(false);
        root.on_event(move |e| {
            match e {
                Event::Key(k) => say(format!("key {:?} {:?} ctrl={} shift={} alt={} meta={} down={} repeat={}", k.key, k.text, k.mods.ctrl, k.mods.shift, k.mods.alt, k.mods.meta, k.down, k.repeat)),
                Event::Pinch(z) => say(format!("pinch {z}")),
                Event::Down(p) => say(format!("down {:?} {:.0} {:.0}", p.button, p.wx, p.wy)),
                Event::CloseRequest => {
                    say("asked to close");
                    // With `--confirm`, only the second time.
                    return confirm && !asked.replace(true);
                }
                _ => {}
            }
            false
        })
    });
    say("ended");
}

/// Anywhere but near where the drag box was pressed: pressing alone does not drag.
fn drag_far(p: &PointerEvent) -> bool {
    p.x < 0.0 || p.y < 0.0 || p.x > 300.0 || p.y > 90.0
}
