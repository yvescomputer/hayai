//! Text fields of all kinds. Prints what they hold, for checking them with real keys: bench/edit.sh
use hayai::{kit::*, *};

fn told(name: &'static str) -> impl Fn(&Rope) + 'static {
    move |t| println!("{name} = {:?}", t.to_string())
}
fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn main() {
    let options = WindowOptions { title: "Fields".into(), app_id: "dev.hayai.fields".into(), width: 760, height: 620, min_size: Some((360, 300)), ..Default::default() };
    run(Look::Hayai.window(options), || {
        set_look(Look::Hayai);
        let (mail, number, amount) = (signal(String::new()), signal(String::new()), signal(25.0));
        effect(move || println!("amount = {}", amount.get()));
        let column = |fields: [El; 4]| col().grow().w(0.0).min_w(260.0).gap(18.0).children(fields);
        let left = column([
            labelled("Name", text_field("").hint("Ada Lovelace").max_len(40).on_change(told("name")).on_submit(told("submit")).autofocus()),
            labelled("Email", text_field(mail).hint("you@example.com").filter(|c| !c.is_whitespace()).on_change(told("mail"))
                .validate(|s| (!s.is_empty() && !s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))).then(|| "This is no address yet".into()))),
            labelled("Password", text_field("").password().hint("At least 8 characters").on_change(told("password"))
                .validate(|s| (!s.is_empty() && s.chars().count() < 8).then(|| format!("{} more", 8 - s.chars().count())))),
            labelled("Card number", text_field(number).hint("0000 0000 0000 0000").tabular().on_change(told("card"))
                .format(|s| digits(s).as_bytes().chunks(4).take(4).map(|c| str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(" "))),
        ]);
        let right = column([
            labelled("Amount", number_field(amount, 0.0..=500.0, 1.0)),
            labelled("Message", text_area("").hint("Grows with its text").lines(3, 8).on_change(told("message"))),
            labelled("Any script", text_field("Grüße, 世界 👩🏽‍🚀 שלום עולם e\u{301}").on_change(told("script"))),
            labelled("Only to read", text_field("hayai-7f3a-22c1").read_only(true).family(Font::MONO)),
        ]);
        let all = card([
            col().gap(4.0).children([title("Fields"), note("Every kind of input, with real text in it")]),
            row().wrap().gap(24.0).align(Align::Start).children([left, right]),
        ]);
        page().child(col().fill().scroll().pad(24.0, 24.0).center().child(all.w(680.0).max_w(Len::Part(1.0)).shrink(0.0)))
    });
}
