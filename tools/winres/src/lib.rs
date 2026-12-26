//! Icon, manifest and version details for a Windows program, from its `build.rs` and without Microsoft's tools:
//!
//! ```no_run
//! hayai_winres::Program::new().icon("assets/icon.png").embed();
//! ```
//!
//! Does nothing when the program is built for another system. The program itself should start with
//! `#![cfg_attr(windows, windows_subsystem = "windows")]`, or Windows opens a console next to it.

#[path = "../../../src/platform/windows/picture.rs"]
mod picture;

use std::path::{Path, PathBuf};

/// What Windows shows about a program. What is not set comes from its `Cargo.toml`.
#[derive(Clone, Debug, Default)]
pub struct Program {
    icon: Option<PathBuf>,
    name: String,
    description: String,
    company: String,
    copyright: String,
    version: String,
}

impl Program {
    pub fn new() -> Self {
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        let name = var("CARGO_PKG_NAME");
        let description = Some(var("CARGO_PKG_DESCRIPTION")).filter(|d| !d.is_empty()).unwrap_or(name.clone());
        Program { name, description, version: var("CARGO_PKG_VERSION"), ..Default::default() }
    }
    /// A square png, best 256 pixels or more, or a finished ico file.
    pub fn icon(mut self, p: impl Into<PathBuf>) -> Self {
        self.icon = Some(p.into());
        self
    }
    pub fn name(mut self, s: impl Into<String>) -> Self {
        self.name = s.into();
        self
    }
    /// What the task manager calls it.
    pub fn description(mut self, s: impl Into<String>) -> Self {
        self.description = s.into();
        self
    }
    pub fn company(mut self, s: impl Into<String>) -> Self {
        self.company = s.into();
        self
    }
    pub fn copyright(mut self, s: impl Into<String>) -> Self {
        self.copyright = s.into();
        self
    }

    /// Call it in `build.rs`. Ends the build with a message when the icon cannot be used.
    pub fn embed(self) {
        if let Some(i) = &self.icon {
            println!("cargo:rerun-if-changed={}", i.display());
        }
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        if var("CARGO_CFG_TARGET_OS") != "windows" {
            return;
        }
        let done = self.object(&var("CARGO_CFG_TARGET_ARCH")).and_then(|b| {
            let at = Path::new(&var("OUT_DIR")).join("windows-resources.o");
            std::fs::write(&at, b).map_err(|e| format!("{}: {e}", at.display())).map(|_| at)
        });
        match done {
            Ok(at) => println!("cargo:rustc-link-arg-bins={}", at.display()),
            Err(e) => {
                println!("cargo::error={e}");
                std::process::exit(1);
            }
        }
    }

    /// The object file that goes to the linker.
    pub fn object(&self, arch: &str) -> Result<Vec<u8>, String> {
        let mut all = vec![];
        if let Some(p) = &self.icon {
            let file = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let pictures = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ico")) { from_ico(&file) } else { from_png(&file) };
            let pictures = pictures.map_err(|e| format!("{}: {e}", p.display()))?;
            let mut group = le16(&[0, 1, pictures.len() as u16]);
            for (i, (size, b)) in pictures.into_iter().enumerate() {
                let id = i as u16 + 1;
                let s = if size >= 256 { 0 } else { size as u8 };
                group.extend([s, s, 0, 0, 1, 0, 32, 0]);
                group.extend((b.len() as u32).to_le_bytes());
                group.extend(id.to_le_bytes());
                all.push((ICON, id, b));
            }
            all.push((ICON_GROUP, 1, group));
        }
        all.push((VERSION, 1, self.version_info()));
        all.push((MANIFEST, 1, manifest(&self.name).into_bytes()));
        coff(arch, &all)
    }

    fn version_info(&self) -> Vec<u8> {
        let digits = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u16>().unwrap_or(0);
        let mut v = self.version.split('.').map(digits).chain([0; 4]);
        let v: [u16; 4] = std::array::from_fn(|_| v.next().unwrap());
        let (high, low) = ((v[0] as u32) << 16 | v[1] as u32, (v[2] as u32) << 16 | v[3] as u32);
        // Signature, version of this structure, file and product version, which flags count, flags, Windows, a program.
        let fixed: Vec<u8> = [0xFEEF_04BD, 0x1_0000, high, low, high, low, 0x3F, 0, 0x4_0004, 1, 0, 0, 0].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
        let text = |k: &str, t: &str| block(k, Value::Text(t), &[]);
        let strings = [
            ("CompanyName", &self.company), ("FileDescription", &self.description), ("FileVersion", &self.version), ("LegalCopyright", &self.copyright),
            ("ProductName", &self.name), ("ProductVersion", &self.version),
        ];
        let strings: Vec<_> = strings.iter().filter(|s| !s.1.is_empty()).map(|(k, t)| text(k, t)).collect();
        // 0409 04B0: US English, UTF-16.
        let table = block("040904B0", Value::None, &strings);
        let translation = block("Translation", Value::Bytes(&le16(&[0x409, 0x4B0])), &[]);
        block("VS_VERSION_INFO", Value::Bytes(&fixed), &[block("StringFileInfo", Value::None, &[table]), block("VarFileInfo", Value::None, &[translation])])
    }
}

