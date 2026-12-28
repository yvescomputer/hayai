//! `hayai new`: a small app that looks good and builds right away.

use crate::say;
use std::{fs, path::{Path, PathBuf}};

const MAIN: &str = include_str!("../../../examples/hello.rs");
const ICONS: [(&str, &[u8]); 2] = [("icon-256.png", include_bytes!("../assets/icon-256.png")), ("icon-512.png", include_bytes!("../assets/icon-512.png"))];

/// Where new apps get the crate from, unless there is a copy of it here.
const HOME: &str = "https://github.com/yvescomputer/hayai";

/// `name` may be a path; its last part is the name. `hayai` is a folder with the crate. Without one it is the clone this program
/// was built from, or else the crate comes from GitHub.
pub fn run(name: &str, hayai: Option<&str>) -> Result<(), String> {
    let folder = PathBuf::from(name);
    let name = folder.file_name().and_then(|n| n.to_str()).ok_or("this name does not work")?.to_string();
    let good = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if !name.chars().all(good) || !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Err(format!("{name:?} cannot name a Rust package. Use small letters, digits and dashes, starting with a letter"));
    }
    if ["hayai", "test", "core", "std", "alloc", "host", "fn", "main", "self", "crate", "type", "use", "mod"].contains(&name.as_str()) {
        return Err(format!("the name {name} is taken by Rust or Hayai itself"));
    }
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    let crate_in = |f: &Path| fs::canonicalize(f).ok().filter(|h| h.join("src/lib.rs").exists());
    let from = match hayai {
        Some(h) => path(&crate_in(h.as_ref()).ok_or(format!("the crate hayai is not in {h}"))?),
        None => {
            let own = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
            // `cargo install --git` builds in a folder of cargo's, which goes away some day.
            crate_in(own).filter(|h| h.join(".git").exists() && !h.components().any(|c| c.as_os_str() == "checkouts")).map_or(format!("git = {HOME:?}"), |h| path(&h))
        }
    };
    make(&folder, &name, &from).map_err(|e| format!("cannot write to {}: {e}", folder.display()))?;
    say("made", &format!("{}. Next:", folder.display()));
    eprintln!("\n    cd {}\n    hayai dev\n", folder.display());
    Ok(())
}

fn path(hayai: &Path) -> String {
    // Forward slashes work everywhere and need no escaping.
    format!("path = \"{}\"", hayai.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/"))
}

/// The name people see.
pub fn title(name: &str) -> String {
    let mut t = name.replace(['-', '_'], " ");
    if let Some(f) = t.get_mut(..1) {
        f.make_ascii_uppercase();
    }
    t
}

fn make(folder: &Path, name: &str, from: &str) -> std::io::Result<()> {
    let title = title(name);
    fs::create_dir_all(folder.join("src"))?;
    fs::create_dir_all(folder.join("assets"))?;
    let main: String = MAIN.lines().skip(1).map(|l| l.replace("title: \"Hello\"", &format!("title: {title:?}")) + "\n").collect();
    fs::write(folder.join("src/main.rs"), main)?;
    fs::write(folder.join("Cargo.toml"), format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
description = "A small app made with Hayai"

[dependencies]
# Features to add when needed, each makes the program larger: "svg" (svg files as pictures), "shaders" (custom shaders). Without "x11" it needs Wayland on Linux.
hayai = {{ {from}, default-features = false, features = ["a11y", "images", "x11"] }}

# What `hayai build` packs. The id has to be the app_id in main.rs.
[package.metadata.hayai]
name = "{title}"
id = "{name}"
icon = "assets/icon"
categories = "Utility"

[profile.dev]
opt-level = 1

[profile.release]
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
"#))?;
    for (file, data) in ICONS {
        fs::write(folder.join("assets").join(file), data)?;
    }
    fs::write(folder.join(".gitignore"), "/target\n")
}
