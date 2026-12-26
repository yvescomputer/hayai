//! Whatever a property can be given as has to compile, and without warnings.
#![deny(warnings)]

use crate::testing::TestApp;
use crate::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Good,
    Bad,
}
impl IntoProp<Kind> for bool {
    fn into_prop(self) -> Kind {
        if self { Kind::Good } else { Kind::Bad }
    }
}
fn badge<M>(kind: impl Prop<Kind, M>) -> El {
    let k = signal(Kind::Bad);
    kind.bind(move |v| k.set(v));
    text(move || format!("{:?}", k.get()))
}

#[test]
fn properties_take_values_closures_and_signals() {
    let mut app = TestApp::new(400.0, 400.0, || {
        let (on, half, name, ink) = (signal(true), signal(0.5), signal("signal"), rgb(0x112233));
        half.set(0.25);
        col().opacity(0.5).blur(7.0).rotate(0.1).scale(-1.0).offset((1.0, 2.0)).children([
            row().opacity(move || if on.get() { 1.0 } else { 0.4 }).scale(half).w(200.0).h(move || 20.0),
            row().w(Len::Part(0.5)).h(move || Len::Px(3.0)).bg(ink).hover_bg(Fill::vertical(ink, ink)),
            row().bg(move || ink).border(1.0, ink).scale(2u8).opacity(half),
            text("str"),
            text(String::from("string")),
            text(&String::from("borrowed")),
            text('c'),
            text(move || "closure"),
            text(move || format!("{}", 1)),
            text(name),
            rich("rich"),
            rich(move || Rich::new().text("made")),
            grid(2).columns([Track::Px(20.0), Track::Fr(1.0)]).columns(3).columns(move || 2),
            list(3, 20.0, |i| text(format!("row {i}"))).h(60.0),
            badge(Kind::Good),
            badge(on),
            badge(move || !on.get()),
        ])
    });
    app.settle();
    for t in ["str", "string", "borrowed", "c", "closure", "1", "signal", "rich", "made", "row 2"] {
        app.get(t);
    }
    assert_eq!(app.tree().matches("Good").count(), 2);
}
