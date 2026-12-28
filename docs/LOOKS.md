# Looks

A look is more than colours: sizes, corners, type, where a check mark goes, what happens on hover. There are four, and an app can change any part of them.

```rust,no_run
use hayai::{*, kit::*};

fn main() {
    run(Look::native().window(WindowOptions { title: "Letters".into(), ..Default::default() }), || {
        set_look(Look::native());
        page().center().child(button("Hello", || ()).primary())
    });
}
```

| | |
|---|---|
| `Look::Hayai` | its own, the same everywhere |
| `Look::Mac` | macOS. With the real Liquid Glass on macOS 26 and later |
| `Look::Fluent` | Windows 11, with Mica. [FLUENT.md](FLUENT.md) has the numbers |
| `Look::Omarchy` | the current theme of [Omarchy](https://omarchy.org), live: change the theme and the app changes with it |

`Look::native()` picks the one of the desktop the app runs on, and `Look::Hayai` where there is none. `Look::native_for(&[Look::Mac])` does that only
for the ones you name: native on a Mac, your own design everywhere else.

## Changing a look

```rust
use hayai::{*, kit::*};

fn app(compact: Signal<bool>) -> El {
    set_look(move || Look::Hayai
        .dark(true)                                   // else it follows the desktop
        .accent(rgb(0x3E7BFA))
        .density(if compact.get() { Density::Compact } else { Density::Regular })
        .change(|t| t.radius.control = 4.0));         // any single value
    page().child(toggle(compact).label("Compact"))
}
```

`set_look` takes a value, a closure or a signal. When it changes, nothing is built again; what differs is painted.
`with_look(Look::Mac, || ..)` is for part of a window. `.rtl(true)` turns rows and controls around for languages written from right to left.

`change` gets the finished [`Tokens`](../src/kit/tokens.rs): `color`, `text`, `radius`, `size`, `moves`, `names` (the words the kit uses itself, for
other languages) and so on.

## One component of your own

`Tokens::redraw` changes how one part is drawn and leaves the rest alone. A part has a `Face`: fill, outline, shadows, glass, opacity and scale.

```rust
use hayai::{*, kit::*};

fn look() -> Skin {
    Look::Hayai.change(|t| t.redraw(|_, part, _, face| match part {
        Part::Button(Kind::Primary) => Face { radius: 99.0, ..face },
        _ => face,
    }))
}
```

## Your own elements

`theme()` has the same values for what you draw yourself. In the closure of a property it is followed like a signal. `themed` is for the properties that
only take a value:

```rust
use hayai::{*, kit::*};

fn panel(inside: El) -> El {
    col().pad(16.0, 16.0).bg(|| theme().surface).border(1.0, || theme().line).themed(|e, t| _ = e.radius(t.radius.card)).child(inside)
}
```

## Without the kit

Nothing here is needed. `system()` has what the user prefers, as signals: `dark`, `accent`, `reduced_motion`, `high_contrast`, `text_scale`.
`.native()` on any element is the glass of macOS or the acrylic of Windows, and `.material(..)` is glass Hayai draws itself, on every system:

```rust
use hayai::*;

fn bar() -> El {
    let glass = Material { blur: 24.0, tint: rgb(0x14161C).a(0.5), saturation: 1.5, refraction: 14.0, rim: 0.35 };
    row().h(52.0).radius(26.0).smooth(0.6).material(glass).native()
}
```
