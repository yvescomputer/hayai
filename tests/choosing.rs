//! Days, times, colours, files, tours, the palette, bars of a window and charts: with the mouse, the keyboard and for screen readers.
use hayai::{*, kit::*, testing::*};

fn show(build: impl FnOnce() -> Vec<El>) -> TestApp {
    let mut app = TestApp::new(620.0, 560.0, || page().pad(20.0, 20.0).gap(12.0).align(Align::Start).children(build()));
    app.settle();
    app
}
/// Can be read by everyone in every look, dark and light, and in both directions.
fn in_every_look(app: &mut TestApp) {
    for l in Look::ALL {
        for (dark, rtl) in [(true, false), (false, false), (true, true)] {
            set_look(l.dark(dark).rtl(rtl));
            app.advance_ms(300);
            app.assert_accessible();
        }
    }
    set_look(Look::Hayai.dark(true));
    app.settle();
}
fn day(y: i32, m: u32, d: u32) -> Date {
    Date::new(y, m, d).unwrap()
}

// ---- Days and times ----

#[test]
fn a_day_is_typed_stepped_and_picked() {
    let when = signal(None);
    let mut app = show(|| vec![labelled("Day", date_field(when))]);
    in_every_look(&mut app);
    app.click(app.get_role(Role::SpinButton, "Day"));
    // The next part takes over as soon as one cannot get longer.
    app.type_text("2922024");
    assert_eq!(when.peek(), Some(day(2024, 2, 29)));
    // There is no such day in that year: the field says so and does not make one up.
    app.key(Key::Up);
    assert_eq!(when.peek(), None);
    assert!(app.elements().iter().any(|e| app.semantics(e.el).invalid));
    app.key(Key::Down);
    app.key(Key::Left);
    app.key(Key::Up);
    assert_eq!(when.peek(), Some(day(2024, 3, 29)));
    // Taken over from outside, and emptied.
    when.set(Some(day(2026, 12, 24)));
    app.update();
    app.key(Key::Backspace);
    assert_eq!(when.peek(), None);
    app.key(Key::Char('1'));
    app.key(Key::Char('2'));
    assert_eq!(when.peek(), Some(day(2026, 12, 24)));

    app.click(app.get_role(Role::Button, "Choose a date"));
    app.advance_ms(400);
    app.assert_accessible();
    app.click(app.get_role(Role::Button, "Thursday, 31 December 2026"));
    app.advance_ms(500);
    assert_eq!(when.peek(), Some(day(2026, 12, 31)));
    assert!(app.find("December 2026").is_none(), "it closes when a day is chosen");
}

#[test]
fn a_calendar_goes_by_days_weeks_months_and_years() {
    let when = signal(Some(day(2026, 1, 31)));
    let mut app = show(|| vec![calendar_where(when, |d| d.weekday() < 5)]);
    in_every_look(&mut app);
    let at = |app: &TestApp| app.focused().map(|e| app.semantics(e).label.unwrap_or_default());
    app.click(app.get("Friday, 30 January 2026"));
    assert_eq!(when.peek(), Some(day(2026, 1, 30)));
    app.key(Key::Left);
    app.key(Key::Up);
    assert_eq!(at(&app).as_deref(), Some("Thursday, 22 January 2026"));
    app.key(Key::Home);
    assert_eq!(at(&app).as_deref(), Some("Monday, 19 January 2026"));
    app.key(Key::PageDown);
    app.advance_ms(500);
    assert_eq!(at(&app).as_deref(), Some("Thursday, 19 February 2026"));
    app.key(Key::Enter);
    assert_eq!(when.peek(), Some(day(2026, 2, 19)));
    // What is not allowed cannot be chosen.
    assert!(app.semantics(app.get("Saturday, 21 February 2026")).disabled);
    app.click(app.get("Saturday, 21 February 2026"));
    assert_eq!(when.peek(), Some(day(2026, 2, 19)));
    // The name of the month leads to all months, and the arrows then go by years.
    app.click(app.get_role(Role::Button, "February 2026"));
    app.advance_ms(500);
    app.click(app.get_role(Role::Button, "Next"));
    app.advance_ms(500);
    app.assert_accessible();
    app.click(app.get("Mar"));
    app.advance_ms(500);
    assert!(app.find("Monday, 1 March 2027").is_some());
}

