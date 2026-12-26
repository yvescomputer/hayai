//! `hayai build`: a release that is small and fast, packed the way the system wants it.

use crate::{json::Json, project::{Pick, Project, cargo}, say};
use std::{
    fs, io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum System {
    Linux,
    Mac,
    Windows,
}

/// What goes into the package besides the program.
struct About {
    name: String,
    title: String,
    id: String,
    about: String,
    version: String,
    categories: String,
    /// What else the launcher can start: name, what it is called, arguments.
    actions: Vec<[String; 3]>,
    /// Pictures of the icon by size, smallest first.
    icons: Vec<(u32, Vec<u8>)>,
}

pub fn run(pick: &Pick, target: Option<&str>) -> Result<(), String> {
    let p = Project::find(pick)?;
    let host = cfg!(target_os = "macos").then_some(System::Mac).or(cfg!(windows).then_some(System::Windows)).unwrap_or(System::Linux);
    let system = target.map_or(host, |t| if t.contains("windows") { System::Windows } else if t.contains("apple") { System::Mac } else { System::Linux });
    let arch = target.map_or(std::env::consts::ARCH, |t| t.split('-').next().unwrap_or(t));
    let about = About {
        // It names files, too.
        name: p.name.clone(), title: p.title().replace(['/', '\\', ':'], "-"), id: p.setting("id").unwrap_or(&p.name).into(), about: p.about.clone(), version: p.version.clone(),
        categories: p.setting("categories").unwrap_or("Utility").into(), icons: icons(&p)?,
        actions: p.settings.get("actions").list().iter().filter_map(|a| if let [n, t, x] = a.list() { Some([n.str().into(), t.str().into(), x.str().into()]) } else { None }).collect(),
    };
    if about.icons.is_empty() {
        say("note", "no icon. Put square pictures such as icon-256.png and icon-512.png into assets/");
    }
    let dist = p.target.join("dist");
    fs::create_dir_all(&dist).map_err(|e| e.to_string())?;
    say("building", &format!("{} {} for {system:?}, {arch}", about.title, about.version));
    let mut extra = vec![];
    // With hayai-winres in its build script the program brings its own, and two do not link.
    let own = fs::read_to_string(p.root.join("Cargo.toml")).is_ok_and(|m| m.contains("hayai-winres"));
    if system == System::Windows && !own && about.icons.iter().any(|i| i.0 <= 256) {
        let res = dist.join(format!("{}.res", p.name));
        fs::write(&res, resources(&about.icons)).map_err(|e| e.to_string())?;
        extra.push(format!("-Clink-arg={}", res.display()));
    }
    let program = build(&p, target, &extra)?;
    let data = fs::read(&program).map_err(|e| format!("cannot read {}: {e}", program.display()))?;
    if data.windows(13).any(|w| w == b"HAYAI_DEV_APP") {
        return Err("the program contains the development tools. Remove the feature \"dev\" of hayai from Cargo.toml".into());
    }
    let out = pack(system, arch, &about, &data, &dist).map_err(|e| format!("cannot write to {}: {e}", dist.display()))?;
    say("done", &format!("{} ({:.1} MB)", out.display(), data.len() as f64 / 1e6));
    Ok(())
}

/// What a small and fast program needs, as far as Cargo.toml does not decide it itself.
fn profile(manifest: &str) -> Vec<String> {
    let mut inside = false;
    let mut set = vec![];
    for l in manifest.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == "[profile.release]";
        } else if let (true, Some((k, _))) = (inside, l.split_once('=')) {
            set.push(k.trim().to_string());
        }
    }
    [("lto", "\"fat\""), ("codegen-units", "1"), ("panic", "\"abort\""), ("strip", "true")].iter().filter(|(k, _)| !set.iter().any(|s| s == k))
        .map(|(k, v)| format!("profile.release.{k}={v}")).collect()
}

/// Compiles, and returns where the program is.
fn build(p: &Project, target: Option<&str>, extra: &[String]) -> Result<PathBuf, String> {
    let manifest = fs::read_to_string(p.workspace.join("Cargo.toml")).unwrap_or_default();
    let mut c = cargo();
    c.args([if extra.is_empty() { "build" } else { "rustc" }, "--release", "--message-format=json-render-diagnostics"]).args(p.args());
    profile(&manifest).iter().for_each(|o| _ = c.arg("--config").arg(o));
    if let Some(t) = target {
        c.args(["--target", t]);
    }
    if !extra.is_empty() {
        c.arg("--").args(extra);
    }
    let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| format!("cannot run cargo: {e}"))?;
    let mut program = None;
    for j in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).filter_map(|l| Json::parse(&l)) {
        if j.get("reason").str() == "compiler-artifact" && j.get("target").get("name").str() == p.name && !j.get("executable").str().is_empty() {
            program = Some(PathBuf::from(j.get("executable").str()));
        }
    }
    let fine = child.wait().is_ok_and(|s| s.success());
    program.filter(|_| fine).ok_or("it does not build. The messages above say why".into())
}

