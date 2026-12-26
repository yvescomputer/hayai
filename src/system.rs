//! What the desktop around the app offers: its preferences, file dialogs and notifications.

use crate::{
    base::{Color, rgb},
    platform,
    reactive::{Signal, global},
    scene::WindowId,
    task::ticket,
};
use std::{cell::OnceCell, path::PathBuf, sync::Arc};

/// The colours of the desktop's theme, by name. On Omarchy these are `background`, `foreground`, `accent`,
/// `selection`, `muted`, `red`, `orange`, `yellow`, `green`, `cyan`, `blue`, `magenta`, `brown`, and variations such
/// as `dark_background`, `lighter_background`, `light_foreground` or `bright_red`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Theme {
    /// Whether it is a dark one.
    pub dark: bool,
    pub(crate) colors: Vec<(String, Color)>,
    /// What the shell's own `shell.toml` says, as `section.key`.
    pub(crate) settings: Vec<(String, String)>,
}
impl Theme {
    /// Reads a list of colours as Omarchy keeps them: lines of `name = "#rrggbb"`, and `mode = "dark"` or `"light"`. A
    /// `background` has to be among them.
    pub fn read(s: &str) -> Option<Theme> {
        let (mut colors, mut mode) = (vec![], None);
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            let (k, Some(v)) = (k.trim(), v.trim().strip_prefix('"').and_then(|v| v.split('"').next())) else { continue };
            match v.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(c) => colors.push((k.to_string(), rgb(c))),
                None if k == "mode" => mode = Some(v != "light"),
                None => {}
            }
        }
        let theme = Theme { dark: true, colors, settings: vec![] };
        let bright = |c: Color| c.f()[0] * 0.3 + c.f()[1] * 0.6 + c.f()[2] * 0.1;
        let dark = mode.unwrap_or(bright(theme.get("background")?) < 0.5);
        Some(Theme { dark, ..theme })
    }
    /// A colour by its name.
    pub fn get(&self, name: &str) -> Option<Color> {
        self.colors.iter().find(|c| c.0 == name).map(|c| c.1)
    }
    /// Adds what a `shell.toml` says about sizes and surfaces. What is added last wins.
    pub fn with_shell(mut self, s: &str) -> Theme {
        let mut section = "";
        for l in s.lines().map(str::trim) {
            if let Some(name) = l.strip_prefix('[').and_then(|l| l.split(']').next()) {
                section = name;
            } else if let Some((k, v)) = l.split_once('=').filter(|_| !l.starts_with('#')) {
                let v = v.trim();
                let v = match v.chars().next() {
                    Some(q @ ('"' | '\'')) => v[1..].split(q).next(),
                    _ => v.split('#').next(),
                };
                let (k, v) = (format!("{section}.{}", k.trim()), v.unwrap_or_default().trim().to_string());
                self.settings.retain(|s| s.0 != k);
                self.settings.push((k, v));
            }
        }
        self
    }
    /// A value of `shell.toml` by section and key, as in `font.base-size`. Values may name others.
    pub fn setting(&self, key: &str) -> Option<&str> {
        let get = |k: &str| self.settings.iter().find(|s| s.0 == k).map(|s| s.1.as_str());
        let mut v = get(key)?;
        for _ in 0..8 {
            match get(v) {
                Some(next) => v = next,
                None => break,
            }
        }
        Some(v).filter(|v| !v.is_empty())
    }
}

/// What a platform reports. Everything it does not know stays at the default.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Prefs {
    pub dark: bool,
    pub accent: Option<Color>,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub text_scale: f32,
    pub theme: Option<Arc<Theme>>,
    pub corners: Option<f32>,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs { dark: true, accent: None, high_contrast: false, reduced_motion: false, text_scale: 1.0, theme: None, corners: None }
    }
}

/// The user's preferences as signals: read them in a property and the app follows changes live.
#[derive(Clone, Copy)]
pub struct System {
    /// The user prefers dark windows.
    pub dark: Signal<bool>,
    /// The colour chosen for buttons and the like, if there is one.
    pub accent: Signal<Option<Color>>,
    /// The user needs things to stand out more.
    pub high_contrast: Signal<bool>,
    /// The user does not want things to fly around. Hayai's own animations follow this without being told.
    pub reduced_motion: Signal<bool>,
    /// How much larger than normal the user wants text.
    pub text_scale: Signal<f32>,
    /// The desktop's own colours, if it has such a thing.
    pub theme: Signal<Option<Arc<Theme>>>,
    /// How round the corners of windows are, where the desktop says so (Hyprland), in logical pixels.
    pub corners: Signal<Option<f32>>,
}

