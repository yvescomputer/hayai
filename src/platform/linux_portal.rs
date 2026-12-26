//! File dialogs, links and notifications, through the desktop's services on D-Bus. All of it waits on helper threads.

use super::{Chosen, OnClick, linux_dbus::{Bus, V, session}};
use crate::{
    app::{APP, request},
    scene::Request,
    system::{Clicked, FileDialog, FileKind, Notification},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicU32, Ordering::Relaxed}, mpsc::channel},
    time::Duration,
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";

fn helper(f: impl FnOnce() + Send + 'static) {
    _ = std::thread::Builder::new().name("desktop".into()).stack_size(256 << 10).spawn(f);
}

pub(crate) fn file_dialog(d: FileDialog, done: Chosen) {
    let (tx, rx) = channel();
    request(Request::Export(d.window, tx));
    helper(move || {
        // Without the window's name the dialog still works, it just does not stay with the window.
        let parent = rx.recv_timeout(Duration::from_secs(1)).map(|h| format!("wayland:{h}")).unwrap_or_default();
        done(choose(&d, &parent).unwrap_or_else(|e| {
            eprintln!("hayai: file dialog: {e}");
            vec![]
        }))
    });
}

fn choose(d: &FileDialog, parent: &str) -> Result<Vec<PathBuf>, String> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let bus = session()?;
    let token = format!("hayai{}", COUNT.fetch_add(1, Relaxed));
    // The answer comes as a signal from an object whose name is known in advance.
    let path = format!("{DESKTOP}/request/{}/{token}", bus.name.trim_start_matches(':').replace('.', "_"));
    let (tx, rx) = channel();
    let p = path.clone();
    let rule = format!("interface='org.freedesktop.portal.Request',path='{path}'");
    bus.listen(&rule, move |m| {
        let ours = m.path == p && m.member == "Response";
        if ours {
            _ = tx.send(m.body.clone());
        }
        !ours
    })?;
    let mut options = vec![("handle_token", token.as_str().into()), ("modal", V::Bool(true))];
    if let Some(f) = &d.folder {
        options.push(("current_folder", V::Array("y".into(), f.as_os_str().as_encoded_bytes().iter().chain(&[0]).map(|b| V::Byte(*b)).collect())));
    }
    if !d.filters.is_empty() {
        let pattern = |e: &String| V::Struct(vec![V::U32(0), glob(e).as_str().into()]);
        let filter = |(name, ends): &(String, Vec<String>)| V::Struct(vec![name.as_str().into(), V::Array("(us)".into(), ends.iter().map(pattern).collect())]);
        options.push(("filters", V::Array("(sa(us))".into(), d.filters.iter().map(filter).collect())));
    }
    let (method, title) = match d.kind {
        FileKind::Save => {
            options.push(("current_name", d.name.as_str().into()));
            ("SaveFile", "Save file")
        }
        kind => {
            options.push(("multiple", V::Bool(d.many)));
            options.push(("directory", V::Bool(kind == FileKind::Folder)));
            ("OpenFile", if kind == FileKind::Folder { "Choose folder" } else { "Open file" })
        }
    };
    let title = if d.title.is_empty() { title } else { &d.title };
    let options = V::Array("{sv}".into(), options.into_iter().map(|(k, v)| V::Entry(Box::new((k.into(), V::Var(Box::new(v)))))).collect());
    let asked = bus.call(PORTAL, DESKTOP, "org.freedesktop.portal.FileChooser", method, vec![parent.into(), title.into(), options]);
    // However long it takes. Fails when the bus goes away.
    let answer = asked.and_then(|_| rx.recv().map_err(|_| "the desktop's services are gone".to_string()));
    bus.unlisten(&rule);
    let answer = answer?;
    let files = answer.get(1).and_then(|r| r.get("uris")).map_or(&[][..], V::items);
    Ok(files.iter().filter_map(|u| path_from_uri(u.str()?)).collect())
}

