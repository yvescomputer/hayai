# Hayai (速い)

A UI framework written from scratch in Rust. Working name. Goal: blatantly fast, beautiful by default, and native where you want it.

```rust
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

New here? [docs/GUIDE.md](docs/GUIDE.md) teaches it in about 20 minutes. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how it works inside.

## Try it

```sh
cargo run --release --example gallery            # all components; add hayai, omarchy, mac or fluent
cargo run --release --example demo               # 100,000 rows under glass
cargo run --release --example layout             # lists, tables, menus, gestures, motion
cargo run --release --example graphics           # pictures, paths, shaders, blending
cargo run --release --example panel              # a bar, a launcher and a notice (Linux)
cargo run --release --example editor -- <file>   # code editor; a 100 MB file opens at once
cargo run --release -p hayai-notes --example many /tmp/notes 10000   # makes sample notes ...
cargo run --release -p hayai-notes /tmp/notes                        # ... for the notes app
```

## What it has

- **Looks.** `set_look(Look::native())` follows the system: Omarchy's current theme (live), Liquid Glass on macOS, Fluent and
  Mica on Windows. `Look::native_for(&[Look::Mac])` does so on some systems only, `with_look` for part of a window, and
  `Look::Hayai` is the same everywhere. Change single values or the drawing of one component as you like.
- **Components** (`hayai::kit`): buttons to date pickers, tables, trees, dialogs, menus, command palette, charts.
- **Freedom.** Gradients, smooth corners, shadows, real glass, blur, blend modes, WGSL shaders, paths, canvas, springs, keyframes,
  shared elements, enter and exit animations.
- **Text.** Unicode line breaking, right-to-left, fallback fonts, rich text, Markdown, fields, an editor for huge files, input methods.
- **Layout.** Flex, grid, wrapping, sticky, virtual lists and tables of any length, split panes, drag and drop.
- **Desktop.** Several windows, popups, clipboard, files dropped in, dialogs, notifications, keyboard layouts, shortcuts.
- **Panels** on Linux: bars, docks, wallpapers and overlays that windows make room for, on Wayland desktops with layer shell and on X11.
- **Accessibility.** Own AT-SPI support on Linux, AccessKit on macOS and Windows, keyboard use everywhere.
- **Tools** (`cargo install --path tools/hayai`): `hayai new`, `hayai dev` (live reload in about 0.2 s, keeps state; Linux),
  `hayai build`, `hayai doctor`. Ctrl+Shift+I opens the inspector and profiler in development builds.
- **Tests** without a window: `hayai::testing` clicks, types, advances time and compares pictures.

## How it stays fast

- **Nothing is rebuilt.** The tree is built once. A signal patches exactly the elements that read it.
- **Two threads.** App code never runs on the thread that shows frames, so scrolling and animation go on while it is busy.
- **Layers stay on the GPU.** Moving one costs a few dozen bytes per frame; unchanged ones cost nothing.
- **The first picture does not wait for the GPU.** The CPU draws it, and the GPU takes over unseen. No usable GPU? The CPU carries on.
- **Late drawing.** A frame waits until just before the deadline, so it shows the newest input.
- **Idle is idle.** No timers, no polling, no frames when nothing changes.

## Results, 2026-12-26

RTX 5090, 4K at 240 Hz (latency at 1000 Hz), private headless desktop, medians of 3 rounds taken in turns with
`bench/compare.sh`. Hayai / GPUI 0.3 / Electron 45. CPU is per frame.

| | Hayai | GPUI | Electron |
|---|---|---|---|
| Launch to first text | 52 ms | 235 ms | 418 ms |
| Scroll to pixels | 0.94 ms | 2.0 ms | 9.3 ms |
| Key to letter, 50,000 lines | 0.93 ms | 2.0 ms | 2.0 ms |
| 5,000 live cells | 243 fps, 0.82 ms | 82 fps, 9.0 ms | 52 fps, 34 ms |
| 20,000 live cells (PC busy) | 172 fps, 3.5 ms | 12 fps, 84 ms | 8 fps, 234 ms |
| Graph, 5,000 nodes, moving camera | 240 fps, 0.14 ms | 40 fps, 23 ms | 57 fps, 27 ms |
| Chat, 10,000 messages, text streaming in | 236 fps, 0.20 ms | 196 fps, 0.91 ms | 57 fps, 8.4 ms |
| Table, 1,000,000 rows, live and sorted | 238 fps, 0.74 ms | 243 fps, 1.4 ms | 54 fps, 5.7 ms |
| 200 springs | 230 fps, 0.17 ms | 234 fps, 1.5 ms | 59 fps, 3.7 ms |
| Scrolling the list | 0.29 ms | 0.95 ms | 5.8 ms |
| Scrolling a long text | 0.12 ms | 0.67 ms | 9.9 ms |
| Open 10,000 elements (PC busy) | 8.2 ms | 69 ms | 91 ms |
| Close them (PC busy) | 4.0 ms | 8.2 ms | 15 ms |
| Resize to pixels (slowest 5%) | 4.2 (4.5) ms | 8.4 (8.6) ms | 8.2 (21) ms |
| Memory, list | 63 MB | 111 MB | 471 MB |
| Video memory, list | 126 MB | 208 MB | 367 MB |
| Program size | 5.6 MB | 23 MB | about 275 MB |

Read them fairly:

- Where both reach about 240 fps the display is the limit, and GPUI is as smooth as Hayai. While scrolling, Hayai's longest
  pause was 12 ms (one or two frames late), GPUI's 8 to 9 ms.
- Electron takes the headless display for a 60 Hz one, so its frame rate is capped; its CPU time per frame is comparable.
- Electron needs less video memory in the springs scene (91 against 114 MB).
- Hayai draws real glass in the list; GPUI has no element blur and draws plain panels.
- In the typing test Hayai runs its full editor with a jumping cursor, the others small hand-written ones.
- `bench/guard.sh` fails when an operation takes more instructions than before.

## Where it has been tested

- **Linux, Wayland:** private Sway and Hyprland desktops with real input through the desktop's protocols, one NVIDIA card. Not yet: AMD, Intel,
  GNOME, KDE, a real touch screen, a real input method service.
- **Linux, X11:** Xwayland with Openbox, picom and fcitx5, and a server without most extensions. Not yet: Xorg on a real screen, other window
  managers, dragging to and from apps that are not made with Hayai.
- **macOS:** all tests pass on a real Mac (M6, macOS 27), and the Mac look, Liquid Glass, light and dark, and idling were checked there with
  `bench/mac/run.sh`. Its screen was locked, so smoothness, latency and a real trackpad are still to be judged by eye.
- **Windows:** only in Wine. Mica, acrylic, snap layouts, touch and input methods have never been seen working on a real PC.
- **Screen readers:** driven by scripts through AT-SPI, not with a real one.

Not there: spell checking, hyphenation dictionaries, word breaking for Thai and similar scripts, vertical text, live reload on Windows.

## Working on it

`cargo test --workspace`, `bench/guard.sh`, `bench/desk.sh bench/check.sh` (GPU validation), `bench/platform.sh` (also with `PLATFORM_ON=hyprland` and `x11`), `bench/edit.sh`, `bench/a11y.sh`,
`bench/torture.sh`. They use a private desktop, so nothing shows up on yours. `bench/compare.sh <scene>` needs GPUI
(`bench/gpui`, Rust 1.100: `RUSTUP_HOME=~/.cache/hayai-dev/rustup rustup run 1.100.0-x86_64-unknown-linux-gnu cargo build --release`)
and Electron (`npm install` in `bench/electron`). Run `shaders/build.sh` after editing a shader, `--profile fast` for quick builds.
