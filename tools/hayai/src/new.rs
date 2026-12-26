//! `hayai new`: a small app that looks good and builds right away.

use crate::say;
use std::{fs, path::{Path, PathBuf}};

const MAIN: &str = include_str!("../../../examples/hello.rs");
const ICONS: [(&str, &[u8]); 2] = [("icon-256.png", include_bytes!("../assets/icon-256.png")), ("icon-512.png", include_bytes!("../assets/icon-512.png"))];

/// `name` may be a path; its last part is the name. `hayai` is the folder of the crate, if not the one this program was built from.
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
    let hayai = Path::new(hayai.unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")));
    let hayai = fs::canonicalize(hayai).ok().filter(|h| h.join("src/lib.rs").exists())
        .ok_or(format!("the crate hayai is not in {}. Say where it is with --hayai <folder>", hayai.display()))?;
    make(&folder, &name, &hayai).map_err(|e| format!("cannot write to {}: {e}", folder.display()))?;
    say("made", &format!("{}. Next:", folder.display()));
    eprintln!("\n    cd {}\n    hayai dev\n", folder.display());
    Ok(())
}

/// The name people see.
pub fn title(name: &str) -> String {
    let mut t = name.replace(['-', '_'], " ");
    if let Some(f) = t.get_mut(..1) {
        f.make_ascii_uppercase();
    }
    t
}

fn make(folder: &Path, name: &str, hayai: &Path) -> std::io::Result<()> {
    let title = title(name);
    fs::create_dir_all(folder.join("src"))?;
    fs::create_dir_all(folder.join("assets"))?;
    let main: String = MAIN.lines().skip(1).map(|l| l.replace("title: \"Hello\"", &format!("title: {title:?}")) + "\n").collect();
    fs::write(folder.join("src/main.rs"), main)?;
    // Forward slashes work everywhere and need no escaping.
    let hayai = hayai.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
    fs::write(folder.join("Cargo.toml"), format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
description = "A small app made with Hayai"

[dependencies]
# Features to add when needed, each makes the program larger: "svg" (svg files as pictures), "shaders" (custom shaders).
hayai = {{ path = "{hayai}", default-features = false, features = ["a11y", "images"] }}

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