#[test]
fn a_range_takes_two_clicks_in_any_order() {
    let days = signal(None);
    let mut app = show(|| vec![calendar(signal(Some(day(2026, 5, 1)))).visible(false), range_calendar(days, |_| true)]);
    let shown = app.elements().iter().filter_map(|e| Some((e.el, app.semantics(e.el).label?))).filter(|e| e.1.contains(", ") && !e.1.contains(" 0")).map(|e| e.0).collect::<Vec<_>>();
    let (early, late) = (shown[8], shown[17]);
    app.click(late);
    assert!(days.peek().is_none_or(|(a, b)| a == b));
    app.click(early);
    let (a, b) = days.peek().unwrap();
    assert_eq!(b.number() - a.number(), 9);
    in_every_look(&mut app);
}

#[test]
fn a_time_is_typed_and_stepped() {
    let at = signal(Time::new(9, 30));
    let mut app = show(|| vec![labelled("At", time_field(at))]);
    in_every_look(&mut app);
    app.click(app.get_role(Role::SpinButton, "Hour"));
    app.type_text("1745");
    assert_eq!(at.peek(), Time::new(17, 45));
    app.key(Key::Up);
    assert_eq!(at.peek(), Time::new(17, 46));
    app.key(Key::Left);
    for _ in 0..7 {
        app.key(Key::Up);
    }
    assert_eq!(at.peek(), Time::new(0, 46), "after 23 comes 0");
}

#[test]
fn a_time_may_have_halves_of_the_day() {
    let at = signal(Time::new(0, 5));
    let mut app = show(|| {
        set_look(Look::Hayai.change(|t| t.names.noon = Some(("AM", "PM"))));
        vec![labelled("At", time_field(at))]
    });
    app.click(app.get_role(Role::SpinButton, "Minute"));
    app.key(Key::Right);
    app.type_text("p");
    assert_eq!(at.peek(), Time::new(12, 5));
    app.key(Key::Left);
    app.key(Key::Left);
    app.type_text("3");
    assert_eq!(at.peek(), Time::new(15, 5));
}

// ---- Colours, files, people ----

#[test]
fn a_colour_is_dragged_typed_and_stepped() {
    let c = signal(rgb(0xFF0000));
    let mut app = show(|| vec![color_picker(c, true)]);
    in_every_look(&mut app);
    let area = app.on_screen(app.get_role(Role::Slider, "Colour"));
    // The corners are white, the colour itself, and black.
    app.click_at(area.x + 0.5, area.y + 0.5);
    let light = c.peek().0.to_le_bytes();
    assert!(light.iter().all(|v| *v > 250), "{light:?}");
    app.drag((area.x + 20.0, area.y + 20.0), (area.x + area.w + 50.0, area.y - 50.0));
    assert_eq!(c.peek(), rgb(0xFF0000));
    // Black has no hue. It comes back all the same.
    app.drag((area.x + area.w - 1.0, area.y + 20.0), (area.x + area.w + 50.0, area.y + area.h + 50.0));
    assert_eq!(c.peek(), rgb(0));
    app.drag((area.x + area.w - 1.0, area.y + 20.0), (area.x + area.w + 50.0, area.y - 50.0));
    app.get_role(Role::Slider, "Hue").focus();
    app.key(Key::End);
    app.key(Key::Home);
    assert_eq!(c.peek(), rgb(0xFF0000));
    app.get_role(Role::Slider, "Opacity").focus();
    app.key(Key::Home);
    assert_eq!(c.peek().0 >> 24, 0);
    // By its code. Half of one changes nothing, and is gone when the field is left.
    let field = app.get_role(Role::TextInput, "Colour");
    app.click(field);
    app.keys("ctrl+a");
    app.type_text("#2E9E5B");
    assert_eq!(c.peek(), rgb(0x2E9E5B));
    app.keys("ctrl+a");
    app.type_text("#12");
    assert_eq!(c.peek(), rgb(0x2E9E5B));
    app.key(Key::Tab);
    app.update();
    assert_eq!(app.semantics(field).text.unwrap().text.to_string(), "#2E9E5B");
}

