//! Lists and tables with rows that can be chosen.
use super::part;
use hayai::{*, kit::*};

const FIRST: [&str; 12] = ["Aiko", "Hugo", "Ines", "Theo", "Mara", "Luca", "Noor", "Emil", "Yuna", "Omar", "Lena", "Ravi"];
const LAST: [&str; 9] = ["Tanaka", "Moreau", "Okafor", "Lindqvist", "Silva", "Haddad", "Novak", "Keller", "Brandt"];
fn person(i: usize) -> String {
    format!("{} {}", FIRST[i * 7 % 12], LAST[i * 5 % 9])
}

fn table_() -> El {
    let (picked, sort) = (Selection::many(), signal(Some(Sort { column: 0, descending: false })));
    picked.set([1, 2, 3, 6]);
    const N: usize = 50_000;
    let at = move |i: usize| if sort.get().is_some_and(|s| s.descending) { N - 1 - i } else { i };
    let paid = |i: usize| match i % 5 { 0 | 3 => ("Paid", Mood::Good), 1 => ("Open", Mood::Caution), 2 => ("Late", Mood::Bad), _ => ("Draft", Mood::Neutral) };
    let t = data_table(N, [
        column("Number", 100.0, move |i| body(format!("#{:05}", 10_000 + at(i))).one_line().tabular()).sortable(),
        column("Customer", 170.0, move |i| {
            let n = person(at(i));
            row().align(Align::Center).gap(9.0).children([avatar(&n).size(22.0, 22.0), body(n).one_line()])
        }).grow(1.0),
        column("State", 100.0, move |i| { let (s, m) = paid(at(i)); row().align(Align::Center).child(badge(s, m)) }),
        column("Amount", 110.0, move |i| body(format!("{}.00 €", 40 + at(i) * 37 % 960)).one_line().tabular()).align(1.0),
    ]).sort(sort).choose(picked).build().label("Invoices").h(420.0);
    part("Table", "50,000 rows. Click, Shift, Ctrl, arrow keys, Ctrl+A, columns that change their width", [
        frame(t), note(move || format!("{} of 50,000 chosen", picked.len())).tabular(),
    ])
}

fn lists() -> El {
    let (one, many) = (Selection::one(), Selection::many());
    one.set([2]);
    many.set([1, 2, 3, 5]);
    let frame = |l: El, name: &str| frame(l.label(name).h(250.0)).grow().w(0.0);
    part("Lists", "One row, or many", [row().gap(14.0).children([
        frame(select_list(200usize, one, |i| body(person(i)).one_line()), "One"), frame(select_list(200usize, many, |i| body(person(i + 3)).one_line()), "Many"),
    ])])
}

pub fn columns() -> [Vec<El>; 3] {
    [vec![table_()], vec![lists()], vec![]]
}
