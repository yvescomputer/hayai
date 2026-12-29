# Hayai in 20 minutes

From an empty folder to a tested app you can hand to somebody. Every piece of code here is compiled by the tests, so it
works as it stands. [ARCHITECTURE.md](ARCHITECTURE.md) has the details, and `cargo doc --open` has every function.

## 1. A window

```sh
hayai new notes      # a small app with an icon
cd notes
hayai dev            # runs it; saved changes show up in the running window
```

`hayai` is the tool in `tools/hayai`; `cargo run` works as well. This is a whole app:

```rust,no_run
use hayai::*;

fn main() {
    run(WindowOptions { title: "Notes".into(), app_id: "notes".into(), ..Default::default() }, || {
        col().center().child(text("Hello").font(32.0, 700.0))
    });
}
```

`run` opens the window and calls the closure **once**. It returns an element, `El`: the content of the window.

## 2. Elements

There are few kinds: `col()` and `row()` for boxes that line up their children, `text`, `image`, `input`, `list`, and some
more. Everything else is a method on `El`, and all of them can be used on all elements.

```rust
use hayai::*;

fn card(name: &str, about: &str) -> El {
    row().gap(12.0).pad(16.0, 14.0).align(Align::Center)
        .radius(18.0).bg(rgb(0x1C1E24)).border(1.0, rgb(0xFFFFFF).a(0.08))
        .children([
            col().size(40.0, 40.0).radius(20.0).bg(Fill::vertical(rgb(0xFF8F6E), rgb(0xE9546B))),
            col().grow().gap(2.0).children([
                text(name).font(15.0, 600.0),
                text(about).color(rgb(0x9A9FAB)),
            ]),
        ])
}
```

* `pad` is room inside, `gap` is room between children. There are no margins.
* `grow()` takes the room that is left, `w` and `h` fix a size. `w(Len::Part(0.5))` is half of the parent.
* `align` is where children go across the direction of the box, `justify` is along it. `center()` does both.
* Lengths are logical pixels. The desktop's scale is taken care of.
* `row().wrap()` breaks into lines, `grid(3)` and `grid(Columns::Fill(180.0))` make columns.
* `.pin(left, top, right, bottom)` takes an element out of the flow and fixes its edges to the parent, `.fill()` fixes all four.

A component is a function that returns an `El`, as `card` is. There is nothing else to learn about components.

## 3. State

A `signal` holds a value. Whoever reads it with `get()` is told when it changes.

```rust
use hayai::*;

fn counter() -> El {
    let count = signal(0);
    row().gap(16.0).children([
        text(move || format!("Clicked {} times", count.get())),
        text("Again").on_click(move || count.update(|c| *c += 1)),
    ])
}
```

Properties take a value or a closure. `text("Hi")` stays as it is; `text(move || ..)` is a **live** property, and when `count`
changes, only this text is made again. Your function does not run a second time and nothing is compared with anything.
So the one mistake to avoid is to read a signal outside of a closure: `text(count.get().to_string())` shows 0 forever.

Signals are small handles, so copy them into as many closures as you like. They live as long as the element they were made in.

```rust
use hayai::*;

fn basket(prices: Signal<Vec<f64>>) -> El {
    // Worked out again only when `prices` changes, and it only tells others if the sum is another one.
    let sum = memo(move || prices.with(|p| p.iter().sum::<f64>()));
    // Runs now and after every change.
    effect(move || eprintln!("the basket costs {}", sum.get()));
    col().gap(6.0).children([
        text(move || format!("{:.2}", sum.get())).font(20.0, 650.0)
            .color(move || if sum.get() > 100.0 { rgb(0xFF7A7A) } else { rgb(0xFFFFFF) }),
        text("Empty it").on_click(move || prices.set(vec![])),
    ])
}
```

`peek()` reads without listening, `with(|v| ..)` reads without copying.

