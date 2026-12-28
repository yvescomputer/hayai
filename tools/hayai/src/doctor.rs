//! `hayai doctor`: is everything there that Hayai needs, and if not, what helps.

use std::{ffi::{CStr, c_char, c_void}, process::Command};

#[derive(Default)]
struct Report {
    problems: u32,
}

impl Report {
    fn line(&self, color: u8, what: &str, text: &str) {
        use std::io::IsTerminal;
        let mark = if std::io::stdout().is_terminal() { format!("\x1b[1;{color}m{what:>9}\x1b[0m") } else { format!("{what:>9}") };
        println!("{mark}  {text}");
    }
    fn title(&self, t: &str) {
        println!("\n{t}");
    }
    fn ok(&self, text: impl AsRef<str>) {
        self.line(32, "ok", text.as_ref());
    }
    /// Works, but something is missing.
    fn note(&self, text: impl AsRef<str>, help: &str) {
        self.line(33, "note", text.as_ref());
        self.help(help);
    }
    fn problem(&mut self, text: impl AsRef<str>, help: &str) {
        self.problems += 1;
        self.line(31, "problem", text.as_ref());
        self.help(help);
    }
    fn help(&self, help: &str) {
        help.lines().for_each(|l| println!("           {l}"));
    }
}

/// What a program prints, if it is there and works.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn run() -> Result<(), String> {
    let mut r = Report::default();
    rust(&mut r);
    if cfg!(target_os = "linux") {
        desktop(&mut r);
    }
    if cfg!(target_os = "macos") {
        mac(&mut r);
    } else {
        graphics(&mut r);
    }
    if cfg!(target_os = "linux") {
        fonts(&r);
    }
    println!();
    match r.problems {
        0 => println!("Everything Hayai needs is there."),
        1 => return Err("1 problem, see above".into()),
        n => return Err(format!("{n} problems, see above")),
    }
    Ok(())
}

// ---- Compiler ----

/// The oldest Rust that builds Hayai.
const RUST: (u32, u32) = (1, 93);

fn rust(r: &mut Report) {
    r.title("Compiler");
    match output("rustc", &["-V"]) {
        None => r.problem("Rust is not installed", "Get it from https://rustup.rs"),
        Some(v) => {
            let n: Vec<u32> = v.split(' ').nth(1).unwrap_or("").split('.').filter_map(|p| p.parse().ok()).collect();
            if n.len() > 1 && (n[0], n[1]) < RUST {
                r.problem(&v, &format!("Hayai needs Rust {}.{} or newer: rustup update", RUST.0, RUST.1));
            } else {
                r.ok(&v);
            }
        }
    }
    if output("cargo", &["-V"]).is_none() {
        r.problem("cargo is missing", "It comes with Rust: https://rustup.rs");
    }
    if !cfg!(windows) {
        match output("cc", &["--version"]) {
            Some(v) => r.ok(format!("linker: {}", v.lines().next().unwrap_or("cc"))),
            None => r.problem("no C compiler, which Rust needs for linking", if cfg!(target_os = "macos") { "xcode-select --install" } else { "Install gcc or clang" }),
        }
    }
    if cfg!(target_os = "linux") {
        let install = "Debian, Ubuntu: sudo apt install pkg-config libwayland-dev\nFedora: sudo dnf install pkgconf wayland-devel\nArch: sudo pacman -S pkgconf wayland";
        match output("pkg-config", &["--modversion", "wayland-client"]) {
            Some(v) => r.ok(format!("libwayland {v}")),
            None => r.problem("libwayland or pkg-config cannot be found, which building needs", install),
        }
    }
}

fn mac(r: &mut Report) {
    r.title("System");
    let v = output("sw_vers", &["-productVersion"]).unwrap_or_default();
    if v.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m < 14) {
        r.problem(format!("macOS {v}"), "Hayai needs macOS 14 or newer");
    } else {
        r.ok(format!("macOS {v}, which brings Metal and all fonts"));
    }
}

// ---- Wayland ----