#[test]
fn files_are_dropped_on_a_zone() {
    let got = signal(vec![]);
    let mut app = show(|| vec![drop_zone("Drop here", "or click", move |f| got.set(f)).w(300.0), empty(icons::HEART, "Nothing yet", "It will be here").child(button("Add", || ()))]);
    in_every_look(&mut app);
    let zone = app.on_screen(app.get_role(Role::Button, "Drop here or click"));
    app.input(Input::Drop(vec!["/tmp/outside".into()]));
    app.move_to(zone.x + 50.0, zone.y + 30.0);
    app.input(Input::Drop(vec!["/tmp/a.png".into(), "/tmp/b.png".into()]));
    assert_eq!(got.peek().len(), 2);
}

#[test]
fn many_people_become_a_number() {
    let names = signal(["Aiko T", "Hugo M", "👩\u{200d}🚀 Mission", "Ines", "Theo"].map(String::from).to_vec());
    let mut app = show(|| vec![avatars(names, 3)]);
    assert!(app.find("+2").is_some() || app.tree().contains("Ines, Theo"), "{}", app.tree());
    in_every_look(&mut app);
    names.update(|n| n.truncate(3));
    app.update();
    assert!(!app.tree().contains("Ines"));
}

// ---- Tours and commands ----

#[test]
fn a_tour_goes_on_goes_back_and_ends() {
    let (ended, pressed) = (signal(0), signal(0));
    let mut app = show(|| {
        let (a, b) = (button("New", move || pressed.update(|p| *p += 1)), button("Share", || ()));
        vec![row().gap(200.0).children([a, b]), button("Start", move || tour([stop(a, "First", "This one"), stop(b, "Second", "That one")], move || ended.update(|e| *e += 1)))]
    });
    let start = app.get("Start");
    app.click(start);
    app.advance_ms(600);
    in_every_look(&mut app);
    // Nothing else can be pressed meanwhile.
    let new = app.on_screen(app.get_role(Role::Button, "New"));
    app.click_at(new.x + 5.0, new.y + 5.0);
    assert_eq!(pressed.peek(), 0);
    app.click(app.get_role(Role::Button, "Next"));
    app.advance_ms(600);
    assert!(app.find("Second").is_some() && app.find("First").is_none());
    app.key(Key::Left);
    app.advance_ms(600);
    assert!(app.find("First").is_some());
    app.key(Key::Right);
    app.advance_ms(600);
    app.click(app.get_role(Role::Button, "Done"));
    app.advance_ms(600);
    assert!(app.find("Second").is_none() && ended.peek() == 1);
    app.click(start);
    app.advance_ms(600);
    app.key(Key::Escape);
    app.advance_ms(600);
    assert!(app.find("First").is_none() && ended.peek() == 2);
    // The window can be used again.
    app.click(app.get_role(Role::Button, "New"));
    assert_eq!(pressed.peek(), 1);
}