Signals and effects go away with the element they were made in, or with their `view`, row, overlay or window. In
handlers such as `on_click` there is no such place, so change signals there and let the page follow. What a handler
does make lives as long as the app, unless you hold it with `scope`.

## 4. What is there and what is not

```rust
use hayai::*;

#[derive(Clone, PartialEq)]
struct Task {
    id: u32,
    name: String,
    done: bool,
}

fn tasks(all: Signal<Vec<Task>>) -> El {
    let toggle = move |id: u32| all.update(|v| v.iter_mut().filter(|t| t.id == id).for_each(|t| t.done ^= true));
    col().gap(8.0)
        .each(all, |t| t.id, move |t| {
            let id = t.peek().id;
            row().gap(10.0).on_click(move || toggle(id)).children([
                text(move || if t.get().done { "✓" } else { "·" }).w(16.0),
                text(move || t.get().name),
            ]).glide(Spring::SMOOTH).enter(Motion::FADE.up(8.0)).exit(Motion::FADE)
        })
        .child_if(move || all.with(|v| v.is_empty()), || text("Nothing to do").color(rgb(0x9A9FAB)))
}
```

* `each` makes one element per item and keeps it with its item, found by the key. New items get new elements, others stay, and
  with `glide` they move to their new place.
* `child_if` makes a child when the condition becomes true and removes it when it is not any more.
* `show(..)` only hides. `dynamic(|| vec![..])` builds children from scratch whenever something it read changes.

For thousands of rows use `list`: only what is in view exists, so its length does not matter.

```rust
use hayai::*;

fn log(lines: Signal<Vec<String>>) -> El {
    list(move || lines.with(Vec::len), 24.0, move |i| {
        text(lines.with(|l| l.get(i).cloned().unwrap_or_default())).family(Font::MONO).one_line()
    }).fill()
}
```

If rows differ in height, say `about(60.0)` instead of `24.0`. `table` puts columns on top, with sorting and resizing.

## 5. Input

```rust
use hayai::*;

fn sign_up() -> El {
    let (name, open) = (signal(String::new()), signal(false));
    let field = || col().pad(12.0, 9.0).radius(10.0).bg(rgb(0x000000).a(0.3)).border(1.0, rgb(0xFFFFFF).a(0.12));
    let send = move || if !name.peek().is_empty() { open.set(true) };
    let button = text("Send").text_align(0.5).pad(16.0, 9.0).radius(10.0).bg(rgb(0x3B7BFF));
    let over = button.hovered();
    col().gap(10.0).w(280.0).shortcut("ctrl+enter", send).children([
        field().child(input(name).hint("Your name").on_submit(move |_| send())),
        button.on_click(send).tooltip("Ctrl+Enter")
            .scale(move || if over.get() { 1.04 } else { 1.0 })
            .popover(open, |p| p, move || field().child(text(move || format!("Thank you, {}!", name.get())))),
    ])
}
```

* `on_click` also makes an element reachable with Tab and tells screen readers that it is a button.
* `input` follows its signal in both directions. `editor` is for many lines, up to whole files.
* "ctrl" in shortcuts is the command key on a Mac.
* Dragging is `on_drag`, `drag_source` and `drop_target`; `each(..).reorder(..)` sorts by hand. Menus are `menu` and `context_menu`,
  windows on top `dialog`.
* `on_paste` gets pictures and files from the clipboard and says whether it took them; text goes on to the field with the keyboard.
* `on_event` sees everything, if you need more. `.selectable()` lets people select and copy the text in an element.

Where things are is there as signals too: `scrolled()` and `content_size()` of what scrolls, `placed()` and `measured()` of any
element, `hovered()`, `pressed()`, `focused()` and `focused_by_key()`. A fade at the edge of a list needs no more than the first two.

### Bars and overlays (Linux)

A panel is a window that belongs to an edge of the screen. Menus and tooltips it opens may be larger than itself.