#[cfg(unix)]
fn desktop(r: &mut Report) {
    r.title("Desktop");
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let Some(name) = var("WAYLAND_DISPLAY").or_else(|| var("WAYLAND_SOCKET").map(|_| String::new())) else {
        if let Some(d) = var("DISPLAY") {
            return r.note(format!("X11, on display {d}"), "Apps need Hayai's feature \"x11\" here, which is on unless default features are off.");
        }
        return r.problem("no desktop", "Start apps from within a graphical session.");
    };
    let path = std::path::Path::new(&var("XDG_RUNTIME_DIR").unwrap_or_default()).join(&name);
    let found = match globals(&path) {
        Ok(f) => f,
        Err(e) => return r.problem(format!("the Wayland desktop at {} does not answer: {e}", path.display()), "Is WAYLAND_DISPLAY left over from an older session?"),
    };
    r.ok(format!("Wayland{}", var("XDG_CURRENT_DESKTOP").map_or(String::new(), |d| format!(", {d}"))));
    if !found.contains_key("xdg_wm_base") {
        r.problem("the desktop has no windows for apps (xdg_wm_base)", "It is too old or not meant for normal apps.");
    }
    for (name, without) in [
        ("wp_fractional_scale_manager_v1", "at scales such as 150% text is a little soft"), ("wp_viewporter", "at scales such as 150% text is a little soft"),
        ("wp_presentation", "frame times are guessed"), ("zwp_text_input_manager_v3", "input methods (Chinese, Japanese, ...) do not work"),
        ("wp_cursor_shape_manager_v1", "the pointer may look different than in other apps"), ("xdg_activation_v1", "apps cannot bring other windows to the front"),
    ] {
        if !found.contains_key(name) {
            r.note(format!("no {name}"), &format!("Without it {without}."));
        }
    }
    match output("busctl", &["--user", "--no-pager", "--no-legend", "list"]) {
        Some(l) if !l.contains("org.freedesktop.portal.Desktop") => {
            r.note("no desktop portal", "File dialogs and the dark mode setting need it. Install xdg-desktop-portal and the one for your desktop.")
        }
        Some(_) => r.ok("desktop portal, for file dialogs and settings"),
        None => {}
    }
}
#[cfg(not(unix))]
fn desktop(_: &mut Report) {}

/// Asks the compositor what it offers. The protocol is simple enough to do by hand.
#[cfg(unix)]
fn globals(path: &std::path::Path) -> std::io::Result<std::collections::HashMap<String, u32>> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(path)?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
    // The display is object 1: ask for the registry as object 2, and for a sign that everything was sent as object 3.
    let ask: Vec<u8> = [1u32, 12 << 16 | 1, 2, 1, 12 << 16, 3].iter().flat_map(|w| w.to_ne_bytes()).collect();
    s.write_all(&ask)?;
    let mut out = std::collections::HashMap::new();
    loop {
        let mut head = [0u8; 8];
        s.read_exact(&mut head)?;
        let word = |b: &[u8], i: usize| u32::from_ne_bytes(b[i..i + 4].try_into().unwrap());
        let (object, size) = (word(&head, 0), (word(&head, 4) >> 16) as usize);
        let mut body = vec![0; size.saturating_sub(8)];
        s.read_exact(&mut body)?;
        match object {
            2 if body.len() >= 12 => {
                let len = (word(&body, 4) as usize).clamp(1, body.len() - 11);
                out.insert(String::from_utf8_lossy(&body[8..8 + len - 1]).into_owned(), word(&body, body.len() - 4));
            }
            3 => return Ok(out),
            _ => {}
        }
    }
}

// ---- Vulkan ----

type Handle = *mut c_void;
#[repr(C)]
struct AppInfo(u32, *const c_void, *const c_char, u32, *const c_char, u32, u32);
#[repr(C)]
struct InstanceInfo(u32, *const c_void, u32, *const AppInfo, u32, *const *const c_char, u32, *const *const c_char);

struct Device {
    name: String,
    api: (u32, u32),
    driver: String,
    kind: u32,
    missing: Vec<&'static str>,
}

