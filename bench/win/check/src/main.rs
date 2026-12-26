//! Drives a Hayai window with real Windows input and checks what the app sees. Run it in the private desktop:
//! bench/win/check.sh. Prints one line per check and exits with the number of failures.
#![cfg(windows)]

use hayai::*;
use std::{
    sync::{Mutex, atomic::{AtomicI32, Ordering::SeqCst}},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::{FindResourceW, GetModuleHandleW}, Memory::*, Ole::*, Registry::*},
        UI::{HiDpi::*, Input::Ime::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

static LOG: Mutex<Vec<String>> = Mutex::new(vec![]);
static FAILED: AtomicI32 = AtomicI32::new(0);

fn log(s: impl Into<String>) {
    LOG.lock().unwrap().push(s.into());
}
fn take() -> Vec<String> {
    std::mem::take(&mut LOG.lock().unwrap())
}
/// Waits until `f` holds, at most 5 s.
fn until(f: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) {
        if f() {
            return true;
        }
        sleep(Duration::from_millis(5));
    }
    f()
}
fn logged(s: &str) -> bool {
    until(|| LOG.lock().unwrap().iter().any(|l| l == s))
}
fn check(what: &str, ok: bool) {
    println!("{} {what}", if ok { "ok    " } else { "FAILED" });
    if !ok {
        FAILED.fetch_add(1, SeqCst);
        println!("       log: {:?}", LOG.lock().unwrap());
    }
}

// ---- Input as a user makes it ----

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
    let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &i, size_of::<INPUT>() as i32) };
}
fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) {
    let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &i, size_of::<INPUT>() as i32) };
}
fn tap(keys: &[u16]) {
    let scan = |k: u16| unsafe { MapVirtualKeyW(k as u32, MAPVK_VK_TO_VSC) as u16 };
    keys.iter().for_each(|k| key(*k, scan(*k), 0));
    sleep(Duration::from_millis(20));
    keys.iter().rev().for_each(|k| key(*k, scan(*k), KEYEVENTF_KEYUP));
    sleep(Duration::from_millis(20));
}

#[derive(Clone, Copy)]
struct Target(HWND);
unsafe impl Send for Target {}
impl Target {
    fn find(title: &str) -> Option<Target> {
        let t: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let h = unsafe { FindWindowW(w!("Hayai"), t.as_ptr()) };
        (!h.is_null() && unsafe { IsWindowVisible(h) } != 0).then_some(Target(h))
    }
    fn scale(self) -> f32 {
        unsafe { GetDpiForWindow(self.0) as f32 / 96.0 }
    }
    fn screen(self, x: f32, y: f32) -> POINT {
        let mut p = POINT { x: (x * self.scale()) as i32, y: (y * self.scale()) as i32 };
        unsafe { ClientToScreen(self.0, &mut p) };
        p
    }
    fn go(self, x: f32, y: f32) {
        let p = self.screen(x, y);
        unsafe { SetCursorPos(p.x, p.y) };
        sleep(Duration::from_millis(30));
    }
    fn click(self, x: f32, y: f32) {
        self.go(x, y);
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        sleep(Duration::from_millis(30));
        mouse(MOUSEEVENTF_LEFTUP, 0);
        sleep(Duration::from_millis(60));
    }
    fn hit(self, x: f32, y: f32) -> u32 {
        let p = self.screen(x, y);
        unsafe { SendMessageW(self.0, WM_NCHITTEST, 0, (p.y as isize) << 16 | (p.x as isize & 0xFFFF)) as u32 }
    }
    fn client(self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.0, &mut r) };
        (r.right, r.bottom)
    }
    fn rect(self) -> [i32; 4] {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.0, &mut r) };
        [r.left, r.top, r.right, r.bottom]
    }
    /// Colour of a pixel on the real screen.
    fn pixel(self, x: f32, y: f32) -> u32 {
        let p = self.screen(x, y);
        unsafe {
            let dc = GetDC(std::ptr::null_mut());
            let c = GetPixel(dc, p.x, p.y);
            ReleaseDC(std::ptr::null_mut(), dc);
            c & 0xFFFFFF
        }
    }
}