/// Every png whose name starts like the setting `icon` says.
fn icons(p: &Project) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let start = p.root.join(p.setting("icon").unwrap_or("assets/icon"));
    let name = start.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = vec![];
    for f in fs::read_dir(start.parent().unwrap_or(&p.root)).into_iter().flatten().flatten().map(|e| e.path()) {
        if !f.extension().is_some_and(|e| e == "png") || !f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&name)) {
            continue;
        }
        let data = fs::read(&f).map_err(|e| e.to_string())?;
        let size = |at: usize| data.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()));
        let (w, h) = (size(16), size(20));
        if !data.starts_with(b"\x89PNG") || w == 0 || w != h {
            return Err(format!("the icon {} has to be a square png", f.display()));
        }
        out.push((w, data));
    }
    out.sort_by_key(|i| i.0);
    Ok(out)
}

fn pack(system: System, arch: &str, a: &About, program: &[u8], dist: &Path) -> std::io::Result<PathBuf> {
    let fresh = |p: PathBuf| {
        if p.exists() {
            fs::remove_dir_all(&p)?;
        }
        fs::create_dir_all(&p).map(|_| p)
    };
    match system {
        System::Linux => {
            let name = format!("{}-{}-linux-{arch}", a.name, a.version);
            let dir = fresh(dist.join(&name))?;
            let put = |path: String, data: &[u8]| {
                let to = dir.join(path);
                fs::create_dir_all(to.parent().unwrap())?;
                fs::write(to, data)
            };
            put(format!("bin/{}", a.name), program)?;
            put(format!("share/applications/{}.desktop", a.id), desktop(a).as_bytes())?;
            for (s, png) in &a.icons {
                put(format!("share/icons/hicolor/{s}x{s}/apps/{}.png", a.id), png)?;
            }
            put("install.sh".into(), INSTALL.replace("@NAME@", &a.name).replace("@ID@", &a.id).as_bytes())?;
            #[cfg(unix)]
            for f in [format!("bin/{}", a.name), "install.sh".into()] {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(dir.join(f), fs::Permissions::from_mode(0o755))?;
            }
            let tar = dist.join(format!("{name}.tar.gz"));
            let done = Command::new("tar").arg("-C").arg(dist).arg("-czf").arg(&tar).arg(&name).status();
            Ok(if done.is_ok_and(|s| s.success()) { tar } else { dir })
        }
        System::Mac => {
            let app = fresh(dist.join(format!("{}.app", a.title)))?;
            let inside = app.join("Contents");
            fs::create_dir_all(inside.join("MacOS"))?;
            fs::create_dir_all(inside.join("Resources"))?;
            let to = inside.join("MacOS").join(&a.name);
            fs::write(&to, program)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&to, fs::Permissions::from_mode(0o755))?;
            }
            fs::write(inside.join("Info.plist"), plist(a))?;
            if !a.icons.is_empty() {
                fs::write(inside.join("Resources/icon.icns"), icns(&a.icons))?;
            }
            if cfg!(target_os = "macos") {
                // Without any signature it does not start on Apple's chips. For others to open it, it needs a real one.
                _ = Command::new("codesign").args(["--force", "-s", "-"]).arg(&app).status();
            }
            Ok(app)
        }
        System::Windows => {
            let exe = dist.join(format!("{}.exe", a.title));
            fs::write(&exe, program)?;
            Ok(exe)
        }
    }
}

fn desktop(a: &About) -> String {
    let categories: String = a.categories.split([',', ';']).map(str::trim).filter(|c| !c.is_empty()).map(|c| format!("{c};")).collect();
    let comment = if a.about.is_empty() { String::new() } else { format!("Comment={}\n", a.about.replace('\n', " ")) };
    let icon = if a.icons.is_empty() { String::new() } else { format!("Icon={}\n", a.id) };
    let names = if a.actions.is_empty() { String::new() } else { format!("Actions={}\n", a.actions.iter().map(|x| format!("{};", x[0])).collect::<String>()) };
    let actions: String = a.actions.iter().map(|[n, t, x]| format!("\n[Desktop Action {n}]\nName={t}\nExec={} {x}\n", a.name)).collect();
    format!("[Desktop Entry]\nType=Application\nName={}\n{comment}Exec={}\n{icon}Terminal=false\nCategories={categories}\nStartupWMClass={}\n{names}{actions}", a.title, a.name, a.id)
}

const INSTALL: &str = r#"#!/bin/sh
# Installs for this user, or into the folder given: ./install.sh [/usr/local]. With --remove it goes away again.
set -e
cd "$(dirname "$0")"
remove=; [ "$1" = --remove ] && { remove=1; shift; }
to=${1:-$HOME/.local}
if [ -n "$remove" ]; then
    find bin share -type f | while read -r f; do rm -f "$to/$f"; done
    echo "Removed from $to"
else
    find bin share -type f | while read -r f; do mkdir -p "$to/$(dirname "$f")"; cp "$f" "$to/$f.new"; mv "$to/$f.new" "$to/$f"; done
    # The full path, because not every desktop looks into ~/.local/bin.
    sed "s|^Exec=@NAME@|Exec=\"$to/bin/@NAME@\"|" share/applications/@ID@.desktop > "$to/share/applications/@ID@.desktop"
    echo "Installed: $to/bin/@NAME@"
