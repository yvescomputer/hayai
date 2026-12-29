//! The fast way from source to running code.
//!
//! cargo builds everything once, with this program as compiler wrapper: that way we learn the exact
//! command for the app itself. From then on only that one crate is compiled, by calling rustc
//! directly, as a small dynamic library. Hayai and what it needs sit in one shared library that both
//! the app and the program that hosts it use, so nothing big is ever linked again.

use crate::{json::Json, project::{Project, cargo}};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs, io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

/// An error as the window shows it.
#[derive(Default, Clone, Debug)]
pub struct Problem {
    pub text: String,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub source: String,
    pub label: String,
    pub help: String,
}

pub struct Paths {
    /// Everything `hayai dev` makes lives here.
    pub work: PathBuf,
    pub cargo: PathBuf,
}

impl Paths {
    pub fn new(p: &Project) -> Paths {
        let work = p.target.join("hayai").join(&p.name);
        Paths { cargo: p.target.join("hayai").join("cargo"), work }
    }
    pub fn shared(&self) -> PathBuf {
        self.work.join(lib_name("hayai_dev"))
    }
    /// Where the compiler puts the app. Always the same place: rustc starts from scratch when it changes.
    pub fn fresh(&self) -> PathBuf {
        self.work.join(lib_name("app"))
    }
    pub fn host(&self) -> PathBuf {
        self.work.join(format!("host{}", std::env::consts::EXE_SUFFIX))
    }
    /// The app's folder as the compiler sees it: links to the real one, except for the main file,
    /// which gets one more line.
    fn mirror(&self) -> PathBuf {
        self.work.join("src")
    }
}

fn lib_name(n: &str) -> String {
    format!("{}{n}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX)
}

// ---- Being the compiler wrapper ----

/// cargo calls us instead of rustc. The app's own command is written down and not run.
pub fn wrapped(work: &Path) -> ! {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    let after = |k: &str| text.iter().position(|a| *a == k).and_then(|i| text.get(i + 1).copied()).unwrap_or("");
    let target = std::env::var("HAYAI_WRAP_CRATE").unwrap_or_default();
    if after("--crate-name") == target && after("--crate-type") == "bin" && std::env::var_os("CARGO_PRIMARY_PACKAGE").is_some() {
        let save = |name: &str, list: Vec<String>| fs::write(work.join(name), list.join("\0"));
        let cwd = std::env::current_dir().unwrap_or_default();
        let env = std::env::vars().filter(|(k, _)| k.starts_with("CARGO") && k != "CARGO_MAKEFLAGS" || k == "OUT_DIR").map(|(k, v)| format!("{k}={v}"));
        let ok = save("app.args", text.iter().map(|s| s.to_string()).collect())
            .and_then(|_| save("app.env", std::iter::once(cwd.to_string_lossy().into_owned()).chain(env).collect()));
        // cargo wants to see a result.
        let extra = text.iter().find_map(|a| a.strip_prefix("extra-filename=")).unwrap_or("");
        let out = Path::new(after("--out-dir")).join(format!("{target}{extra}{}", std::env::consts::EXE_SUFFIX));
        let ok = ok.and_then(|_| fs::write(out, ""));
        if let Err(e) = &ok {
            eprintln!("hayai: cannot write to {}: {e}", work.display());
        }
        std::process::exit(ok.is_err() as i32)
    }
    let r = Command::new(&args[0]).args(&args[1..]).status();
    std::process::exit(r.ok().and_then(|s| s.code()).unwrap_or(1))
}

// ---- Everything but the app ----

/// Builds what the app needs, with cargo. The error list is empty if cargo itself failed.
pub fn everything(p: &Project, paths: &Paths) -> Result<(), Vec<Problem>> {
    let fail = |e: String| vec![Problem { text: e, ..Default::default() }];
    fs::create_dir_all(&paths.work).map_err(|e| fail(e.to_string()))?;
    let me = std::env::current_exe().map_err(|e| fail(e.to_string()))?;
    let mut c = cargo();
    c.args(["build", "--message-format=json-diagnostic-rendered-ansi"]).args(p.args())
        .args(["--features", if p.is_hayai() { "dev" } else { &p.dev_feature }]).arg("--target-dir").arg(&paths.cargo);
    // Libraries fast to run, all of it without debug information, which only costs time here.
    for o in ["debug=false", "panic=\"unwind\"", "package.\"*\".opt-level=3", "package.hayai-ui.opt-level=3", "package.\"*\".debug=false"] {
        c.arg("--config").arg(format!("profile.dev.{o}"));
    }
    c.env("RUSTC_WRAPPER", me).env("HAYAI_WRAP", &paths.work).env("HAYAI_WRAP_CRATE", p.name.replace('-', "_"));
    let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| fail(format!("cannot run cargo: {e}")))?;
    let mut problems = vec![];
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if let Some(j) = Json::parse(&line).filter(|j| j.get("reason").str() == "compiler-message") {
            // Warnings in Hayai itself are not for the app's author.
            if !p.is_hayai() && j.get("target").get("name").str() == "hayai" && j.get("message").get("level").str() == "warning" {
                continue;
            }
            report(j.get("message"), &p.workspace, None, &mut problems);
        }
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if !ok && problems.is_empty() {
        return Err(fail("cargo could not build the app. The terminal says why.".into()));
    }
    if ok { Ok(()) } else { Err(problems) }
}