impl System {
    fn set(self, p: Prefs) {
        self.dark.set(p.dark);
        self.accent.set(p.accent);
        self.high_contrast.set(p.high_contrast);
        if self.reduced_motion.get() != p.reduced_motion {
            follow_motion(p.reduced_motion);
        }
        self.reduced_motion.set(p.reduced_motion);
        self.text_scale.set(p.text_scale);
        self.theme.set(p.theme);
        self.corners.set(p.corners);
    }
}

/// Movement is less by itself when the user asked for that, unless `HAYAI_REDUCED_MOTION` decides.
fn follow_motion(less: bool) {
    if std::env::var_os("HAYAI_REDUCED_MOTION").is_none() {
        crate::ui::set_reduced_motion(less);
    }
}

/// The desktop's preferences. The first call starts listening for them; what takes longer to find out
/// arrives a moment later. Call on the app thread.
pub fn system() -> System {
    thread_local!(static SYSTEM: OnceCell<System> = const { OnceCell::new() });
    SYSTEM.with(|s| {
        *s.get_or_init(|| {
            let p = platform::preferences(|p| crate::app::post(move || system().set(p)));
            if p.reduced_motion {
                follow_motion(true);
            }
            System {
                dark: global(p.dark), accent: global(p.accent), high_contrast: global(p.high_contrast), reduced_motion: global(p.reduced_motion),
                text_scale: global(p.text_scale), theme: global(p.theme), corners: global(p.corners),
            }
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileKind {
    Open,
    Folder,
    Save,
}

/// The desktop's dialog for choosing files. `FileDialog::open().filter("Images", &["png", "jpg"]).show(|files| ...)`
#[derive(Clone, Debug)]
#[must_use = "call `show` to open it"]
pub struct FileDialog {
    pub(crate) kind: FileKind,
    pub(crate) many: bool,
    pub(crate) title: String,
    pub(crate) name: String,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) filters: Vec<(String, Vec<String>)>,
    pub(crate) window: WindowId,
}
impl FileDialog {
    fn new(kind: FileKind) -> Self {
        FileDialog { kind, many: false, title: String::new(), name: String::new(), folder: None, filters: vec![], window: crate::app::this_window() }
    }
    /// Asks for a file to open.
    pub fn open() -> Self {
        Self::new(FileKind::Open)
    }
    /// Asks for a folder.
    pub fn folder() -> Self {
        Self::new(FileKind::Folder)
    }
    /// Asks where to save, suggesting a file name.
    pub fn save(name: impl Into<String>) -> Self {
        FileDialog { name: name.into(), ..Self::new(FileKind::Save) }
    }
    /// Allows choosing several.
    pub fn many(mut self) -> Self {
        self.many = true;
        self
    }
    /// What the dialog says at the top.
    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = t.into();
        self
    }
    /// The folder it starts in.
    pub fn start_in(mut self, p: impl Into<PathBuf>) -> Self {
        self.folder = Some(p.into());
        self
    }
    /// Shows only files with these endings. Several filters can be switched between.
    pub fn filter(mut self, name: impl Into<String>, endings: &[&str]) -> Self {
        self.filters.push((name.into(), endings.iter().map(|e| e.trim_start_matches('.').to_string()).collect()));
        self
    }
    /// Opens the dialog and returns at once. `done` gets what was chosen: nothing if the user changed their mind.
    pub fn show(self, done: impl FnOnce(Vec<PathBuf>) + 'static) {
        let t = ticket(done);
        platform::file_dialog(self, Box::new(move |files| t.send(files)));
    }
}

/// What was clicked in a notification.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clicked {
    /// The notification itself.
    Body,
    /// Which of the buttons, counted from 0.
    Button(usize),
}

/// A message shown by the desktop, outside of the app's windows.
#[derive(Clone, Debug, Default)]
#[must_use = "call `show` or `on_click` to show it"]
pub struct Notification {
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) buttons: Vec<String>,
    pub(crate) urgent: bool,
}
impl Notification {
    /// A headline and what it is about.
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Notification { title: title.into(), body: body.into(), ..Default::default() }
    }
    /// Adds a button. `on_click` hears which one was pressed.
    pub fn button(mut self, label: impl Into<String>) -> Self {
        self.buttons.push(label.into());
        self
    }
    /// Stays until the user has seen it.
    pub fn urgent(mut self) -> Self {
        self.urgent = true;
        self
    }
    /// Shows it, and that is all.
    pub fn show(self) {
        platform::notify(self, None);
    }
    /// Like `show`, and calls `f` if the user clicks on it.
    pub fn on_click(self, f: impl FnOnce(Clicked) + 'static) {
        let t = ticket(move |c: Option<Clicked>| if let Some(c) = c { f(c) });
        platform::notify(self, Some(Box::new(move |c| t.send(c))));
    }
}