/// The portal matches capitals, people do not.
fn glob(ending: &str) -> String {
    let any = |c: char| if c.is_ascii_alphabetic() { format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()) } else { c.to_string() };
    format!("*.{}", ending.chars().map(any).collect::<String>())
}

/// `token` lets the browser come to the front.
pub(crate) fn open_url(url: String, token: Option<String>) {
    helper(move || {
        let portal = || {
            let mut options = vec![];
            if let Some(t) = &token {
                options.push(V::Entry(Box::new(("activation_token".into(), V::Var(Box::new(t.as_str().into()))))));
            }
            let body = vec!["".into(), url.as_str().into(), V::Array("{sv}".into(), options)];
            session()?.call(PORTAL, DESKTOP, "org.freedesktop.portal.OpenURI", "OpenURI", body)
        };
        // The portal does not take plain files this way.
        if url.starts_with("file:") || url.starts_with('/') || portal().is_err() {
            let mut c = std::process::Command::new("xdg-open");
            if let Some(t) = &token {
                c.env("XDG_ACTIVATION_TOKEN", t);
            }
            match c.arg(&url).status() {
                Ok(s) if s.success() => {}
                _ => eprintln!("hayai: could not open {url}"),
            }
        }
    });
}

// ---- Notifications ----

const NOTES: &str = "org.freedesktop.Notifications";
static CLICKS: Mutex<Clicks> = Mutex::new(Clicks { wanted: vec![], early: VecDeque::new() });
struct Clicks {
    wanted: Vec<(u32, OnClick)>,
    /// What happened to notifications nobody has asked about: other apps' ones, or ours before their number arrived here.
    early: VecDeque<(u32, Option<Clicked>)>,
}
impl Clicks {
    fn want(&mut self, id: u32, f: OnClick) {
        match self.early.iter().position(|e| e.0 == id) {
            Some(i) => f(self.early.remove(i).unwrap().1),
            None => self.wanted.push((id, f)),
        }
    }
    fn happened(&mut self, id: u32, what: Option<Clicked>) {
        if let Some(i) = self.wanted.iter().position(|c| c.0 == id) {
            return self.wanted.swap_remove(i).1(what);
        }
        // Only the first counts: a click also closes it.
        if !self.early.iter().any(|e| e.0 == id) {
            self.early.push_back((id, what));
            if self.early.len() > 16 {
                self.early.pop_front();
            }
        }
    }
}
/// Proof from the desktop that the user clicked on a notification, needed to come to the front.
pub(crate) static TOKEN: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn notify(n: Notification, on_click: Option<OnClick>) {
    helper(move || {
        if let Err((e, f)) = show(n, on_click) {
            eprintln!("hayai: notification: {e}");
            if let Some(f) = f {
                f(None);
            }
        }
    });
}

pub(crate) fn last_words(title: &str, text: &str) {
    let (tx, rx) = channel();
    let n = Notification::new(title, text).urgent();
    helper(move || {
        _ = show(n, None);
        _ = tx.send(());
    });
    _ = rx.recv_timeout(Duration::from_secs(2));
}

fn show(n: Notification, on_click: Option<OnClick>) -> Result<(), (String, Option<OnClick>)> {
    let send = || -> Result<u32, String> {
        let bus = session()?;
        if on_click.is_some() {
            follow_clicks(&bus)?;
        }
        // Some desktops read the text as markup, and then it must not contain any by accident.
        let mut body = n.body.clone();
        if body.contains(['<', '>', '&']) {
            let can = bus.call(NOTES, "/org/freedesktop/Notifications", NOTES, "GetCapabilities", vec![])?;
            if can.first().is_some_and(|c| c.items().iter().any(|c| c.str() == Some("body-markup"))) {
                body = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            }
        }
        let mut actions = vec![];
        if on_click.is_some() {
            actions = vec!["default".to_string(), "Open".to_string()];
            for (i, b) in n.buttons.iter().enumerate() {
                actions.extend([i.to_string(), b.clone()]);
            }
        }
        let (name, id) = APP.get().cloned().unwrap_or_default();
        let hints = V::options([("urgency", V::Byte(1 + n.urgent as u8)), ("desktop-entry", id.as_str().into())]);
        let args = vec![
            name.as_str().into(), V::U32(0), id.as_str().into(), n.title.as_str().into(), body.as_str().into(),
            V::strings(actions.iter().map(|a| a.as_str())), hints, V::I32(if n.urgent { 0 } else { -1 }),
        ];
        let r = bus.call(NOTES, "/org/freedesktop/Notifications", NOTES, "Notify", args)?;
        r.first().and_then(V::num).map(|n| n as u32).ok_or("no number".into())
    };
    match send() {
        Ok(id) => {
            if let Some(f) = on_click {
                CLICKS.lock().unwrap().want(id, f);
            }
            Ok(())
        }
        Err(e) => Err((e, on_click)),
    }
}