#[cfg(unix)]
unsafe fn library() -> Option<impl Fn(&CStr) -> Option<Handle>> {
    unsafe extern "C" {
        fn dlopen(path: *const c_char, flags: i32) -> Handle;
        fn dlsym(lib: Handle, name: *const c_char) -> Handle;
    }
    let lib = unsafe { dlopen(c"libvulkan.so.1".as_ptr(), 2) };
    (!lib.is_null()).then_some(move |n: &CStr| Some(unsafe { dlsym(lib, n.as_ptr()) }).filter(|f| !f.is_null()))
}
#[cfg(windows)]
unsafe fn library() -> Option<impl Fn(&CStr) -> Option<Handle>> {
    unsafe extern "system" {
        fn LoadLibraryA(path: *const c_char) -> Handle;
        fn GetProcAddress(lib: Handle, name: *const c_char) -> Handle;
    }
    let lib = unsafe { LoadLibraryA(c"vulkan-1.dll".as_ptr()) };
    (!lib.is_null()).then_some(move |n: &CStr| Some(unsafe { GetProcAddress(lib, n.as_ptr()) }).filter(|f| !f.is_null()))
}

/// The GPUs Vulkan sees. The error says what is wrong: no loader, or no driver.
fn devices() -> Result<Vec<Device>, &'static str> {
    // SAFETY: names, types and sizes are those of vulkan_core.h, which never change.
    unsafe {
        let get = library().ok_or("the Vulkan loader is not installed")?;
        macro_rules! load {
            ($n:literal, $($t:ty),* => $r:ty) => {
                std::mem::transmute::<Handle, unsafe extern "system" fn($($t),*) -> $r>(get($n).ok_or("the Vulkan loader is broken")?)
            };
        }
        let create = load!(c"vkCreateInstance", *const InstanceInfo, *const c_void, *mut Handle => i32);
        let list = load!(c"vkEnumeratePhysicalDevices", Handle, *mut u32, *mut Handle => i32);
        let properties = load!(c"vkGetPhysicalDeviceProperties", Handle, *mut [u32; 256] => ());
        let features = load!(c"vkGetPhysicalDeviceFeatures", Handle, *mut [u32; 64] => ());
        let extensions = load!(c"vkEnumerateDeviceExtensionProperties", Handle, *const c_char, *mut u32, *mut [u8; 260] => i32);
        let destroy = load!(c"vkDestroyInstance", Handle, *const c_void => ());

        let app = AppInfo(0, std::ptr::null(), c"hayai doctor".as_ptr(), 0, std::ptr::null(), 0, 1 << 22 | 3 << 12);
        let info = InstanceInfo(1, std::ptr::null(), 0, &app, 0, std::ptr::null(), 0, std::ptr::null());
        let mut instance = std::ptr::null_mut();
        if create(&info, std::ptr::null(), &mut instance) != 0 {
            return Err("there is no working Vulkan driver");
        }
        let mut n = 0;
        list(instance, &mut n, std::ptr::null_mut());
        let mut all = vec![std::ptr::null_mut(); n as usize];
        list(instance, &mut n, all.as_mut_ptr());
        let out = all.into_iter().take(n as usize).map(|d| {
            let (mut p, mut f) = ([0u32; 256], [0u32; 64]);
            properties(d, &mut p);
            features(d, &mut f);
            let mut n = 0;
            extensions(d, std::ptr::null(), &mut n, std::ptr::null_mut());
            let mut e = vec![[0u8; 260]; n as usize];
            extensions(d, std::ptr::null(), &mut n, e.as_mut_ptr());
            let name: Vec<u8> = p[5..69].iter().flat_map(|w| w.to_ne_bytes()).take_while(|b| *b != 0).collect();
            let v = p[1];
            let driver = if p[2] == 0x10DE { format!("{}.{}.{:02}", v >> 22, v >> 14 & 0xFF, v >> 6 & 0xFF) } else { format!("{}.{}.{}", v >> 22 & 0x7F, v >> 12 & 0x3FF, v & 0xFFF) };
            let mut missing = vec![];
            if (p[0] >> 22 & 0x7F, p[0] >> 12 & 0x3FF) < (1, 3) {
                missing.push("Vulkan 1.3");
            }
            // Places in VkPhysicalDeviceFeatures.
            missing.extend([(7, "dual source blending"), (40, "64 bit integers in shaders")].iter().filter(|(i, _)| f[*i] == 0).map(|(_, n)| *n));
            if !e.iter().any(|e| e.starts_with(b"VK_KHR_swapchain\0")) {
                missing.push("drawing into windows");
            }
            Device { name: String::from_utf8_lossy(&name).into(), api: (p[0] >> 22 & 0x7F, p[0] >> 12 & 0x3FF), driver, kind: p[4], missing }
        }).collect();
        destroy(instance, std::ptr::null());
        Ok(out)
    }
}