fi
command -v update-desktop-database >/dev/null && update-desktop-database -q "$to/share/applications" || true
"#;

fn plist(a: &About) -> String {
    let x = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    // Identifiers are written like web addresses backwards.
    let id = if a.id.contains('.') { a.id.clone() } else { format!("app.{}", a.id) };
    let mut keys = vec![
        ("CFBundleName", x(&a.title)), ("CFBundleDisplayName", x(&a.title)), ("CFBundleExecutable", x(&a.name)), ("CFBundleIdentifier", x(&id.replace('_', "-"))),
        ("CFBundleVersion", a.version.clone()), ("CFBundleShortVersionString", a.version.clone()), ("CFBundlePackageType", "APPL".into()),
        ("LSMinimumSystemVersion", "14.0".into()),
    ];
    if !a.icons.is_empty() {
        keys.push(("CFBundleIconFile", "icon".into()));
    }
    let keys: String = keys.iter().map(|(k, v)| format!("    <key>{k}</key><string>{v}</string>\n")).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n{keys}    <key>NSHighResolutionCapable</key><true/>\n</dict>\n</plist>\n"
    )
}

/// Apple's icon file: a list of named pictures. The same size counts once as itself, once as half of it, sharp.
fn icns(icons: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = vec![];
    for (size, png) in icons {
        let names: &[&[u8; 4]] = match size {
            128 => &[b"ic07"],
            256 => &[b"ic08", b"ic13"],
            512 => &[b"ic09", b"ic14"],
            1024 => &[b"ic10"],
            _ => &[],
        };
        for n in names {
            body.extend(*n);
            body.extend((png.len() as u32 + 8).to_be_bytes());
            body.extend(png);
        }
    }
    let mut out = b"icns".to_vec();
    out.extend((body.len() as u32 + 8).to_be_bytes());
    out.extend(body);
    out
}

/// A compiled resource file with the icon in it, which Microsoft's and LLVM's linkers take as it is.
fn resources(icons: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let icons: Vec<_> = icons.iter().filter(|i| i.0 <= 256).collect();
    let mut out = vec![];
    let mut add = |kind: u16, name: u16, data: &[u8]| {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        for n in [0xFFFF, kind, 0xFFFF, name] {
            out.extend(n.to_le_bytes());
        }
        // Version, flags (pure, moveable), US English, version, characteristics.
        out.extend([0, 0, 0, 0, 0x30, 0x10, 0x09, 0x04, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    };
    add(0, 0, &[]);
    let mut group = vec![0, 0, 1, 0, icons.len() as u8, 0];
    for (i, (size, png)) in icons.iter().enumerate() {
        add(3, i as u16 + 1, png);
        // 256 is written as 0.
        group.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((png.len() as u32).to_le_bytes());
        group.extend((i as u16 + 1).to_le_bytes());
    }
    add(14, 1, &group);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        let png = |s: u32| (s, [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &s.to_be_bytes(), &s.to_be_bytes()].concat());
        About {
            name: "tea-time".into(), title: "Tea & time".into(), id: "tea-time".into(), about: "Brews".into(), version: "1.2.0".into(),
            categories: "Utility, Clock".into(), actions: vec![["pot".into(), "Another pot".into(), "--pot".into()]], icons: vec![png(256), png(512)],
        }
    }

    #[test]
    fn packages_for_every_system() {
        let dist = std::env::temp_dir().join(format!("hayai-pack-{}", std::process::id()));
        fs::create_dir_all(&dist).unwrap();
        let read = |p: &str| fs::read_to_string(dist.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        pack(System::Linux, "x86_64", &about(), b"program", &dist).unwrap();
        let d = read("tea-time-1.2.0-linux-x86_64/share/applications/tea-time.desktop");
        assert!(d.contains("Name=Tea & time\nComment=Brews\nExec=tea-time\nIcon=tea-time\n") && d.contains("Categories=Utility;Clock;\n") && d.ends_with("Actions=pot;\n\n[Desktop Action pot]\nName=Another pot\nExec=tea-time --pot\n"), "{d}");
        assert!(dist.join("tea-time-1.2.0-linux-x86_64/share/icons/hicolor/512x512/apps/tea-time.png").exists());
        let app = pack(System::Mac, "aarch64", &about(), b"program", &dist).unwrap();
        assert!(app.ends_with("Tea & time.app"));
        assert!(read("Tea & time.app/Contents/Info.plist").contains("<string>Tea &amp; time</string>"));
        let icns = fs::read(app.join("Contents/Resources/icon.icns")).unwrap();
        assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
        assert_eq!(fs::read(pack(System::Windows, "x86_64", &about(), b"program", &dist).unwrap()).unwrap(), b"program");
        fs::remove_dir_all(&dist).unwrap();
    }

    #[test]
    fn only_what_the_manifest_leaves_open() {
        assert_eq!(profile("[package]\nlto = 1\n[profile.release]\nlto = false\nstrip = true\n[profile.dev]\npanic = 1").join(" "), "profile.release.codegen-units=1 profile.release.panic=\"abort\"");
    }
}