fn follow_clicks(bus: &Arc<Bus>) -> Result<(), String> {
    static BUS: Mutex<String> = Mutex::new(String::new());
    let mut known = BUS.lock().unwrap();
    if *known == bus.name {
        return Ok(());
    }
    bus.listen(&format!("interface='{NOTES}'"), |m| {
        if m.interface != NOTES {
            return true;
        }
        let (Some(id), v) = (m.body.first().and_then(V::num), m.body.get(1)) else { return true };
        let clicked = match m.member.as_str() {
            "ActivationToken" => {
                *TOKEN.lock().unwrap() = v.and_then(V::str).map(Into::into);
                return true;
            }
            "ActionInvoked" => Some(v.and_then(V::str).and_then(|a| a.parse().ok()).map_or(Clicked::Body, Clicked::Button)),
            "NotificationClosed" => None,
            _ => return true,
        };
        CLICKS.lock().unwrap().happened(id as u32, clicked);
        true
    })?;
    *known = bus.name.clone();
    Ok(())
}

// ---- file:// ----

pub(crate) fn path_from_uri(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = uri.trim().strip_prefix("file://")?;
    // Between the slashes there may be the name of this computer.
    let mut b = rest[rest.find('/')?..].bytes();
    let mut out = vec![];
    while let Some(c) = b.next() {
        out.push(if c == b'%' { (hex(b.next()?)? << 4) | hex(b.next()?)? } else { c });
    }
    Some(std::ffi::OsString::from_vec(out).into())
}
fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|v| v as u8)
}
pub(crate) fn uri_from_path(p: &Path) -> String {
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) { s.push(b as char) } else { s += &format!("%{b:02X}") }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_and_uris() {
        let p = Path::new("/tmp/a b/ü%20#.txt");
        assert_eq!(uri_from_path(p), "file:///tmp/a%20b/%C3%BC%2520%23.txt");
        assert_eq!(path_from_uri(&uri_from_path(p)).as_deref(), Some(p));
        assert_eq!(path_from_uri("file://host/x\r").as_deref(), Some(Path::new("/x")));
        assert_eq!(path_from_uri("https://x/y"), None);
        assert_eq!(path_from_uri("file:///bad%2"), None);
    }
    #[test]
    fn a_click_may_be_faster_than_the_number() {
        let (tx, rx) = channel();
        let f = |n| -> OnClick { let tx = tx.clone(); Box::new(move |c| tx.send((n, c)).unwrap()) };
        let mut c = Clicks { wanted: vec![], early: VecDeque::new() };
        c.happened(7, Some(Clicked::Button(1)));
        c.happened(7, None);
        c.want(8, f(8));
        c.want(7, f(7));
        c.happened(8, None);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [(7, Some(Clicked::Button(1))), (8, None)]);
        (100..1000).for_each(|n| c.happened(n, None));
        assert_eq!((c.early.len(), c.wanted.len()), (16, 0));
    }
    #[test]
    fn endings_match_any_case() {
        assert_eq!(glob("7z"), "*.7[zZ]");
    }
}
