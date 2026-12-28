# Benchmarks

Measured on 2026-12-26 with a Ryzen 9 9950X3D and an RTX 5090, on a private headless desktop of 4K at 240 Hz (latency at 1000 Hz). Medians of three
rounds taken in turns with `bench/compare.sh`. Hayai / GPUI 0.3 / Electron 45. CPU is per frame.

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

## Reading them fairly

- They are our own numbers, on one fast machine, with scenes we chose. Measure your own case before you believe them.
- Where both reach about 240 fps the display is the limit, and GPUI is as smooth as Hayai. While scrolling, Hayai's longest
  pause was 12 ms (one or two frames late), GPUI's 8 to 9 ms.
- Electron takes the headless display for a 60 Hz one, so its frame rate is capped; its CPU time per frame is comparable.
- Electron needs less video memory in the springs scene (91 against 114 MB).
- Hayai draws real glass in the list; GPUI has no element blur and draws plain panels.
- In the typing test Hayai runs its full editor with a jumping cursor, the others small hand-written ones.

## Running them

They need Linux with Sway installed, and use a private desktop, so nothing shows up on yours.

```sh
(cd bench/gpui && cargo build --release)       # needs the Rust version GPUI wants, 1.100 at the time
(cd bench/electron && npm install)
bench/compare.sh chat                          # or dash5, springs, table, graph, scroll, type ...: listed at the top of the script
```

`examples/bench_scenes.rs`, `bench/gpui` and `bench/electron` are the same scenes written three times. If one of them is not how it should be done in its framework,
please say so.

## Staying fast

`bench/guard.sh` counts processor instructions and allocations of the most common operations, and wake-ups of an idle window. These do not depend on how busy the
machine is, so the script can fail when an operation got slower. It takes under a minute and belongs to every change.