fn graphics(r: &mut Report) {
    r.title("Graphics");
    let fallback = "Until then Hayai draws with the CPU, which works but is slower.";
    match devices() {
        Err(e) => r.problem(e, &format!("{}\n{fallback}", driver_help())),
        Ok(d) if d.is_empty() => r.problem("Vulkan finds no GPU", &format!("{}\n{fallback}", driver_help())),
        Ok(all) => {
            let real = all.iter().any(|d| d.kind != 4 && d.missing.is_empty());
            for d in &all {
                let text = format!("{}, Vulkan {}.{}, driver {}", d.name, d.api.0, d.api.1, d.driver);
                match (d.missing.is_empty(), d.kind) {
                    (true, 4) if !real => r.problem(format!("{text}: this is the CPU, not a GPU"), &driver_help()),
                    (true, 4) => r.ok(format!("{text} (this is the CPU, for emergencies)")),
                    (true, _) => r.ok(text),
                    (false, _) if real => r.note(format!("{text} is not used"), &format!("It lacks {}.", d.missing.join(", "))),
                    (false, _) => r.problem(format!("{text} lacks {}", d.missing.join(", ")), &format!("A newer driver may have it.\n{fallback}")),
                }
            }
        }
    }
}

fn driver_help() -> String {
    if cfg!(windows) {
        return "Install the current driver from the maker of the GPU: NVIDIA, AMD or Intel.".into();
    }
    let vendors: Vec<String> = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("device/vendor")).ok()).map(|v| v.trim().to_string()).collect();
    let system = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let like = |n: &str| system.lines().any(|l| (l.starts_with("ID=") || l.starts_with("ID_LIKE=")) && l.contains(n));
    let has = |v: &str| vendors.iter().any(|x| x == v);
    let mut out = vec![];
    if has("0x10de") {
        let p = if like("arch") { "nvidia-utils" } else if like("fedora") { "akmod-nvidia" } else { "the NVIDIA driver" };
        out.push(format!("NVIDIA GPU: install {p}. After an update of the driver, restart the computer."));
    }
    let mesa = |own: &str| if like("arch") { own.to_string() } else { "mesa-vulkan-drivers".into() };
    if has("0x1002") {
        out.push(format!("AMD GPU: install {}", mesa("vulkan-radeon")));
    }
    if has("0x8086") {
        out.push(format!("Intel GPU: install {}", mesa("vulkan-intel")));
    }
    if out.is_empty() {
        return "The system shows no GPU. In a virtual machine, turn on 3D acceleration.".into();
    }
    out.push(format!("The loader is in {}.", if like("arch") || like("fedora") { "vulkan-icd-loader or vulkan-loader" } else { "libvulkan1" }));
    out.join("\n")
}

// ---- Fonts ----

fn fonts(r: &Report) {
    r.title("Fonts");
    r.ok("Inter comes with Hayai");
    if output("fc-match", &["sans"]).is_none() {
        return r.note("fontconfig does not answer", "Other fonts, emoji and other scripts cannot be found. Install fontconfig.");
    }
    for (what, want, help) in [
        ("monospace", ":spacing=100", "Install one, such as JetBrains Mono."), ("emoji", ":charset=1f600", "Install Noto Color Emoji."),
        ("Chinese, Japanese, Korean", ":lang=ja", "Install Noto Sans CJK, or these characters show up as boxes."), ("Arabic", ":lang=ar", "Install Noto Sans Arabic, or these characters show up as boxes."),
    ] {
        match output("fc-list", &[want, "family"]).filter(|l| !l.is_empty()) {
            Some(l) => {
                let mut names: Vec<&str> = l.lines().map(|l| l.split(',').next().unwrap_or(l)).collect();
                names.sort();
                names.dedup();
                let more = if names.len() > 2 { format!(" and {} more", names.len() - 2) } else { String::new() };
                r.ok(format!("{what}: {}{more}", names[..names.len().min(2)].join(", ")));
            }
            None => r.note(format!("no font for {what}"), help),
        }
    }
}
