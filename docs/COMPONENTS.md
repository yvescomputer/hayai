# Components

`hayai::kit` has the parts most apps need. They are made of ordinary elements, so every method of `El` works on them, they
take the look the app has, and they can be used with only the keyboard and with a screen reader.

![Controls in four looks](images/looks.webp)

`cargo run --release --example gallery` shows all of them running. `cargo doc --open` has every function with its options.
[LOOKS.md](LOOKS.md) is about how they look.

## The three habits

* **What can change is a signal.** `toggle(on)` shows and sets the signal `on`. There is no "on change": watch the signal with `effect`, or
  read it where it is needed.
* **Names matter.** A control without words of its own gets one with `.label("Volume")`, or stands in a `setting` or `labelled`, which name it.
  Screen readers and tests find it by that name.
* **What opens ends with a verb**: `.open()` for dialogs, `.show()` for messages, `.build()` for tables, charts and tab bars.

```rust
use hayai::{*, kit::*};

fn account() -> El {
    let (name, city, news) = (signal(String::new()), signal(0), signal(true));
    page().pad(24.0, 24.0).gap(16.0).children([
        title("Account"),
        labelled("Name", text_field(name).hint("As it should appear on the invoice")),
        labelled("City", select(city, [(0, "Zürich"), (1, "Tokyo"), (2, "Oslo")])),
        setting("News", "One mail a month", toggle(news)),
        row().gap(10.0).children([
            button("Save", move || _ = toast(format!("Saved, {}", name.peek())).mood(Mood::Good).show()).primary(),
            button("Delete the account", || _ = alert("Delete the account?", "This cannot be undone.").cancel().danger("Delete", || ()).open()).danger(),
        ]),
    ])
}
```

## Words and small things

| | |
|---|---|
| `page()` | the root of a window, with the look's background |
| `title`, `heading`, `body`, `note` | the kinds of text |
| `card([..])`, `frame(el)`, `divider()` | areas and lines |
| `badge("Paid", Mood::Good)` | a word with a mood |
| `avatar("Mika Tanaka")`, `avatar_picture`, `avatars(names, 4)` | people |
| `link("The guide", open_url("https://.."))` | words that lead somewhere |
| `kbd("ctrl+k")` | keys, written as this system does |
| `empty(icon, "Nothing here yet", "..")` | what stands where nothing is yet |

## Buttons

`button("Save", || ..)` and `icon_button(svg, "Save", || ..)`. What they are for: `.primary()`, `.danger()`, `.quiet()`. Size:
`.small()`, `.large()`. Also `.icon(svg)`, `.trailing(el)`, `.loading(signal)`, `.disabled(..)`, and `menu_button("Sort", || vec![..])`.

## Choosing

| | |
|---|---|
| `toggle(on)` | a switch, clicked or dragged |
| `checkbox(on, "Remember me")` | `.mixed(..)` for one that stands for several |
| `radios(size, [(S, "Small"), (L, "Large")])` | one of a few, all visible |
| `segmented(view, [..])` | one of a few next to each other |
| `select(size, [..])` | a button that opens a list |
| `combobox(country, countries)` | the same, found by typing |
| `slider(volume, 0.0..=100.0, 1.0)`, `range_slider(from, to, ..)` | numbers by hand |
| `stepper(guests, 1.0..=8.0, 1.0)` | a small number with two buttons |
| `calendar`, `range_calendar`, `date_field`, `time_field` | days and times |
| `color_picker(color, true)`, `color_well` | colours, with or without opacity |
| `drop_zone("Drop pictures here", "or click", \|files\| ..)` | files |

## Fields

`text_field`, `text_area`, `search_field`, `number_field`. They take a `Signal<String>` and everything `input` can do: `.hint()`, `.validate()`,
`.format()`, `.password()`, `.reveal_password(shown)`, `.on_submit()`. `labelled("Name", field)` puts a name above it and shows what is wrong below.

## Finding the way