#[test]
fn the_palette_finds_and_runs_commands() {
    let done = signal(String::new());
    let mut app = show(|| {
        let say = move |s: &'static str| move || done.set(s.into());
        vec![col().w(10.0).h(10.0).shortcut("ctrl+k", open_palette).command("Open file", "ctrl+o", say("file")).command("Open folder", "", say("folder")).command("Close all", "", say("close")), button("Save", say("save")).shortcut("ctrl+s", say("save"))]
    });
    app.keys("ctrl+k");
    app.advance_ms(400);
    in_every_look(&mut app);
    app.type_text("ofol");
    app.key(Key::Enter);
    app.advance_ms(400);
    assert_eq!(done.peek(), "folder");
    assert!(app.find_role(Role::ComboBox, "What do you want to do?").is_none());
    // An element without a name for the command gives its own.
    app.keys("ctrl+k");
    app.advance_ms(400);
    app.click(app.get_role(Role::ListBoxOption, if cfg!(target_os = "macos") { "Save ⌘S" } else { "Save Ctrl+S" }));
    app.advance_ms(400);
    assert_eq!(done.peek(), "save");
    app.keys("ctrl+k");
    app.advance_ms(400);
    let at = |app: &TestApp| app.semantics(app.focused().unwrap()).active_item;
    assert_eq!(at(&app), Some(app.get_role(Role::ListBoxOption, "Open file")));
    app.key(Key::Down);
    app.key(Key::Down);
    assert_eq!(at(&app), Some(app.get_role(Role::ListBoxOption, "Close all")));
    app.key(Key::Enter);
    assert_eq!(done.peek(), "close");
    app.advance_ms(400);
    app.keys("ctrl+k");
    app.advance_ms(400);
    app.type_text("zzz");
    assert!(app.find("Nothing found").is_some() && at(&app).is_none());
    app.key(Key::Enter);
    app.key(Key::Escape);
    app.advance_ms(400);
    assert!(app.find("Nothing found").is_none() && done.peek() == "close");
}

// ---- Bars of a window ----

#[test]
fn tools_without_room_go_into_a_menu() {
    let (wide, used) = (signal(400.0f32), signal(0));
    let mut app = show(|| {
        let bar = toolbar((0..8).map(|i| icon_button(icons::PLUS, format!("Tool {i}"), move || used.set(i)))).label("Tools");
        effect(move || _ = bar.w(wide.get()));
        vec![bar]
    });
    in_every_look(&mut app);
    assert!(app.find_role(Role::Button, "Tool 7").is_some() && app.find_role(Role::Button, "More").is_none());
    wide.set(150.0);
    app.settle();
    assert!(app.find_role(Role::Button, "Tool 7").is_none());
    let more = app.on_screen(app.get_role(Role::Button, "More"));
    let bar = app.on_screen(app.get_role(Role::Toolbar, "Tools"));
    assert!(more.x + more.w <= bar.x + bar.w + 0.5, "{more:?} {bar:?}");
    app.click(app.get_role(Role::Button, "More"));
    app.advance_ms(300);
    app.assert_accessible();
    app.click(app.get("Tool 7"));
    assert_eq!(used.peek(), 7);
}

#[test]
fn each_look_has_its_buttons_of_a_window() {
    let mut app = show(|| vec![title_bar([heading("Notes"), col().grow()]).w(500.0)]);
    in_every_look(&mut app);
    for l in Look::ALL {
        set_look(l);
        app.settle();
        let x = |n| app.find_role(Role::Button, n).map(|e| app.on_screen(e).x);
        let (close, small) = (x("Close"), x("Minimise"));
        match l {
            // Closing is at the left on a Mac, and the last one everywhere else. The desktop has no buttons at all.
            _ if cfg!(target_os = "macos") => assert_eq!(close, None),
            Look::Omarchy => assert_eq!(close, None),
            Look::Mac => assert!(close < small && close < Some(60.0), "{close:?} {small:?}"),
            _ => assert!(close > small && close > Some(400.0), "{l:?} {close:?} {small:?}"),
        }
    }
}