const ICON: u16 = 3;
const ICON_GROUP: u16 = 14;
const VERSION: u16 = 16;
const MANIFEST: u16 = 24;

fn le16(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

enum Value<'a> {
    None,
    Text(&'a str),
    Bytes(&'a [u8]),
}

/// One node of the version details: lengths, a name, a value and more nodes, all on 4 byte boundaries.
fn block(key: &str, value: Value, inside: &[Vec<u8>]) -> Vec<u8> {
    let wide = |s: &str| le16(&s.encode_utf16().chain([0]).collect::<Vec<_>>());
    let (n, kind, value) = match value {
        Value::None => (0, 1, vec![]),
        Value::Text(t) => (t.encode_utf16().count() as u16 + 1, 1, wide(t)),
        Value::Bytes(b) => (b.len() as u16, 0, b.to_vec()),
    };
    let mut b = le16(&[0, n, kind]);
    b.extend(wide(key));
    for part in std::iter::once(&value).chain(inside) {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(part);
    }
    let len = (b.len() as u16).to_le_bytes();
    b[..2].copy_from_slice(&len);
    b
}

/// Tells Windows that the program knows this century: sharp on every monitor, UTF-8, long paths, today's controls
/// in dialogs.
fn manifest(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '-' }).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="{name}" version="1.0.0.0"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
  </windowsSettings></application>
</assembly>
"#
    )
}

type Pictures = Vec<(u32, Vec<u8>)>;

fn from_ico(b: &[u8]) -> Result<Pictures, String> {
    let bad = || "not an ico file".to_string();
    let word = |at: usize| b.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize).ok_or_else(bad);
    if b.get(..4) != Some(&[0, 0, 1, 0]) {
        return Err(bad());
    }
    let n = word(2)? >> 16;
    (0..n).map(|i| {
        let e = 6 + i * 16;
        let (size, len, at) = (*b.get(e).ok_or_else(bad)? as u32, word(e + 8)?, word(e + 12)?);
        let data = at.checked_add(len).and_then(|end| b.get(at..end)).ok_or_else(bad)?;
        Ok((if size == 0 { 256 } else { size }, data.to_vec()))
    }).collect()
}

fn from_png(file: &[u8]) -> Result<Pictures, String> {
    use png::ColorType::*;
    let text = |e: &dyn std::fmt::Display| format!("not a usable png: {e}");
    let mut d = png::Decoder::new(std::io::Cursor::new(file));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().map_err(|e| text(&e))?;
    let mut px = vec![0; r.output_buffer_size().ok_or("too large")?];
    let i = r.next_frame(&mut px).map_err(|e| text(&e))?;
    if i.width != i.height {
        return Err(format!("an icon has to be square, this is {} x {}", i.width, i.height));
    }
    let px: Vec<u8> = match i.color_type {
        Rgba => px,
        Rgb => px.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => px.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
    };
    // What Windows asks for at 100, 125, 150 and 200 %. The largest as png, as Windows itself does it.
    let mut all: Pictures = [16, 20, 24, 32, 40, 48, 64].map(|s| (s, picture::to_icon(s, &picture::shrink(i.width, &px, s)))).into();
    let mut big = vec![];
    let mut e = png::Encoder::new(&mut big, 256, 256);
    e.set_color(Rgba);
    e.write_header().and_then(|mut w| w.write_image_data(&picture::shrink(i.width, &px, 256))).map_err(|e| text(&e))?;
    all.push((256, big));
    Ok(all)
}