/// What cargo would run for the app.
pub struct Recipe {
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// Where the compiler runs; paths in the program are relative to it.
    pub cwd: PathBuf,
    hayai: String,
}

impl Recipe {
    pub fn read(paths: &Paths) -> Result<Recipe, String> {
        let read = |n: &str| fs::read_to_string(paths.work.join(n)).map_err(|e| format!("{n}: {e}"));
        let args: Vec<String> = read("app.args")?.split('\0').map(str::to_owned).collect();
        let env = read("app.env")?;
        let mut env = env.split('\0');
        let cwd = PathBuf::from(env.next().unwrap_or(""));
        let env = env.filter_map(|e| e.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
        let hayai = args.iter().find_map(|a| a.strip_prefix("hayai=")).ok_or("the app does not use the crate hayai directly")?.to_string();
        Ok(Recipe { args, env, cwd, hayai })
    }
    fn deps(&self) -> &Path {
        Path::new(&self.hayai).parent().unwrap()
    }
    fn rustc(&self) -> Command {
        let mut c = Command::new(&self.args[0]);
        c.current_dir(&self.cwd).envs(self.env.iter().map(|e| (&e.0, &e.1)));
        c
    }

    /// Makes the shared library and the host program if Hayai changed. True if it did: the running
    /// program then has to start again.
    pub fn share(&self, paths: &Paths) -> Result<bool, String> {
        let stamp = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).map(|t| format!("{t:?}")).unwrap_or_default();
        let now = format!("{}\n{}\n{}", self.args[0], self.hayai, stamp(Path::new(&self.hayai)));
        let mark = paths.work.join("shared");
        if paths.host().exists() && fs::read_to_string(&mark).is_ok_and(|m| m == now) {
            return Ok(false);
        }
        let make = |code: &str, out: PathBuf, more: &[String]| -> Result<(), String> {
            let mut c = self.rustc();
            c.args(["-", "--edition=2024", "-Cprefer-dynamic", "-Copt-level=1"]).arg(format!("-Ldependency={}", self.deps().display()))
                .arg(format!("--extern=hayai={}", self.hayai)).args(more).arg("-o").arg(out);
            let mut child = c.stdin(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            _ = child.stdin.take().unwrap().write_all(code.as_bytes());
            child.wait().is_ok_and(|s| s.success()).then_some(()).ok_or_else(|| "could not link Hayai for live reload".into())
        };
        make("extern crate hayai;", paths.shared(), &["--crate-name=hayai_dev".into(), "--crate-type=dylib".into()])?;
        let std = Command::new(&self.args[0]).args(["--print", "target-libdir"]).output().map_err(|e| e.to_string())?;
        let rpath = |p: &str| format!("-Clink-arg=-Wl,-rpath,{p}");
        make("extern crate hayai_dev as _;\nfn main() { hayai::dev::host() }", paths.host(), &[
            "--crate-name=host".into(), format!("--extern=hayai_dev={}", paths.shared().display()),
            rpath(&paths.work.to_string_lossy()), rpath(String::from_utf8_lossy(&std.stdout).trim()),
        ])?;
        fs::write(mark, now).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Starts compiling the app as library number `n`.
    pub fn app(&self, p: &Project, paths: &Paths, n: u32) -> Result<Compiling, String> {
        let main = p.main.strip_prefix(&p.root).map_err(|_| "the main file is outside the package")?;
        mirror(&p.root, &paths.mirror(), main, &paths.work).map_err(|e| format!("{}: {e}", paths.mirror().display()))?;
        let mut c = self.rustc();
        let mut args = self.args[1..].iter();
        while let Some(a) = args.next() {
            match a.as_str() {
                "--crate-type" | "--out-dir" | "-o" => _ = args.next(),
                "-C" => {
                    let v = args.next().map_or("", |s| s.as_str());
                    if !["opt-level", "debuginfo", "strip", "incremental", "extra-filename", "panic"].iter().any(|k| v.starts_with(k)) {
                        c.args(["-C", v]);
                    }
                }
                a if a.starts_with("--emit") => {}
                a if a.ends_with(".rs") && !a.contains('=') && p.workspace.join(a) == p.main => _ = c.arg(paths.mirror().join(main)),
                a => _ = c.arg(a),
            }
        }
        let opt = std::env::var("HAYAI_OPT").unwrap_or("0".into());
        let root = p.root.strip_prefix(&self.cwd).unwrap_or(&p.root);
        c.args(["--crate-type=cdylib", "-Cprefer-dynamic", "-Cdebuginfo=0", "--cap-lints=warn"]).arg(format!("-Copt-level={opt}"))
            .arg(format!("--extern=hayai_dev={}", paths.shared().display()))
            .arg(format!("-Cincremental={}", paths.work.join("incremental").display()))
            .arg(format!("--remap-path-prefix={}/={}", paths.mirror().display(), if root == Path::new("") { String::new() } else { format!("{}/", root.display()) }))
            .arg(format!("--emit=link={},dep-info={}", paths.fresh().display(), paths.work.join("app.d").display()));
        let child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot run rustc: {e}"))?;
        let out = paths.work.join(lib_name(&format!("app-{n}")));
        Ok(Compiling { child, out, mirror: paths.mirror() })
    }
}

pub struct Compiling {
    pub child: Child,
    out: PathBuf,
    mirror: PathBuf,
}

impl Compiling {
    /// Waits for the result: the library, or what is wrong.
    pub fn finish(errors: impl Read, out: PathBuf, mirror: PathBuf, root: &Path) -> Result<PathBuf, Vec<Problem>> {
        let mut problems = vec![];
        let mut other = String::new();
        for line in BufReader::new(errors).lines().map_while(Result::ok) {
            match Json::parse(&line).filter(|j| j.get("message") != &Json::Null) {
                Some(j) => report(&j, root, Some(&mirror), &mut problems),
                None if line.starts_with('{') => {}
                None => other += &(line + "\n"),
            }
        }
        eprint!("{other}");
        if problems.is_empty() { Ok(out) } else { Err(problems) }
    }
    pub fn parts(self) -> (Child, PathBuf, PathBuf) {
        (self.child, self.out, self.mirror)
    }
}

/// The function we add to the app's main file.
const OURS: &str = "__hayai_main";

/// Keeps `to` looking like `from`, with the main file copied and given an entry for the host.
fn mirror(from: &Path, to: &Path, main: &Path, work: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    let mut parts = main.iter();
    let next = parts.next().unwrap();
    let rest = parts.as_path();
    let mut want = HashMap::new();
    for e in fs::read_dir(from)?.flatten() {
        // Not the folder all of this is in: that would go round in circles.
        if e.file_name() != next && !work.starts_with(e.path()) && e.file_name() != ".git" {
            want.insert(e.file_name(), e.path());
        }
    }
    for e in fs::read_dir(to)?.flatten() {
        let link = fs::read_link(e.path()).ok();
        if link.is_some() && link == want.get(&e.file_name()).cloned() {
            want.remove(&e.file_name());
        } else if link.is_some() {
            fs::remove_file(e.path())?;
        }
    }
    for (name, target) in want {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, to.join(name))?;
        #[cfg(windows)]
        if target.is_dir() { std::os::windows::fs::symlink_dir(&target, to.join(name))? } else { std::os::windows::fs::symlink_file(&target, to.join(name))? }
    }
    if rest != Path::new("") {
        return mirror(&from.join(next), &to.join(next), rest, work);
    }
    let code = fs::read_to_string(from.join(next))? + "\n#[unsafe(no_mangle)] pub fn __hayai_main() { _ = main(); } extern crate hayai_dev as _;\n";
    if fs::read_to_string(to.join(next)).ok().as_ref() != Some(&code) {
        fs::write(to.join(next), code)?;
    }
    Ok(())
}

/// Prints a message of the compiler and remembers it if it is an error.
fn report(j: &Json, root: &Path, mirror: Option<&Path>, out: &mut Vec<Problem>) {
    let level = j.get("level").str();
    let mut rendered = j.get("rendered").str().to_string();
    // Warnings about the line we added are none of the author's business. A bracket that is never closed is, and
    // the compiler only notices at the end of the file.
    if rendered.contains(OURS) || rendered.contains("hayai_dev") {
        if level != "error" {
            return;
        }
        rendered = rendered.lines().filter(|l| !l.contains(OURS)).flat_map(|l| [l, "\n"]).collect();
    }
    if j.get("message").str().starts_with("aborting due to") {
        return;
    }
    if !rendered.is_empty() {
        eprint!("{}", mirror.map_or(rendered.clone(), |m| rendered.replace(&format!("{}/", m.display()), "")));
    }
    if !level.starts_with("error") {
        return;
    }
    let mut p = Problem { text: j.get("message").str().into(), ..Default::default() };
    let spans = || j.get("spans").list().iter().filter(|s| !s.get("text").list().iter().any(|t| t.get("text").str().contains(OURS)));
    if let Some(s) = spans().find(|s| s.get("is_primary").is(true)).or(spans().next()) {
        // Inside a macro the place where the app uses it is what helps.
        let mut s = s;
        while s.get("expansion").get("span") != &Json::Null && Path::new(s.get("file_name").str()).is_absolute() {
            s = s.get("expansion").get("span");
        }
        let name = s.get("file_name").str();
        let real = root.join(name);
        p.file = match mirror.and_then(|m| Path::new(name).strip_prefix(m).ok()) {
            Some(rest) => rest.to_string_lossy().into_owned(),
            None => name.into(),
        };
        (p.line, p.col) = (s.get("line_start").num(), s.get("column_start").num());
        p.label = s.get("label").str().into();
        let (end, to) = (s.get("line_end").num(), s.get("column_end").num());
        let text = fs::read_to_string(real).unwrap_or_default();
        let from = p.line.saturating_sub(3);
        for (i, l) in text.lines().enumerate().skip(from).take(5) {
            if l.contains(OURS) {
                break;
            }
            let line = if i + 1 == p.line {
                let cut = |n: usize| l.char_indices().nth(n.saturating_sub(1)).map_or(l.len(), |c| c.0);
                let (a, b) = (cut(p.col), if end == p.line { cut(to) } else { l.len() });
                format!("{}\t{}\x01{}\x02{}\n", i + 1, &l[..a], &l[a..b.max(a)], &l[b.max(a)..])
            } else {
                format!("{}\t{l}\n", i + 1)
            };
            // The first tab is ours.
            let (n, code) = line.split_once('\t').unwrap();
            p.source += &format!("{n}\t{}", code.replace('\t', "    "));
        }
    }
    p.help = j.get("children").list().iter().filter(|c| c.get("level").str() == "help").map(|c| c.get("message").str()).next().unwrap_or("").into();
    out.push(p);
}

/// Files a crate was made of, from the list the compiler writes.
pub fn made_of(dep_info: &Path, cwd: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(dep_info).unwrap_or_default();
    let mut out = vec![];
    // One rule per file: "path:" with nothing behind it. Spaces are escaped.
    for l in text.lines().filter_map(|l| l.strip_suffix(':')) {
        if let Ok(p) = fs::canonicalize(cwd.join(l.replace("\\ ", " "))) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_open_bracket_is_shown_where_it_is() {
        // As rustc says it, shortened. The end of the file is in the line we added.
        let j = Json::parse(r#"{"message": "this file contains an unclosed delimiter", "level": "error", "children": [], "spans": [
            {"file_name": "src/main.rs", "line_start": 9, "line_end": 9, "column_start": 10, "column_end": 11, "is_primary": false, "text": [{"text": "fn a( {"}], "label": "unclosed delimiter", "expansion": null},
            {"file_name": "src/main.rs", "line_start": 12, "line_end": 12, "column_start": 5, "column_end": 5, "is_primary": true, "text": [{"text": "pub fn __hayai_main() {}"}], "label": null, "expansion": null}],
            "rendered": "error: this file contains an unclosed delimiter\n9 | fn a( {\n12 | pub fn __hayai_main() {}\n"}"#).unwrap();
        let mut out = vec![];
        report(&j, Path::new("/none"), None, &mut out);
        assert_eq!((out.len(), out[0].line, out[0].col, out[0].label.as_str()), (1, 9, 10, "unclosed delimiter"));
    }
}