// ---- The app ----

const W: f32 = 900.0;
const BAR: f32 = 40.0;

fn app() -> El {
    let glyph = |s: &'static str, z: Zone| {
        let b = row();
        let over = b.hovered();
        effect(move || if over.get() { log(format!("over {z:?}")) });
        b.size(46.0, BAR).center().hover_bg(rgb(0xFFFFFF).a(0.1)).title_zone(z).child(text(s).font(12.0, 500.0))
    };
    let bar = row().h(BAR).align(Align::Center).title_zone(Zone::Drag).bg(rgb(0x202020)).children([
        text("  Check").font(13.0, 500.0), col().w(40.0), row().size(120.0, 28.0).radius(6.0).bg(rgb(0x3A3A3A)).on_click(|| log("search")),
        col().grow(), glyph("-", Zone::Minimize), glyph("[]", Zone::Maximize), glyph("x", Zone::Close),
    ]);
    let count = signal(0);
    let open = row().size(140.0, 36.0).center().radius(8.0).bg(rgb(0x3E7BFA)).child(text("Menu"));
    open.on_click(move || {
        let b = open.bounds();
        let opts = WindowOptions {
            title: "popup".into(), width: 200, height: 120, background: rgb(0x2C2C2C),
            kind: WindowKind::Popup { parent: WindowId(0), anchor: [b.x, b.y, b.w, b.h] }, place: Place { gap: 4.0, ..Default::default() }, ..Default::default()
        };
        let id = open_window(opts, || {
            let keys = |e: &Event| {
                if let Event::Key(k) = e && k.down { log(format!("popup key {:?}", k.key)) }
                false
            };
            col().pad(8.0, 8.0).child(row().h(30.0).on_click(|| log("item")).child(text("Item"))).on_event(keys)
        });
        POPUP.store(id.0 as i32, SeqCst);
    });
    let target = row().size(160.0, 36.0).radius(8.0).bg(rgb(0x2E7D4F)).on_event(|e| match e {
        Event::DragOver(d) => { log(format!("drag files {} text {}", d.files, d.text)); true }
        Event::DragLeave => { log("drag left"); true }
        Event::Drop(f) => { log(format!("drop {f:?}")); true }
        Event::DropText(t) => { log(format!("drop {t:?}")); true }
        _ => false,
    });
    let state = window_state(WindowId(0));
    effect(move || { let s = state.get(); log(format!("state active {} maximized {} fullscreen {}", s.active, s.maximized, s.fullscreen)) });
    let sys = system();
    effect(move || log(format!("dark {}", sys.dark.get())));
    effect(move || log(format!("text {}", sys.text_scale.get())));
    effect(move || log(format!("accent {:?}", sys.accent.get())));
    let list = list(1000usize, 30.0, |i| row().h(30.0).child(text(format!("Row {i}")))).h(300.0);
    every(Duration::from_millis(10), move || {
        let y = list.scroll_position().1;
        LAST_SCROLL.store(y as i32, SeqCst);
    });
    col().bg(rgb(0x181818)).children([
        bar,
        row().pad(20.0, 20.0).gap(12.0).children([
            row().size(140.0, 36.0).center().radius(8.0).bg(rgb(0xC83232)).on_click(move || count.update(|c| { *c += 1; log(format!("click {c}")) })).child(text(move || format!("Clicks {}", count.get()))),
            open,
            row().size(36.0, 36.0).radius(18.0).bg(rgb(0xFF8F6E)).looping(Loop::Pulse { period: 0.5, scale: 0.6, opacity: 1.0 }), target,
        ]),
        list,
    ]).on_event(|e| {
        match e {
            Event::Key(k) if k.down => log(format!("key {:?} {:?}{}{}{}", k.key, k.text.as_deref().unwrap_or(""), if k.mods.ctrl { " ctrl" } else { "" }, if k.mods.alt { " alt" } else { "" }, if k.mods.shift { " shift" } else { "" })),
            Event::Ime(Ime::Commit(t)) => log(format!("commit {t}")),
            Event::Ime(Ime::Preedit { text, cursor }) => log(format!("preedit {text:?} {cursor:?}")),
            Event::Paste(t) => log(format!("paste {t:?}")),
            Event::PasteImage(i) => log(format!("image {} {:?}", i.starts_with(b"\x89PNG"), i.get(16..24).unwrap_or(&[]))),
            Event::CloseRequest => log("close"),
            _ => return false,
        }
        false
    })
}
static LAST_SCROLL: AtomicI32 = AtomicI32::new(0);
static POPUP: AtomicI32 = AtomicI32::new(0);

