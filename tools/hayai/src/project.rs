//! What cargo knows about the app.

use crate::json::Json;
use std::{path::{Path, PathBuf}, process::{Command, Stdio}};

pub struct Project {
    pub package: String,
    pub dev_feature: String,
    pub version: String,
    pub about: String,
    /// Where the package's Cargo.toml is.
    pub root: PathBuf,
    /// Where cargo runs the compiler.
    pub workspace: PathBuf,
    pub target: PathBuf,
    /// The program: "bin" or "example", its name, and its first file.
    pub kind: String,
    pub name: String,
    pub main: PathBuf,
    /// `[package.metadata.hayai]`
    pub settings: Json,
}

#[derive(Default, Clone)]
pub struct Pick {
    pub package: Option<String>,
    pub bin: Option<String>,
    pub example: Option<String>,
}

pub fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
}

impl Project {
    pub fn find(pick: &Pick) -> Result<Project, String> {
        let out = cargo().args(["metadata", "--no-deps", "--format-version", "1"]).stderr(Stdio::inherit()).output()
            .map_err(|e| format!("cannot run cargo: {e}. Is Rust installed (https://rustup.rs)?"))?;
        if !out.status.success() {
            return Err("this folder has no Rust project. Make one with: hayai new <name>".into());
        }
        let meta = Json::parse(&String::from_utf8_lossy(&out.stdout)).ok_or("cannot read what cargo says")?;
        let here = std::env::current_dir().map_err(|e| e.to_string())?;
        let packages = meta.get("packages").list();
        let dir = |p: &Json| Path::new(p.get("manifest_path").str()).parent().unwrap_or(Path::new("")).to_path_buf();
        let want = pick.bin.as_ref().map(|n| ("bin", n)).or(pick.example.as_ref().map(|n| ("example", n)));
        let programs = |p: &Json| -> Vec<Json> {
            p.get("targets").list().iter().filter(|t| {
                let kind = t.get("kind").list().first().map_or("", |k| k.str());
                want.map_or(kind == "bin", |(k, n)| kind == k && t.get("name").str() == n)
            }).cloned().collect()
        };
        let p = match &pick.package {
            Some(n) => packages.iter().find(|p| p.get("name").str() == n).ok_or(format!("there is no package {n}"))?,
            // The package we are in, or else the only one with a program.
            None => packages.iter().filter(|p| here.starts_with(dir(p)) && (want.is_some() || !programs(p).is_empty())).max_by_key(|p| dir(p).as_os_str().len())
                .or_else(|| packages.iter().find(|p| !programs(p).is_empty())).ok_or("no package here has a program to run")?,
        };
        let all = programs(p);
        let default = p.get("default_run").str();
        let t = all.iter().find(|t| t.get("name").str() == default).or(all.first()).ok_or("this package has no such program. Pick one with --bin or --example")?;
        if all.len() > 1 && default.is_empty() {
            let names: Vec<_> = all.iter().map(|t| t.get("name").str()).collect();
            return Err(format!("which one? --bin {}", names.join(" or --bin ")));
        }
        let direct = p.get("dependencies").list().iter().any(|d| d.get("name").str() == "hayai-ui" && d.get("rename").str().is_empty());
        Ok(Project {
            dev_feature: if direct { "hayai-ui/dev" } else { "hayai/dev" }.into(),
            package: p.get("name").str().into(), version: p.get("version").str().into(), about: p.get("description").str().into(), root: dir(p),
            workspace: meta.get("workspace_root").str().into(), target: meta.get("target_directory").str().into(),
            kind: t.get("kind").list()[0].str().into(), name: t.get("name").str().into(), main: t.get("src_path").str().into(),
            settings: p.get("metadata").get("hayai").clone(),
        })
    }

    pub fn setting(&self, key: &str) -> Option<&str> {
        Some(self.settings.get(key).str()).filter(|s| !s.is_empty())
    }
    /// The name people see.
    pub fn title(&self) -> String {
        self.setting("name").map_or_else(|| crate::new::title(&self.name), str::to_owned)
    }
    /// What cargo needs to hear to build this program.
    pub fn args(&self) -> Vec<String> {
        vec!["-p".into(), self.package.clone(), format!("--{}", self.kind), self.name.clone()]
    }
    /// Hayai's own examples belong to the crate itself.
    pub fn is_hayai(&self) -> bool {
        self.package == "hayai-ui"
    }
}