`sidebar`, `tabs`, `tab_bar` (open documents: moved, closed, opened), `breadcrumbs`, `pagination`, `steps`, `tree_view`, `accordion`,
`disclosure`, `menus` (a menu bar; on a Mac it is the system's), and `open_palette()`: a searchable list of every command the window has right now.

```rust
use hayai::{*, kit::*};

fn window() -> El {
    let (place, width, open) = (signal("inbox"), signal(210.0_f32), signal(true));
    let side = sidebar(place, [
        section("", [entry("inbox", "Inbox").badge("12"), entry("sent", "Sent")]),
        section("Projects", [entry("garden", "Garden").color(rgb(0x2E9E5B))]),
    ]);
    let main = col().grow().pad(20.0, 20.0).child(title(move || place.get().to_string()))
        // Offered in the palette, with its keys, as long as this element is there.
        .command("New letter", "ctrl+n", || ())
        .command("Find anything", "ctrl+k", open_palette);
    page().child(split_view(width, open, side, main).grow())
}
```

`app_window(title, side, tools, content)` is a whole window with its title bar as the system has it: buttons at the left on a Mac, at the
right on Windows. Open it with `Look::native().app_window(WindowOptions { .. })`.

## Lists and tables

`select_list` and `data_table` are of any length: only the rows in view exist. `Selection::one()` or `Selection::many()` keeps what is
chosen, with Shift, Ctrl, arrow keys and Ctrl+A.

```rust
use hayai::{*, kit::*};

fn invoices() -> El {
    let (chosen, sort) = (Selection::many(), signal(None::<Sort>));
    col().fill().children([
        data_table(50_000_usize, [
            column("Number", 100.0, |i| body(format!("#{i:05}")).tabular()).sortable(),
            column("Customer", 170.0, |i| body(format!("Customer {}", i % 90)).one_line()).grow(1.0),
            column("Amount", 110.0, |i| body(format!("{}.00", 40 + i * 37 % 960)).tabular()).align(1.0),
        ]).sort(sort).choose(chosen).build().label("Invoices").grow(),
        note(move || format!("{} chosen", chosen.len())),
    ])
}
```

The table does not sort by itself: it says in `sort` what was asked for, and the app gives its rows in that order. For rows that belong to things and
move with them use `list_of`; [the guide](GUIDE.md#4-what-is-there-and-what-is-not) has the plain `list`.

## Above the window

| | |
|---|---|
| `modal("Rename")` | a dialog: `.about(..)`, `.body(\|\| ..)`, `.ready(signal)`, `.cancel()`, `.action("Rename", \|\| ..)`, `.open()` |
| `alert("Delete it?", "..")` | a question that needs an answer |
| `sheet(Side::Right, "Filter")` | the same from an edge of the window |
| `toast("Moved").action("Undo", undo).show()` | a message in the corner. They pile up, and wait while the pointer is there |
| `button(..).popup(open, Side::Below, \|\| ..)` | something next to what it belongs to |
| `el.context_menu(\|\| vec![item("Copy", copy).keys("ctrl+c"), separator(), ..])` | menus, also `el.menu(..)`. `.checked(..)` is for what is on or off, `.chosen(..)` for one of several |
| `el.tooltip("..")`, `tour([stop(el, "Start here", "..")], done)` | help |

## Progress

`progress(part)` and `progress_ring(part)` take `Some(0.4)`, or `None` while nobody knows. `spinner()` has nothing to say, `skeleton()` is the shape of
what is on its way.

## Charts

`line_chart`, `area_chart`, `bar_chart`, `donut_chart` and `sparkline`. Hundreds of thousands of points are fine: no peak gets lost.

```rust
use hayai::{*, kit::*};

fn visitors() -> El {
    let year = signal(vec![12.0, 18.0, 9.0, 24.0]);
    line_chart(move || vec![series("Visitors", year.get())])
        .names(|i| ["Spring", "Summer", "Autumn", "Winter"][i].into())
        .values(|v| format!("{v:.0} K"))
        .build().h(220.0)
}
```

They follow their signal and move to the new numbers. The pointer and the arrow keys go through the points, and a screen reader hears the range.