/// Runs on the window's thread, where input contexts live: composes "にほん", or finishes it.
unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let m = &*(lp as *const MSG);
        if code >= 0 && wp == 1 && m.message == WM_NULL && m.lParam == 77 {
            let c = ImmGetContext(m.hwnd);
            if c.is_null() {
                log("no input context");
            } else {
                match m.wParam {
                    1 => {
                        let s: Vec<u16> = "にほん".encode_utf16().collect();
                        ImmSetCompositionStringW(c, SCS_SETSTR, s.as_ptr() as _, s.len() as u32 * 2, std::ptr::null(), 0);
                        let mut f: CANDIDATEFORM = std::mem::zeroed();
                        ImmGetCandidateWindow(c, 0, &mut f);
                        log(format!("candidates {} {} {}", f.dwStyle, f.ptCurrentPos.x, f.ptCurrentPos.y));
                    }
                    _ => _ = ImmNotifyIME(c, NI_COMPOSITIONSTR, CPS_COMPLETE, 0),
                }
                ImmReleaseContext(m.hwnd, c);
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
    }
}

/// With LAYOUT=de, while bench/win/keys.py types the key right of T and the one right of P.
/// Dead keys and AltGr are left out: Wine passes on neither from this X server.
fn german() {
    take();
    println!("typing");
    sleep(Duration::from_millis(2000));
    let all = take();
    let texts: Vec<&str> = all.iter().filter(|l| l.starts_with("key")).filter_map(|l| l.split('"').nth(1)).filter(|t| !t.is_empty()).collect();
    check("the layout decides the letters: z, ü", texts == ["z", "ü"]);
}