#[test]
fn a_split_view_is_dragged_and_closed() {
    let (size, open) = (signal(200.0f32), signal(true));
    let mut app = show(|| vec![split_view(size, open, col().label("Side").role(Role::Group), col().label("Rest").role(Role::Group)).size(560.0, 300.0)]);
    in_every_look(&mut app);
    let x = |app: &TestApp| app.on_screen(app.get("Rest")).x;
    let at = x(&app);
    app.drag((at - 1.0, 100.0), (at + 60.0, 100.0));
    app.settle();
    assert!((size.peek() - 260.0).abs() < 3.0 && x(&app) > at + 55.0, "{} {}", size.peek(), x(&app));
    // It does not push either of them away.
    let at = x(&app);
    app.drag((at - 1.0, 100.0), (at + 600.0, 100.0));
    assert!(size.peek() <= 320.0, "{}", size.peek());
    open.set(false);
    app.advance_ms(900);
    assert!(app.find("Side").is_none() && (x(&app) - 20.0).abs() < 2.0, "{}", x(&app));
}

// ---- Charts ----

#[test]
fn charts_tell_their_numbers() {
    let data = signal(vec![1.0, 4.0, 2.0, 8.0, 5.0]);
    let mut app = show(|| vec![line_chart(move || vec![series("Up", data.get()), series("Down", data.get().iter().map(|v| 10.0 - v).collect::<Vec<_>>())]).names(|i| format!("Day {}", i + 1)).values(|v| format!("{v:.0} km")).build().size(500.0, 260.0)]);
    in_every_look(&mut app);
    let plot = app.get_role(Role::Image, "Up, Down");
    assert_eq!(app.semantics(plot).value.as_deref(), Some("Up: 1 km \u{2013} 8 km, 5 km; Down: 2 km \u{2013} 9 km, 5 km"));
    let b = app.on_screen(plot);
    let still = app.picture();
    // The one nearest to the pointer, with all its numbers.
    app.move_to(b.x + b.w - 3.0, b.y + 40.0);
    app.settle();
    let tip = |app: &TestApp| ui_words(app, plot);
    assert!(tip(&app).contains(&"Day 5".to_string()) && tip(&app).contains(&"5 km".to_string()), "{:?}", tip(&app));
    assert!(still.difference(&app.picture()).visible > 0.001);
    app.move_to(2.0, 2.0);
    app.settle();
    assert!(still.difference(&app.picture()).visible < 0.0001, "nothing stays when the pointer leaves");
    // The same with the keyboard.
    plot.focus();
    app.key(Key::Home);
    app.key(Key::Right);
    assert!(tip(&app).contains(&"Day 2".to_string()) && tip(&app).contains(&"4 km".to_string()), "{:?}", tip(&app));
    // New numbers, fewer of them.
    data.set(vec![3.0, 3.0]);
    app.advance_ms(50);
    app.picture();
    app.settle();
    assert!(app.semantics(plot).value.unwrap().starts_with("Up: 3 km"));
}
/// All texts below an element, also those a screen reader does not see.
fn ui_words(app: &TestApp, el: El) -> Vec<String> {
    let all = app.elements();
    let at = all.iter().position(|e| e.el == el).unwrap();
    all[at + 1..].iter().take_while(|e| e.depth > all[at].depth).filter_map(|e| e.text.clone()).collect()
}

#[test]
fn a_series_can_be_hidden_but_never_the_last() {
    let mut app = show(|| vec![bar_chart(|| vec![series("One", [5.0, 6.0]), series("Two", [70.0, 90.0])]).stacked().build().size(500.0, 260.0)]);
    in_every_look(&mut app);
    let (one, two) = (app.get_role(Role::Toggle, "One"), app.get_role(Role::Toggle, "Two"));
    let on = |app: &TestApp| [one, two].map(|e| app.semantics(e).checked);
    let all = app.picture();
    app.click(two);
    app.settle();
    assert_eq!(on(&app), [Some(true), Some(false)]);
    assert!(all.difference(&app.picture()).visible > 0.01);
    app.click(one);
    assert_eq!(on(&app), [Some(true), Some(false)]);
    app.click(two);
    app.move_to(1.0, 1.0);
    app.advance_ms(800);
    assert!(all.difference(&app.picture()).visible < 0.0001);
}