```rust,no_run
use hayai::*;

fn main() {
    let bar = Panel { edges: Edges::TOP_BAR, reserve: Reserve::Own, ..Default::default() };
    run(WindowOptions { height: 32, kind: WindowKind::Panel(bar), ..Default::default() }, || {
        row().fill().pad(12.0, 0.0).align(Align::Center).child(text("Hello from the top"))
    });
}
```

`level` puts it behind or above windows, `keys` says when it gets the keyboard, `click_through` lets clicks pass, `screen` picks one of
`screens()`. `examples/panel.rs` has a bar, a launcher and a notice. It needs a desktop with layer shell (not GNOME) or X11; elsewhere it is a
normal window.

## 6. Finished components

You can make everything yourself, but need not. `hayai::kit` has buttons, fields, switches, sliders, choices and more, in several looks:

```rust
use hayai::{*, kit::*};

fn settings() -> El {
    set_look(Look::native());
    let (sounds, volume) = (signal(true), signal(40.0));
    page().pad(24.0, 24.0).gap(14.0).children([
        title("Settings"),
        setting("Sounds", "When a message arrives", toggle(sounds)),
        setting("Volume", "", slider(volume, 0.0..=100.0, 1.0).w(180.0)),
        button("Done", || close_window(this_window())).primary(),
    ])
}
```

`Look::native()` is the look of the desktop the app runs on: macOS, Windows 11, or the theme of Omarchy. The kit is made of ordinary
elements, so every method from above works on it. `theme()` gives you its colours for your own: `.bg(|| theme().surface)`.
`cargo run --example gallery` shows all of it.

Without the kit, `system()` tells what the user prefers, as signals: `dark`, `accent`, `reduced_motion`, `text_scale`. Where macOS and Windows
have glass, `.native()` on any element uses theirs. Elsewhere `.material(..)` draws it.

`set_zoom(1.25)` makes the whole app larger, `zoom()` is the signal with it: all a "text size" setting or Ctrl and + need.

## 7. Motion

Say where things are; springs bring them there. `opacity`, `scale`, `offset`, `rotate`, `blur` and scrolling are done by the render thread
and stay smooth while your code is busy.

```rust
use hayai::*;

fn drawer(open: Signal<bool>) -> El {
    col().size(260.0, 400.0).radius(20.0).bg(rgb(0x24262E))
        .spring(Spring::SMOOTH)
        .offset(move || if open.get() { (0.0, 0.0) } else { (-280.0, 0.0) })
        .opacity(move || if open.get() { 1.0 } else { 0.0 })
}

fn heart(liked: Signal<bool>) -> El {
    let e = text("♥").font(28.0, 700.0).color(move || if liked.get() { rgb(0xFF5C7A) } else { rgb(0x6B707C) });
    e.on_click(move || {
        liked.update(|l| *l ^= true);
        e.play(Keys::new().to(0.09, Motion::NONE.scale(1.35)).to(0.22, Motion::NONE));
    })
}
```

* `enter` and `exit` are for coming and going, `glide` for changes of the layout.
* `Motion::APPEAR` is for pages and whatever else a click brings up: a fade that can be read from the first picture on. With
  `.swift()` any other entrance starts at full speed, too, instead of from standstill.
* `glide_once` is for a single change: a sidebar that slides open, but whose border follows the pointer at once.
* `shared("photo 7")` on two elements: when one goes as the other comes, it flies there.
* People who asked their desktop for less motion get none, without any work of yours.

## 8. Drawing

`canvas` is for what boxes cannot do. It is painted again when a signal it read changes.