fn drive() {
    if !until(|| Target::find("check").is_some()) {
        check("the window appears", false);
        std::process::exit(1);
    }
    let t = Target::find("check").unwrap();
    let k = t.scale();
    sleep(Duration::from_millis(300));
    unsafe { SetForegroundWindow(t.0) };
    unsafe {
        let own = GetModuleHandleW(std::ptr::null());
        check("the program file has an icon and a manifest", !LoadIconW(own, 1 as _).is_null() && !FindResourceW(own, 1 as _, RT_MANIFEST).is_null());
        check("the window shows it", SendMessageW(t.0, WM_GETICON, ICON_BIG as usize, 0) != 0 || GetClassLongPtrW(t.0, GCLP_HICON) == LoadIconW(own, 1 as _) as usize);
    }
    let want = ((W * k).round() as i32, (600.0 * k).round() as i32);
    check(&format!("client area is {want:?} at scale {k}"), t.client() == want);
    check("it shows what was painted", until(|| t.pixel(25.0, 78.0) == 0x3232C8));

    if std::env::var("LAYOUT").is_ok_and(|l| l == "de") {
        german();
        std::process::exit(FAILED.load(SeqCst));
    }

    // Title bar
    check("dragging zone", t.hit(300.0, 20.0) == HTCAPTION);
    check("control inside the title bar", t.hit(150.0, 20.0) == HTCLIENT);
    check("snap layouts: maximise button", t.hit(W - 60.0, 20.0) == HTMAXBUTTON);
    check("minimise and close buttons", t.hit(W - 110.0, 20.0) == HTMINBUTTON && t.hit(W - 10.0, 20.0) == HTCLOSE);
    check("resizing at the top", t.hit(400.0, 2.0) == HTTOP && t.hit(2.0, 2.0) == HTTOPLEFT);
    check("resizing at the sides", t.hit(-2.0, 300.0) == HTLEFT && t.hit(300.0, 602.0) == HTBOTTOM);

    // Pointer
    take();
    t.click(90.0, 78.0);
    check("click", logged("click 1"));
    t.click(150.0, 20.0);
    check("click in the title bar", logged("search"));
    t.go(W - 60.0, 20.0);
    check("hover on the maximise button", logged("over Maximize"));
    t.go(300.0, 300.0);
    mouse(MOUSEEVENTF_WHEEL, -120);
    check("one notch scrolls 100 pixels", until(|| LAST_SCROLL.load(SeqCst) == 100));
    mouse(MOUSEEVENTF_WHEEL, 30);
    check("a quarter notch scrolls 25", until(|| LAST_SCROLL.load(SeqCst) == 75));

    // Keyboard
    take();
    tap(&[VK_A]);
    check("letter", logged("key Char('a') \"a\""));
    tap(&[VK_SHIFT, VK_A]);
    check("capital letter", logged("key Char('a') \"A\" shift"));
    tap(&[VK_CONTROL, VK_C]);
    check("shortcut has no text", logged("key Char('c') \"\" ctrl"));
    tap(&[VK_MENU, VK_X]);
    check("Alt+letter reaches the app", logged("key Char('x') \"\" alt"));
    tap(&[VK_RIGHT]);
    tap(&[VK_F5]);
    check("named keys", logged("key Right \"\"") && logged("key F(5) \"\""));
    for u in "é😀".encode_utf16() {
        key(0, u, KEYEVENTF_UNICODE);
        key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    }
    sleep(Duration::from_millis(100));
    let all = take().join("|");
    check("characters without a key, emoji included", all.contains("\"é\"") && all.contains("\"😀\""));

    // Clipboard
    post(|| request(Request::CopyText("line 1\nzwei ü 😀".into())));
    sleep(Duration::from_millis(100));
    post(|| request(Request::PasteText(WindowId(0))));
    check("copy and paste", logged("paste \"line 1\\nzwei ü 😀\""));

    // Input methods
    unsafe {
        let thread = GetWindowThreadProcessId(t.0, std::ptr::null_mut());
        SetWindowsHookExW(WH_GETMESSAGE, Some(hook), GetModuleHandleW(std::ptr::null()), thread);
        PostMessageW(t.0, WM_NULL, 1, 77);
        check("no composing while nothing takes text", logged("no input context"));
        post(|| request(Request::Ime(WindowId(0), Some([100.0, 80.0, 1.0, 20.0]))));
        sleep(Duration::from_millis(100));
        PostMessageW(t.0, WM_NULL, 1, 77);
        check("text being composed", logged("preedit \"にほん\" Some((9, 9))") || logged("preedit \"にほん\" Some((0, 0))"));
        check("candidates open at the caret", logged(&format!("candidates {CFS_EXCLUDE} {} {}", (100.0 * k) as i32, (80.0 * k) as i32)));
        PostMessageW(t.0, WM_NULL, 2, 77);
        check("text committed", logged("commit にほん"));
        post(|| request(Request::Ime(WindowId(0), None)));
    }

    // Pictures on the clipboard
    unsafe {
        // Windows' own kind, as a screenshot leaves it: 3 x 2 pixels.
        let mut b = vec![0u8; 40];
        (b[0], b[4], b[8], b[12], b[14]) = (40, 3, 2, 1, 32);
        b.extend([200u8; 24]);
        let m = GlobalAlloc(GMEM_MOVEABLE, b.len());
        std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(m) as *mut u8, b.len());
        GlobalUnlock(m);
        OpenClipboard(std::ptr::null_mut());
        EmptyClipboard();
        SetClipboardData(CF_DIB as u32, m);
        CloseClipboard();
        post(|| request(Request::PasteImage(WindowId(0))));
        check("a screenshot is pasted as png", logged("image true [0, 0, 0, 3, 0, 0, 0, 2]"));
        static PNG: &[u8] = include_bytes!("dot.png");
        post(|| request(Request::CopyImage(PNG.into())));
        sleep(Duration::from_millis(100));
        check("a copied picture is there for old programs, too", IsClipboardFormatAvailable(CF_DIB as u32) != 0 && IsClipboardFormatAvailable(CF_DIBV5 as u32) != 0);
        post(|| request(Request::PasteImage(WindowId(0))));
        check("and comes back", logged("image true [0, 0, 0, 5, 0, 0, 0, 4]"));
    }

    // Drag and drop, both ends of it in this program
    for (data, want) in [
        (DragData { text: Some("Grüße".into()), files: vec!["C:\\a b.txt".into(), "C:\\ü.png".into()] }, "drop [\"C:\\\\a b.txt\", \"C:\\\\ü.png\"]"),
        (DragData { text: Some("Grüße\n1".into()), files: vec![] }, "drop \"Grüße\\n1\""),
    ] {
        take();
        let both = data.text.is_some() && !data.files.is_empty();
        t.go(90.0, 78.0);
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        sleep(Duration::from_millis(60));
        post(move || request(Request::StartDrag(WindowId(0), data)));
        sleep(Duration::from_millis(150));
        for x in 0..20 {
            t.go(250.0 + x as f32 * 10.0, 78.0);
        }
        check(&format!("dragged over a place that takes it (files: {both})"), logged(&format!("drag files {both} text true")));
        mouse(MOUSEEVENTF_LEFTUP, 0);
        check("dropped", logged(want));
        check("no click where it started", !take().iter().any(|l| l.starts_with("click")));
    }

    // Settings and state
    let set = |path: *const u16, name: *const u16, v: u32| unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, path, name, REG_DWORD, &v as *const u32 as _, 4);
        SendMessageW(t.0, WM_SETTINGCHANGE, 0, 0);
    };
    let (theme, light) = (w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"));
    set(theme, light, 1);
    sleep(Duration::from_millis(100));
    take();
    set(theme, light, 0);
    check("dark mode is followed live", logged("dark true"));
    set(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor"), 150);
    check("so is the size of text", logged("text 1.5"));
    set(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor"), 0xFF_000080);
    set(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor"), 0xFF_D47800);
    check("and the accent colour", logged(&format!("accent {:?}", Some(rgb(0x0078D4)))));
    set(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor"), 100);

    // Dialogs, menus, notifications
    let dialog = |title: PCWSTR| until(|| unsafe { !FindWindowW(w!("#32770"), title).is_null() });
    take();
    post(|| FileDialog::open().title("Pick one").filter("Settings", &["ini"]).start_in("C:\\windows").show(|f| log(format!("chose {f:?}"))));
    check("file dialog opens", dialog(w!("Pick one")));
    check("it belongs to the window", until(|| unsafe { IsWindowEnabled(t.0) } == 0));
    sleep(Duration::from_millis(700));
    for c in "win.ini".encode_utf16() {
        key(0, c, KEYEVENTF_UNICODE);
        key(0, c, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    }
    sleep(Duration::from_millis(200));
    tap(&[VK_RETURN]);
    check("it returns the file", logged("chose [\"C:\\\\windows\\\\win.ini\"]"));
    post(|| FileDialog::save("Neu.txt").title("Save it").show(|f| log(format!("saved {f:?}"))));
    check("save dialog opens", dialog(w!("Save it")));
    sleep(Duration::from_millis(700));
    tap(&[VK_ESCAPE]);
    check("and can be cancelled", logged("saved []"));
    sleep(Duration::from_millis(200));
    post(|| request(Request::WindowMenu(WindowId(0), 60.0, 60.0)));
    check("the window's menu", until(|| unsafe { !FindWindowW(w!("#32768"), std::ptr::null()).is_null() }));
    tap(&[VK_ESCAPE]);
    sleep(Duration::from_millis(100));
    post(|| Notification::new("Done", "All files were copied.").on_click(|c| log(format!("note {c:?}"))));
    post(|| request(Request::Icon(WindowId(0), Icon { size: 64, rgba: [255, 80, 0, 255].repeat(64 * 64).into() })));
    check("icons", until(|| unsafe { SendMessageW(t.0, WM_GETICON, ICON_BIG as usize, 0) != 0 && SendMessageW(t.0, WM_GETICON, ICON_SMALL as usize, 0) != 0 }));

    // Popups
    t.click(240.0, 78.0);
    check("popup opens", until(|| Target::find("popup").is_some()));
    if let Some(p) = Target::find("popup") {
        sleep(Duration::from_millis(100));
        check("the window keeps the keyboard", unsafe { GetForegroundWindow() } == t.0);
        let (r, a) = (p.rect(), t.screen(172.0, 96.0));
        check("it hangs below its button", (r[0] - a.x).abs() <= 1 && (r[1] - a.y - (4.0 * k) as i32).abs() <= 1);
        check("it has the size asked for", r[2] - r[0] == (200.0 * k) as i32 && r[3] - r[1] == (120.0 * k) as i32);
        post(|| request(Request::Size(WindowId(POPUP.load(SeqCst) as u32), 220, 140)));
        check("it can change its size", until(|| p.client() == ((220.0 * k) as i32, (140.0 * k) as i32)));
        post(|| request(Request::Anchor(WindowId(POPUP.load(SeqCst) as u32), [100.0, 100.0, 10.0, 10.0])));
        check("and its place", until(|| (p.rect()[0] - t.screen(100.0, 0.0).x).abs() <= 1));
        tap(&[VK_DOWN]);
        check("it gets what is typed", logged("popup key Down"));
        p.click(50.0, 20.0);
        check("click inside", logged("item") && Target::find("popup").is_some());
        t.click(600.0, 80.0);
        check("click elsewhere closes it", until(|| Target::find("popup").is_none()));
        take();
        tap(&[VK_DOWN]);
        check("then the window gets the keys again", logged("key Down \"\""));
        t.click(240.0, 78.0);
        check("opens again", until(|| Target::find("popup").is_some()));
        tap(&[VK_ESCAPE]);
        check("Escape closes it", until(|| Target::find("popup").is_none()));
    }
    post(|| {
        let kind = WindowKind::Popup { parent: WindowId(77), anchor: [0.0; 4] };
        open_window(WindowOptions { title: "orphan".into(), kind, ..Default::default() }, || col().fill());
        request(Request::Icon(WindowId(0), Icon { size: 64, rgba: [0; 3].into() }));
    });
    sleep(Duration::from_millis(300));
    check("no popup without its window", Target::find("orphan").is_none());

    // More windows
    post(|| {
        let opts = WindowOptions { title: "second".into(), width: 0, height: 0, resizable: false, ..Default::default() };
        open_window(opts, || col().size(321.0, 123.0).bg(rgb(0x3050A0)));
    });
    check("a second window opens", until(|| Target::find("second").is_some()));
    if let Some(w) = Target::find("second") {
        check("as large as its content", w.client() == ((321.0 * k).round() as i32, (123.0 * k).round() as i32));
        check("and shows it", until(|| w.pixel(160.0, 60.0) == 0xA05030));
        check("the first one is inactive now", logged("state active false maximized false fullscreen false"));
        unsafe { PostMessageW(w.0, WM_CLOSE, 0, 0) };
        check("closing it leaves the first alone", until(|| unsafe { IsWindow(w.0) } == 0) && unsafe { IsWindow(t.0) } != 0);
        unsafe { SetForegroundWindow(t.0) };
        sleep(Duration::from_millis(100));
    }

    // Moving, sizing
    let r = t.rect();
    t.go(300.0, 20.0);
    mouse(MOUSEEVENTF_LEFTDOWN, 0);
    for i in 1..=20 {
        unsafe { SetCursorPos(t.screen(300.0, 20.0).x + (i > 0) as i32 * 4, t.screen(300.0, 20.0).y + 2) };
        sleep(Duration::from_millis(15));
    }
    // Still held: Windows is in its own loop now, and the pulsing dot has to go on.
    let mut seen = vec![];
    let changes = |s: &[u32]| s.windows(2).filter(|w| w[0] != w[1]).count();
    for _ in 0..200 {
        seen.push(t.pixel(329.0, 78.0));
        if changes(&seen) > 3 {
            break;
        }
        sleep(Duration::from_millis(12));
    }
    mouse(MOUSEEVENTF_LEFTUP, 0);
    sleep(Duration::from_millis(100));
    let r2 = t.rect();
    check("dragging the title bar moves the window", r2[0] - r[0] > 40 && r2[1] - r[1] > 20 && r2[2] - r2[0] == r[2] - r[0]);
    check(&format!("animations go on while the window is held ({:.2} s)", seen.len() as f32 * 0.012), changes(&seen) > 3);
    let r = t.rect();
    let at = |x: i32, y: i32| unsafe { SetCursorPos(x, y) };
    at(r[2] - 3, r[1] + 200);
    sleep(Duration::from_millis(30));
    mouse(MOUSEEVENTF_LEFTDOWN, 0);
    for i in 1..=12 {
        sleep(Duration::from_millis(20));
        at(r[2] - 3 + i * 10, r[1] + 200);
    }
    sleep(Duration::from_millis(80));
    let wider = t.rect()[2] - r[2];
    let edge = t.client().0 as f32 / k;
    // The close button sticks to the right edge, so its place shows whether the layout followed.
    let follows = until(|| t.hit(edge - 10.0, 20.0) == HTCLOSE && t.pixel(edge - 80.0, 5.0) == 0x202020);
    mouse(MOUSEEVENTF_LEFTUP, 0);
    check("resizing at the edge", (100..=130).contains(&wider));
    check("the picture follows while resizing", follows);

    // Maximise, full screen, minimise
    let r = t.rect();
    let w = t.client().0 as f32 / k;
    t.click(w - 60.0, 20.0);
    check("maximise button", until(|| unsafe { IsZoomed(t.0) } != 0));
    check("the app knows", logged("state active true maximized true fullscreen false"));
    sleep(Duration::from_millis(150));
    let (mut o, sw) = (POINT::default(), unsafe { GetSystemMetrics(SM_CXSCREEN) });
    unsafe { ClientToScreen(t.0, &mut o) };
    check("maximised: exactly the screen's width, nothing cut off", (o.x, o.y) == (0, 0) && t.client().0 == sw);
    let w = t.client().0 as f32 / k;
    check("maximised: the corner of the screen closes", t.hit(w - 1.0, 0.0) == HTCLOSE);
    t.click(w - 60.0, 20.0);
    check("restored", until(|| unsafe { IsZoomed(t.0) } == 0) && until(|| t.rect() == r));
    post(|| request(Request::Fullscreen(WindowId(0), true)));
    check("full screen", until(|| t.client() == (sw, unsafe { GetSystemMetrics(SM_CYSCREEN) })));
    sleep(Duration::from_millis(150));
    post(|| request(Request::Fullscreen(WindowId(0), false)));
    check("back from full screen", until(|| t.rect() == r));
    post(|| request(Request::Minimize(WindowId(0))));
    check("minimised", until(|| unsafe { IsIconic(t.0) } != 0));
    sleep(Duration::from_millis(150));
    unsafe { ShowWindow(t.0, SW_RESTORE) };
    check("shown again", until(|| t.rect() == r && t.pixel(25.0, 78.0) == 0x3232C8));

    // Smallest size
    unsafe { SetWindowPos(t.0, std::ptr::null_mut(), 0, 0, 50, 50, SWP_NOMOVE | SWP_NOZORDER) };
    check("not smaller than allowed", until(|| t.client() == ((400.0 * k).round() as i32, (300.0 * k).round() as i32)));

    if let Some(n) = std::env::var("SPIN").ok().and_then(|v| v.parse().ok()) {
        sleep(Duration::from_secs(n)); // for measuring: something always moves
    }
    println!("{}", if FAILED.load(SeqCst) == 0 { "all good" } else { "there are failures" });
    if std::env::var_os("STAY").is_some() {
        return;
    }
    take();
    let w = t.client().0 as f32 / k;
    t.click(w - 10.0, 20.0);
    sleep(Duration::from_secs(3));
    println!("FAILED close button ends the program");
    std::process::exit(1);
}

fn main() {
    std::thread::spawn(drive);
    run(
        WindowOptions {
            title: "check".into(), app_id: "hayai.check".into(), width: W as u32, height: 600, min_size: Some((400, 300)), background: rgb(0x181818), decorations: false,
            ..Default::default()
        },
        app,
    );
    println!("ok     close button ends the program");
    std::process::exit(FAILED.load(SeqCst));
}
