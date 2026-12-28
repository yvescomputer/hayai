# Working on Hayai

Bugs are most useful with the smallest app that shows them, or with a failing `TestApp` test. For larger changes please open an issue first.

## Setting up

Rust 1.93 or newer. On Linux nothing else is needed to build. The scripts in `bench/` also want `sway`, `grim` and `python3`; `tools/hayai` is a crate
of its own.

```sh
cargo test --workspace
cargo run --release --example gallery       # --profile fast builds quicker and runs nearly as fast
```

## Before a change is finished

* `cargo test --workspace`. The code in `docs/` is compiled too, so keep it right when the API changes.
* `cargo clippy --workspace --all-targets` without warnings.
* `bench/guard.sh`, which fails when something takes more work than before. A limit is only raised for a reason worth writing down.
* For what one can see: `bench/desk.sh bench/shoot.sh out.png target/release/examples/gallery` takes a picture on a private desktop. Reference pictures
  are accepted with `HAYAI_BLESS=1 cargo test`; look at them first.
* For platform code: `bench/platform.sh` (also with `PLATFORM_ON=hyprland` and `PLATFORM_ON=x11`), `bench/a11y.sh`, `bench/edit.sh`,
  `bench/desk.sh bench/check.sh` (Vulkan validation), `bench/torture.sh`, `bench/mac/run.sh`, `bench/win/check.sh`.
  [ARCHITECTURE.md](docs/ARCHITECTURE.md#checking) says what each of them does.

After editing a shader run `shaders/build.sh`.

## What it should stay

* **Fast.** [Rules that keep it fast](docs/ARCHITECTURE.md#rules-that-keep-it-fast) are not negotiable without numbers.
* **Small.** Short code, few comments, and those say why. A new dependency needs a good reason: size and launch time count.
* **Plain.** One-line docs on everything public, in simple words.
* **Usable by everyone.** Keyboard, screen readers, right-to-left, less motion.

By contributing you agree that your work is under the [MIT licence](LICENSE).
