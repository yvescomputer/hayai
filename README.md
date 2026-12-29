<h1 align="center">Hayai 速い</h1>

<p align="center">
  <a href="https://crates.io/crates/hayai-ui"><img alt="hayai-ui on crates.io" src="https://img.shields.io/crates/v/hayai-ui.svg?label=hayai-ui"></a>
</p>

<p align="center">A UI framework for desktop apps, written from scratch in Rust.<br>Blatantly fast, free to look like anything, and native where you want it.</p>

<p align="center">
  <a href="docs/GUIDE.md">Guide</a> · <a href="docs/COMPONENTS.md">Components</a> · <a href="docs/LOOKS.md">Looks</a> · <a href="docs/PLATFORMS.md">Platforms</a> ·
  <a href="docs/BENCHMARKS.md">Benchmarks</a> · <a href="docs/ARCHITECTURE.md">How it works</a>
</p>

![An app made with Hayai: cards, a drawing, lists that can be sorted by hand](docs/images/layout.webp)

```rust,no_run
use hayai::*;

fn main() {
    run(WindowOptions::default(), || {
        let count = signal(0);
        col().center().gap(12.0).children([
            text(move || format!("Clicked {} times", count.get())).font(20.0, 650.0),
            row().pad(18.0, 10.0).radius(13.0).smooth(0.6)
                .bg(Fill::vertical(rgb(0xFF8F6E), rgb(0xE9546B)))
                .on_click(move || count.update(|c| *c += 1))
                .child(text("Click me")),
        ])
    });
}
```

**Hayai is young.** A large chat app has been moved to it, but its interface still changes and some platforms have seen
little testing. [What has been tested where](docs/PLATFORMS.md#where-it-has-been-tested) is written down honestly.

## Start

You need Rust 1.93 or newer, and on Linux `pkg-config` and libwayland (Debian, Ubuntu: `sudo apt install pkg-config libwayland-dev`). `hayai doctor` says what is missing.

In an existing Rust app, install [hayai-ui](https://crates.io/crates/hayai-ui) and import it with `use hayai::*;`.

```sh
cargo add hayai-ui
```

If you already depend on Hayai from GitHub, replace the `hayai` entry in `[dependencies]` with this line to keep the same imports and feature names.

```toml
hayai = { package = "hayai-ui", version = "0.1" }
```

To create a new app with live reload and packaging, install the Hayai CLI from GitHub.

```sh
cargo install --git https://github.com/yvescomputer/hayai hayai-cli
hayai new notes      # a small app with an icon
cd notes
hayai dev            # runs it; saved changes show up in the running window (Linux and macOS)
hayai build          # a small, fast release, packed for this system
```

[The guide](docs/GUIDE.md) teaches all of it in about 20 minutes. To look around first:

```sh
git clone https://github.com/yvescomputer/hayai && cd hayai
cargo run --release --example gallery            # all components, in every look
cargo run --release --example demo               # 100,000 rows under glass
cargo run --release --example layout             # lists, tables, menus, gestures, motion
cargo run --release --example graphics           # pictures, paths, shaders, blending
cargo run --release --example panel              # a bar, a launcher and a notice (Linux)
cargo run --release --example editor -- <file>   # code editor; a 100 MB file opens at once
cargo run --release -p hayai-notes               # a notes app
```

## What it has

![The same controls in four looks](docs/images/looks.webp)

- **Looks.** `set_look(Look::native())` follows the system: Liquid Glass on macOS, Fluent and Mica on Windows, and the current theme on
  [Omarchy](https://omarchy.org). Or be native on one system only, keep your own design everywhere, and change any single value. [More](docs/LOOKS.md)
- **Components.** Buttons to date pickers, tables, trees, dialogs, menus, command palette, charts. [All of them](docs/COMPONENTS.md)
- **Freedom.** Gradients, smooth corners, shadows, real glass, blur, blend modes, WGSL shaders, paths, canvas, springs, keyframes,
  shared elements, enter and exit animations.
- **Text.** Unicode line breaking, right-to-left, fallback fonts, rich text, Markdown, fields, an editor for huge files, input methods.
- **Layout.** Flex, grid, wrapping, sticky, virtual lists and tables of any length, split panes, drag and drop.
- **Desktop.** Several windows, popups, clipboard, files dropped in, dialogs, notifications, shortcuts. On Linux also bars, docks and overlays.
- **Accessibility.** Screen readers on all three systems, keyboard use everywhere, less motion for those who asked for it.
- **Tools.** Live reload in about 0.2 s that keeps the state, an inspector and a profiler (Ctrl+Shift+I), and tests that click, type and compare pictures
  without a window.

![Glass over a shader, pictures and blending](docs/images/graphics.webp)

## How it stays fast

- **Nothing is rebuilt.** The tree is built once. A signal patches exactly the elements that read it.
- **Two threads.** App code never runs on the thread that shows frames, so scrolling and animation go on while it is busy.
- **Layers stay on the GPU.** Moving one costs a few dozen bytes per frame; unchanged ones cost nothing.
- **The first picture does not wait for the GPU.** The CPU draws it, and the GPU takes over unseen. No usable GPU? The CPU carries on.
- **Late drawing.** A frame waits until just before the deadline, so it shows the newest input.
- **Idle is idle.** No timers, no polling, no frames when nothing changes.

| 4K, 240 Hz, medians | Hayai | GPUI | Electron |
|---|---|---|---|
| Launch to first text | **52 ms** | 235 ms | 418 ms |
| Scroll to pixels | **0.94 ms** | 2.0 ms | 9.3 ms |
| Chat with 10,000 messages, text streaming in, CPU per frame | **0.20 ms** | 0.91 ms | 8.4 ms |
| 20,000 live cells | **172 fps** | 12 fps | 8 fps |
| Memory, list | **63 MB** | 111 MB | 471 MB |
| Program size | **5.6 MB** | 23 MB | about 275 MB |

Our own numbers on one fast PC. [All of them, how they were measured, and where the others are as good](docs/BENCHMARKS.md).

## Not there yet

Spell checking, hyphenation, word breaking for Thai and similar scripts, vertical text, live reload on Windows, phones.

## Taking part

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build and check it. Hayai is under the [MIT licence](LICENSE), by
[Yves Computer Company](https://yves.computer); [what it contains of others](THIRD-PARTY.md) has licences of its own.