/// Resources (kind, number, bytes) as an object file, laid out the way Microsoft's cvtres does it: a tree of
/// kinds, numbers and languages in `.rsrc$01`, the bytes in `.rsrc$02`.
fn coff(arch: &str, all: &[(u16, u16, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let (machine, relative) = match arch {
        "x86_64" => (0x8664u16, 3u16),
        "aarch64" => (0xAA64, 2),
        "x86" => (0x14C, 7),
        a => return Err(format!("unknown processor {a}")),
    };
    let mut all: Vec<_> = all.iter().collect();
    all.sort_by_key(|r| (r.0, r.1));
    let mut kinds: Vec<u16> = all.iter().map(|r| r.0).collect();
    kinds.dedup();

    let table = |n: usize| [&[0u8; 12][..], &le16(&[0, n as u16])].concat();
    let entry = |id: u16, at: usize, more: bool| [(id as u32).to_le_bytes(), (at as u32 | (more as u32) << 31).to_le_bytes()].concat();
    // Kinds, then numbers, then languages, then where the bytes are.
    let numbers = 16 + kinds.len() * 8;
    let languages = numbers + kinds.len() * 16 + all.len() * 8;
    let places = languages + all.len() * 24;
    let mut tree = table(kinds.len());
    let mut at = numbers;
    for k in &kinds {
        tree.extend(entry(*k, at, true));
        at += 16 + all.iter().filter(|r| r.0 == *k).count() * 8;
    }
    let mut i = 0;
    for k in &kinds {
        let those: Vec<_> = all.iter().filter(|r| r.0 == *k).collect();
        tree.extend(table(those.len()));
        for r in those {
            tree.extend(entry(r.1, languages + i * 24, true));
            i += 1;
        }
    }
    for i in 0..all.len() {
        tree.extend(table(1));
        tree.extend(entry(0x409, places + i * 16, false));
    }
    let (mut data, mut moves) = (vec![], vec![]);
    for r in &all {
        // The linker adds where `.rsrc$02` ends up.
        moves.extend((tree.len() as u32).to_le_bytes());
        moves.extend(0u32.to_le_bytes());
        moves.extend(relative.to_le_bytes());
        for v in [data.len(), r.2.len(), 0, 0] {
            tree.extend((v as u32).to_le_bytes());
        }
        data.extend(&r.2);
        data.resize(data.len().next_multiple_of(8), 0);
    }

    let start = 20 + 2 * 40;
    let (moves_at, data_at) = (start + tree.len(), start + tree.len() + moves.len());
    let symbols_at = data_at + data.len();
    let mut out = le16(&[machine, 2]);
    out.extend([0u32, symbols_at as u32, 1].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(le16(&[0, 0]));
    for (name, len, at, moves_at, count) in [(b".rsrc$01", tree.len(), start, moves_at, all.len()), (b".rsrc$02", data.len(), data_at, 0, 0)] {
        out.extend(name);
        out.extend([0, 0, len as u32, at as u32, moves_at as u32, 0].iter().flat_map(|v| v.to_le_bytes()));
        out.extend(le16(&[count as u16, 0]));
        out.extend(0x4030_0040u32.to_le_bytes()); // to be read, on 4 byte boundaries
    }
    out.extend(tree);
    out.extend(moves);
    out.extend(data);
    // The only symbol: the start of the second section. After it, an empty table of names.
    out.extend(b".rsrc$02");
    out.extend(0u32.to_le_bytes());
    out.extend(le16(&[2, 0]));
    out.extend([3, 0]);
    out.extend(4u32.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_details_are_nested_and_aligned() {
        let p = Program { name: "Ä".into(), version: "1.2.3-beta".into(), ..Default::default() };
        let b = p.version_info();
        assert_eq!(b.len(), u16::from_le_bytes([b[0], b[1]]) as usize);
        assert_eq!(b[40..44], 0xFEEF_04BDu32.to_le_bytes());
        assert_eq!(b[48..56], [2, 0, 1, 0, 0, 0, 3, 0], "1.2.3.0");
        let has = |s: &str| {
            let w = le16(&s.encode_utf16().collect::<Vec<_>>());
            b.windows(w.len()).position(|x| x == w)
        };
        assert_eq!(has("ProductName").unwrap() % 4, 2, "after three numbers of two bytes each");
        assert!(has("1.2.3-beta").is_some() && has("CompanyName").is_none());
    }

    #[test]
    fn icons_come_from_png_and_ico() {
        let mut file = vec![];
        let mut e = png::Encoder::new(&mut file, 4, 4);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(&[200, 100, 0].repeat(16)).unwrap();
        let all = from_png(&file).unwrap();
        assert_eq!(all.iter().map(|p| p.0).collect::<Vec<_>>(), [16, 20, 24, 32, 40, 48, 64, 256]);
        assert_eq!(all[0].1[40..44], [0, 100, 200, 255]);
        let mut ico = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0, 3, 0, 0, 0, 22, 0, 0, 0];
        ico.extend([7, 8, 9]);
        assert_eq!(from_ico(&ico).unwrap(), [(256, vec![7, 8, 9])]);
        assert!(from_ico(&ico[..24]).is_err() && from_ico(&ico[..6]).is_err() && from_ico(b"").is_err() && from_png(b"no").is_err());
    }
}