#[test]
fn odd_numbers_do_no_harm() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    let sets = [vec![], vec![1.0], vec![nan], vec![nan, inf, -inf], vec![0.0; 5], vec![-5.0, 5.0, nan, 1e300, -1e300], vec![1e-300, 2e-300], (0..5000).map(|i| (i as f64).sin()).collect::<Vec<f64>>()];
    let v = signal(sets[0].clone());
    let mut app = show(|| {
        let two = move || vec![series("A", v.get()), series("B", [1.0, 2.0, 3.0])];
        vec![
            row().gap(8.0).children([line_chart(two).build(), area_chart(two).build(), area_chart(two).stacked().build()].map(|c| c.size(180.0, 150.0))),
            row().gap(8.0).children([bar_chart(two).build().size(180.0, 150.0), bar_chart(two).stacked().build().size(180.0, 150.0), sparkline(v).size(100.0, 30.0).label("Small")]),
            donut_chart(move || v.get().into_iter().take(12).enumerate().map(|(i, v)| (format!("P{i}"), v)).collect::<Vec<_>>(), |v| format!("{v}")).w(400.0),
        ]
    });
    for s in sets.iter().chain(sets.iter().rev()) {
        v.set(s.clone());
        for ms in [40, 300, 600] {
            app.advance_ms(ms);
            app.picture();
        }
        for (x, y) in [(60.0, 90.0), (300.0, 90.0), (180.0, 250.0), (90.0, 420.0)] {
            app.move_to(x, y);
            app.picture();
        }
        app.assert_accessible();
    }
}

#[test]
fn charts_do_not_move_for_those_who_do_not_want_it() {
    let v = signal(vec![1.0, 2.0, 3.0]);
    let mut app = show(|| {
        set_reduced_motion(true);
        vec![bar_chart(move || vec![series("A", v.get())]).build().size(300.0, 200.0)]
    });
    v.set(vec![3.0, 1.0, 2.0]);
    app.update();
    let first = app.picture();
    app.advance_ms(800);
    assert!(first.difference(&app.picture()).visible < 0.0001);
}

/// hb hc test --release --test choosing speed -- --ignored --nocapture
#[test]
#[ignore = "only prints numbers"]
fn speed() {
    use std::time::Instant;
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let numbers = |k: f64| (0..200_000).map(|i| (i as f64 / 900.0 * k).sin() * 50.0 + (i as f64 * 1.7).sin() * 9.0).collect::<Vec<f64>>();
    let (one, two) = (numbers(1.0), numbers(1.3));
    let v = signal(one.clone());
    let mut app = show(|| vec![line_chart(move || vec![series("Load", v.get())]).build().size(560.0, 300.0)]);
    app.advance_ms(800);
    for (name, new) in [("first", two.clone()), ("again", one), ("and again", two)] {
        let t = Instant::now();
        v.set(new);
        app.update();
        let first = ms(t);
        let mut frames = vec![];
        for _ in 0..60 {
            let t = Instant::now();
            app.advance_ms(8);
            frames.push(ms(t));
        }
        app.advance_ms(500);
        frames.sort_by(f64::total_cmp);
        let t = Instant::now();
        for x in 0..200 {
            app.move_to(100.0 + 2.0 * x as f32, 150.0);
        }
        println!("200,000 points, {name}: new numbers {first:.2} ms, a frame on the way {:.2} ms (worst {:.2}), pointer {:.3} ms", frames[30], frames[59], ms(t) / 200.0);
    }
    drop(app);
    let sel = Selection::many();
    let mut app = show(|| vec![select_list(100_000usize, sel, |i| body(format!("Row {i}"))).size(560.0, 500.0)]);
    let t = Instant::now();
    app.click(app.get("Row 1"));
    app.keys("ctrl+a");
    println!("choose 100,000 rows: {:.2} ms", ms(t));
    let t = Instant::now();
    for l in [Look::Mac, Look::Fluent, Look::Omarchy, Look::Hayai] {
        set_look(l);
        app.update();
    }
    println!("another look: {:.2} ms", ms(t) / 4.0);
}
