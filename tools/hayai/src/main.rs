//! `hayai`: makes, runs, checks and packs Hayai apps.

mod compile;
mod dev;
mod doctor;
mod json;
mod new;
mod pack;
mod project;
mod tweak;
mod watch;

use project::Pick;

const HELP: &str = "\
Makes, runs, checks and packs Hayai apps.

  hayai new <name>     a new app in a folder of that name
  hayai dev            runs the app; saved changes show up in the running window
  hayai build          a small, fast release, packed for this system
  hayai doctor         checks GPU, drivers, desktop, fonts and compiler

Options for dev and build:
  -p, --package <name>   which package of a workspace
  --bin <name>, --example <name>
  --target <triple>      builds for another system (build)
  -- <args>              for the app itself (dev)
Options for new:
  --hayai <folder>       a copy of the crate hayai to use, instead of the one on crates.io
";

/// One line of progress.
fn say(what: &str, text: &str) {
    use std::io::IsTerminal;
    let color = match what {
        "error" | "stopped" => 31,
        _ => 36,
    };
    if std::io::stderr().is_terminal() {
        eprintln!("\x1b[1;{color}m{what:>10}\x1b[0m  {text}");
    } else {
        eprintln!("{what:>10}  {text}");
    }
}

fn main() {
    if let Some(work) = std::env::var_os("HAYAI_WRAP") {
        compile::wrapped(work.as_ref());
    }
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // As `cargo hayai ...`
    if args.first().is_some_and(|a| a == "hayai") {
        args.remove(0);
    }
    if let Err(e) = command(&args) {
        say("error", &e);
        std::process::exit(1);
    }
}

fn command(args: &[String]) -> Result<(), String> {
    let mut pick = Pick::default();
    let (mut names, mut rest) = (vec![], vec![]);
    let (mut target, mut hayai) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-p" | "--package" => pick.package = Some(value()?),
            "--bin" => pick.bin = Some(value()?),
            "--example" => pick.example = Some(value()?),
            "--target" => target = Some(value()?),
            "--hayai" => hayai = Some(value()?),
            "--" => rest.extend(it.by_ref().cloned()),
            "-h" | "--help" => names.insert(0, "help".to_string()),
            a if a.starts_with('-') => return Err(format!("there is no option {a}. See: hayai help")),
            _ => names.push(a.clone()),
        }
    }
    match names.first().map_or("help", |s| s.as_str()) {
        "dev" => dev::run(&pick, rest),
        "new" => new::run(names.get(1).ok_or("which name? hayai new <name>")?, hayai.as_deref()),
        "build" => pack::run(&pick, target.as_deref()),
        "doctor" => doctor::run(),
        "help" => {
            print!("{HELP}");
            Ok(())
        }
        c => Err(format!("there is no command {c}. See: hayai help")),
    }
}