```rust
use hayai::*;

fn chart(values: Signal<Vec<f32>>) -> El {
    canvas(move |p| values.with(|v| {
        let step = p.w() / (v.len().max(2) - 1) as f32;
        let at = |i: usize| (step * i as f32, p.h() * (1.0 - v[i]));
        let mut line = Path::new();
        for i in 0..v.len() {
            let (x, y) = at(i);
            line = if i == 0 { line.move_to(x, y) } else { line.line_to(x, y) };
        }
        p.stroke(&line, 2.5, rgb(0x7AD7FF));
    })).h(120.0)
}

fn aurora() -> El {
    shader("fn pixel(at: vec2f) -> vec4f {
        let wave = sin(at.x * 0.01 + time) * 0.5 + 0.5;
        return vec4f(0.1, wave * 0.6, 0.5, 1.0);
    }").fill()
}
```

`image("photo.jpg")` loads in the background, `icon(svg)` takes the colour of the text. If a widget has to measure itself and handle
input on its own, implement `Widget`.

## 9. Work that takes time

Your code has a thread of its own, apart from the one that draws. Even so, clicks wait for it, so long work goes elsewhere:

```rust
use hayai::*;
use std::time::Duration;

fn word_count(path: String) -> El {
    let words = signal(None);
    // The first closure runs on another thread, the second one here with the result.
    background(move || std::fs::read_to_string(path).map(|s| s.split_whitespace().count()).ok(), move |n| words.set(n));
    let seconds = signal(0);
    every(Duration::from_secs(1), move || seconds.update(|s| *s += 1));
    col().children([
        text(move || words.get().map_or("Counting".into(), |n| format!("{n} words"))),
        text(move || format!("open for {} s", seconds.get())).tabular(),
    ])
}
```

`every` ends with the element it was made in, `after` runs once, and `spawn` takes a future. From threads of your own, `post(|| ..)` runs something here.

## 10. Testing

`TestApp` runs an app without a window and without waiting: time only passes when you say so.

```rust
use hayai::{*, testing::TestApp};

fn like() -> El {
    let n = signal(0);
    text(move || format!("{} likes", n.get())).on_click(move || n.update(|n| *n += 1))
}

let mut app = TestApp::new(300.0, 200.0, like);
app.click(app.get("0 likes"));
app.get("1 likes");                      // panics with a listing of what is there
app.key(Key::Tab);
app.key(Key::Enter);
app.get("2 likes");
app.settle();                            // until nothing moves any more
app.assert_accessible();
assert_eq!(app.picture().w, 300);        // .assert_like("tests/likes.png", ..) compares with a file
```

Input goes the same way as on a real desktop, so `drag`, `wheel`, `type_text` and `key_with` find the mistakes a user would find.
What is only just appearing cannot be clicked yet: `settle()` first. Pictures come from the processor, so they look the same everywhere; only custom
shaders are missing in them.

## 11. Finding out what is wrong

`hayai dev` turns on an inspector (Ctrl+Shift+I): point at something and see its size, its styles and the line that made it. It also shows
which signals ran which effects, and how long frames take. `persist("page", || Page::Home)` is a signal that keeps its
value when the code changes.

* A property does not follow a signal: it was read outside of a closure.
* "this signal is gone": it belonged to an element that was removed. Make it further out, next to what uses it.
* Something is slow: look in the profiler for effects that run too often, and split them.

## 12. Shipping

```sh
hayai doctor         # is everything there?
hayai build          # target/dist: .tar.gz with an installer, .app or .exe
```

Names and icons come from `Cargo.toml`:

```toml
[package.metadata.hayai]
name = "Notes"
id = "ch.example.notes"      # the same as the window's app_id
icon = "assets/icon"         # icon-256.png and icon-512.png
```

On Linux an app uses Wayland, or X11 where there is no Wayland; `HAYAI_PLATFORM=x11` makes it use X11 anyway. An app that does not need X11
can leave it out with the feature `x11`.

Before you give it away: use it with only the keyboard, call `assert_accessible()` in a test, make the window tiny and huge, and switch your desktop to light.

## Where to go from here

`examples/gallery.rs` for the kit, `demo.rs` for glass and big lists, `editor.rs` for text, `graphics.rs` for drawing, `layout.rs` for grids and tables,
`platform.rs` for windows, notifications, files and dragging between apps.
