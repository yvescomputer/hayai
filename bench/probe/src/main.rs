//! Measures a UI from the outside, the same way for every framework: real input goes in through the
//! compositor, and the pixels that come out are captured with the compositor's own timestamps.
//! usage: probe <label> <runs> -- <command...>      (inside desk.sh)
//!        probe frames|open|resize|scroll|latency|type|launch <name> -- <command...>      one measurement as name=value pairs
use std::{collections::{HashMap, HashSet}, fs, io::{Read, Write}, os::{fd::{AsFd, FromRawFd, OwnedFd}, unix::net::UnixStream}, process::{Child, Command, Stdio}, time::Duration};
use wayland_client::{globals::{registry_queue_init, GlobalListContents}, protocol::*, *};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Vkm, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Vk};
use wayland_protocols_wlr::{screencopy::v1::client::{zwlr_screencopy_frame_v1::{self as fr, ZwlrScreencopyFrameV1 as Frame}, zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 as Copy_}, virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Vpm, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Vp}};

fn now() -> f64 { let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 }; unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) }; t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6 }

#[derive(Default)]
struct S { spec: Option<(u32, u32, u32, wl_shm::Format)>, ready: Option<f64>, failed: bool }
#[allow(dead_code)] // the keyboard only has to exist
struct Probe { q: EventQueue<S>, s: S, copy: Copy_, shm: wl_shm::WlShm, out: wl_output::WlOutput, ptr: Vp, keys: Vk, buf: Option<(wl_buffer::WlBuffer, *mut u8, usize)>, region: (i32, i32, i32, i32) }
/// hash of the pixels, count of bright (text) pixels, time shown
#[derive(Clone, Copy)]
struct Shot { hash: u64, bright: usize, t: f64 }

/// Where the list of the demo has its text.
const LIST: (i32, i32, i32, i32) = (326, 400, 200, 160);

impl Probe {
    fn new() -> Probe {
        let c = Connection::connect_to_env().unwrap();
        let (g, q) = registry_queue_init::<S>(&c).unwrap();
        let h = q.handle();
        let out = g.bind(&h, 1..=4, ()).unwrap();
        let seat: wl_seat::WlSeat = g.bind(&h, 1..=5, ()).unwrap();
        let vpm: Vpm = g.bind(&h, 1..=2, ()).unwrap();
        let ptr = vpm.create_virtual_pointer(Some(&seat), &h, ());
        // With a keyboard on the desktop, windows get the focus. Without it they count as inactive, and GPUI
        // slows those down on purpose.
        let vkm: Vkm = g.bind(&h, 1..=1, ()).unwrap();
        let keys = vkm.create_virtual_keyboard(&seat, &h, ());
        let map = b"xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" }; xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; xkb_symbols { include \"pc+us+inet(evdev)\" }; };\0";
        let fd = unsafe {
            let fd = libc::memfd_create(c"keymap".as_ptr(), 0);
            libc::write(fd, map.as_ptr().cast(), map.len());
            OwnedFd::from_raw_fd(fd)
        };
        keys.keymap(wl_keyboard::KeymapFormat::XkbV1.into(), fd.as_fd(), map.len() as u32);
        Probe { keys, copy: g.bind(&h, 1..=3, ()).unwrap(), shm: g.bind(&h, 1..=1, ()).unwrap(), out, ptr, q, s: S::default(), buf: None, region: LIST }
    }
    fn shot(&mut self, damage: bool) -> Shot {
        let h = self.q.handle();
        self.s = S::default();
        let (x, y, w, ht) = self.region;
        let f = self.copy.capture_output_region(0, &self.out, x, y, w, ht, &h, ());
        while self.s.spec.is_none() && !self.s.failed { self.q.blocking_dispatch(&mut self.s).unwrap(); }
        let (bw, bh, stride, fmt) = self.s.spec.expect("capture failed");
        let size = (stride * bh) as usize;
        // The screen's scale may have changed.
        if self.buf.as_ref().is_none_or(|b| b.2 != size) {
            unsafe {
                let fd = libc::memfd_create(c"probe".as_ptr(), 0);
                libc::ftruncate(fd, size as i64);
                let p = libc::mmap(std::ptr::null_mut(), size, 3, libc::MAP_SHARED, fd, 0) as *mut u8;
                let fd = OwnedFd::from_raw_fd(fd);
                let pool = self.shm.create_pool(fd.as_fd(), size as i32, &h, ());
                self.buf = Some((pool.create_buffer(0, bw as i32, bh as i32, stride as i32, fmt, &h, ()), p, size));
            }
        }
        let (b, p, n) = self.buf.as_ref().unwrap();
        if damage { f.copy_with_damage(b) } else { f.copy(b) }
        while self.s.ready.is_none() && !self.s.failed { self.q.blocking_dispatch(&mut self.s).unwrap(); }
        f.destroy();
        let px = unsafe { std::slice::from_raw_parts(*p as *const u32, n / 4) };
        let (mut hash, mut bright) = (0xcbf29ce484222325u64, 0);
        for v in px { hash = (hash ^ (*v & 0xFFFFFF) as u64).wrapping_mul(0x100000001b3); if v >> 8 & 0xFF > 150 { bright += 1 } }
        Shot { hash, bright, t: self.s.ready.unwrap_or(0.0) }
    }
    /// The colours of the first line of the last picture.
    fn row(&self) -> impl DoubleEndedIterator<Item = &[u8; 3]> + ExactSizeIterator {
        let (w, _, stride, _) = self.s.spec.unwrap();
        let line = unsafe { std::slice::from_raw_parts(self.buf.as_ref().unwrap().1, stride as usize) };
        line.chunks_exact((stride / w) as usize).map(|p| p.first_chunk().unwrap())
    }
    fn flush(&mut self) { self.q.flush().unwrap(); }
    fn to(&mut self, x: u32, y: u32) { self.ptr.motion_absolute(now() as u32, x, y, 2560, 1440); self.ptr.frame(); self.flush(); }
    fn click(&mut self) { for s in [wl_pointer::ButtonState::Pressed, wl_pointer::ButtonState::Released] { self.ptr.button(now() as u32, 0x110, s); self.ptr.frame(); } self.flush(); }
    fn key(&mut self, k: u32) { for down in [1, 0] { self.keys.key(now() as u32, k, down); } self.flush(); }
    fn scroll(&mut self, v: f64) { self.ptr.axis_source(wl_pointer::AxisSource::Finger); self.ptr.axis(now() as u32, wl_pointer::Axis::VerticalScroll, v); self.ptr.frame(); self.flush(); }
    fn stop(&mut self) { self.ptr.axis_source(wl_pointer::AxisSource::Finger); self.ptr.axis_stop(now() as u32, wl_pointer::Axis::VerticalScroll); self.ptr.frame(); self.flush(); }
    /// Scrolls for `ms`, watching every frame. (% of refreshes with a new picture, longest freeze ms, frames without rows, refreshes per second)
    fn sweep(&mut self, ms: f64, speed: f64) -> (f64, f64, usize, f64) {
        let start = now();
        let (mut last, mut sent) = (self.shot(false), start);
        let (mut seen, mut gap, mut blank, mut shots, mut changed) = (0, 0.0f64, 0, 0, last.t);
        while now() - start < ms {
            let t = now();
            // About 500 touchpad events a second, however fast frames come.
            while sent + 2.0 <= t { sent += 2.0; self.scroll(speed * 0.002); }
            let s = self.shot(false);
            if s.t == last.t { continue }
            shots += 1;
            if s.hash != last.hash { seen += 1; gap = gap.max(s.t - changed); changed = s.t; }
            if s.bright < 60 { blank += 1 }
            last = s;
        }
        gap = gap.max(last.t - changed);
        let secs = (now() - start) / 1e3;
        (seen as f64 / shots.max(1) as f64 * 100.0, gap, blank, shots as f64 / secs)
    }
}

fn tree(root: u32) -> Vec<u32> {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in fs::read_dir("/proc").unwrap().flatten() {
        if let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() {
            if let Ok(s) = fs::read_to_string(format!("/proc/{pid}/stat")) {
                if let Some(pp) = s.rsplit(')').next().and_then(|r| r.split_whitespace().nth(1)).and_then(|p| p.parse().ok()) { kids.entry(pp).or_default().push(pid); }
            }
        }
    }
    let (mut out, mut todo, mut seen) = (vec![], vec![root], HashSet::new());
    while let Some(p) = todo.pop() { if seen.insert(p) { out.push(p); todo.extend(kids.get(&p).into_iter().flatten()); } }
    out
}
/// CPU time in ms, with that of threads that have ended: `clock_getcpuclockid` spelled out.
fn cpu(pids: &[u32]) -> f64 {
    pids.iter().map(|p| unsafe {
        let mut t = std::mem::zeroed::<libc::timespec>();
        libc::clock_gettime(!(*p as i32) << 3 | 2, &mut t);
        t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
    }).sum()
}
fn pss(pids: &[u32]) -> f64 {
    pids.iter().filter_map(|p| fs::read_to_string(format!("/proc/{p}/smaps_rollup")).ok()?.lines().find(|l| l.starts_with("Pss:"))?.split_whitespace().nth(1)?.parse::<f64>().ok()).sum::<f64>() / 1024.0
}
fn vram(pids: &[u32]) -> f64 {
    let o = Command::new("nvidia-smi").args(["-q", "-d", "PIDS"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let (mut pid, mut sum) = (0, 0.0);
    for l in o.lines() {
        let v = l.split(':').nth(1).unwrap_or("").trim();
        if l.contains("Process ID") { pid = v.parse().unwrap_or(0) }
        if l.contains("Used GPU Memory") && pids.contains(&pid) { sum += v.split(' ').next().unwrap().parse::<f64>().unwrap_or(0.0) }
    }
    sum
}
fn sleep(ms: u64) { std::thread::sleep(Duration::from_millis(ms)) }
fn med(v: &mut [f64], q: f64) -> f64 { v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * q).round() as usize] }

fn launch(p: &mut Probe, cmd: &[String], still: bool) -> (Child, f64) {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).stdout(Stdio::null()).stderr(if std::env::var_os("PROBE_ERR").is_some() { Stdio::inherit() } else { Stdio::null() });
    if still { c.env("STILL", "1"); }
    let t = now();
    let ch = c.spawn().unwrap();
    loop { let s = p.shot(false); if s.bright > 60 { return (ch, s.t - t) } assert!(now() - t < 10_000.0, "nothing appeared") }
}
fn end(mut c: Child) {
    for p in tree(c.id()) { unsafe { libc::kill(p as i32, libc::SIGTERM); } }
    _ = c.wait(); sleep(150);
}

/// Watches the CPU's pictures give way to the GPU's. SWAY="<ms> <command>;..." tells the desktop something on the way.
fn takeover(p: &mut Probe, ms: f64, cmd: &[String]) {
    let v: Vec<i32> = std::env::var("REGION").unwrap_or("0,0,1700,900".into()).split(',').map(|v| v.parse().unwrap()).collect();
    p.region = (v[0], v[1], v[2], v[3]);
    let plan = std::env::var("SWAY").unwrap_or_default();
    let mut plan: Vec<(f64, &str)> = plan.split(';').filter_map(|s| s.trim().split_once(' ')).map(|(t, c)| (t.parse().unwrap(), c)).collect();
    p.shot(false);
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).env("HAYAI_TRACE", "1");
    let t = now();
    let c = c.spawn().unwrap();
    let mut last: Vec<u32> = vec![];
    let (mut hash, mut changed) = (0, t);
    while now() - t < ms {
        if plan.first().is_some_and(|c| now() - t > c.0) { let c = plan.remove(0); eprintln!("         {:6.1} ms: {}", now() - t, c.1); sway(&mut UnixStream::connect(std::env::var("SWAYSOCK").unwrap()).unwrap(), c.1); }
        let s = p.shot(false);
        if s.hash == hash { continue }
        let (_, px, n) = p.buf.as_ref().unwrap();
        let px = unsafe { std::slice::from_raw_parts(*px as *const u32, n / 4) };
        let off = |a: u32, b: u32| (0..3).map(|i| (a >> (i * 8) & 255).abs_diff(b >> (i * 8) & 255)).max().unwrap();
        let (mut max, mut any, mut seen) = (0, 0, 0);
        for (a, b) in px.iter().zip(&last) { let d = off(*a, *b); max = max.max(d); any += (d > 0) as usize; seen += (d > 3) as usize; }
        eprintln!("         {:6.1} ms: new picture after {:.1}, {} bright; {any} pixels changed, {seen} visibly, at most by {max}", s.t - t, s.t - changed, s.bright);
        (hash, changed) = (s.hash, s.t);
        last = px.to_vec();
    }
    end(c);
}

/// GPU use of the processes in percent of its time, sampled for `secs` seconds.
fn gpu(secs: u32) -> Child {
    Command::new("nvidia-smi").args(["pmon", "-s", "u", "-d", "1", "-c", &secs.to_string()]).stdout(Stdio::piped()).spawn().unwrap()
}
fn gpu_result(c: Child, pids: &[u32], secs: u32) -> f64 {
    let o = String::from_utf8_lossy(&c.wait_with_output().unwrap().stdout).into_owned();
    let own = o.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|l| l.len() > 3 && l[1].parse().is_ok_and(|p| pids.contains(&p)));
    own.filter_map(|l| l[3].parse::<f64>().ok()).sum::<f64>() / secs as f64 + 0.0 // an empty sum is -0
}

/// From one small scroll step to the first new picture, again and again. At 1000 Hz and more (DESK_HZ) the
/// display no longer hides the difference.
fn latency(p: &mut Probe, name: &str, cmd: &[String], keys: bool) {
    let (c, _) = launch(p, cmd, true);
    sleep(1000);
    if keys {
        // All of line 18: what is typed moves to the right. AT=x,y: another line, with room for it to wrap.
        let at = std::env::var("AT").ok().and_then(|a| a.split_once(',').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())));
        let ((x, y), high) = at.map_or(((150, 444), 24), |a| (a, 78));
        (p.region, p.buf) = ((x - 110, y - 12, 1200, high), None);
        p.to(x as u32, y as u32);
        p.click();
        sleep(700);
    }
    let pids = tree(c.id());
    let mut lat = vec![];
    let c0 = cpu(&pids);
    for i in 0..80 {
        if !keys { p.stop() }
        sleep(45 + (i * 7) % 11);
        let base = p.shot(false);
        let t = now();
        if keys { p.key(30 + i as u32 % 4) } else { p.scroll(if i % 2 == 0 { 24.0 } else { 17.0 }) }
        loop {
            let s = p.shot(false);
            if s.hash != base.hash { lat.push(s.t - t); break }
            if now() - t > 500.0 { lat.push(500.0); break }
        }
    }
    let used = cpu(&pids) - c0;
    println!("{name} latency={:.2} latency95={:.2} best={:.2} cpums={:.2}", med(&mut lat, 0.5), med(&mut lat, 0.95), med(&mut lat, 0.0), used / 80.0);
    p.stop();
    if let Ok(f) = std::env::var("SHOT") { Command::new("grim").arg(f).status().unwrap(); }
    end(c);
}

/// Scrolls 4000 pixels a second, then 40,000: how many refreshes show something new, how many show no rows, and what it costs.
fn scroll(p: &mut Probe, name: &str, cmd: &[String]) {
    let (c, _) = launch(p, cmd, false);
    sleep(1200);
    let pids = tree(c.id());
    p.sweep(400.0, 4000.0);
    let g = gpu(2);
    let c0 = cpu(&pids);
    let (fresh, gap, blank, hz) = p.sweep(2500.0, 4000.0);
    let used = cpu(&pids) - c0;
    let gpu = gpu_result(g, &pids, 2);
    let hard = p.sweep(1500.0, 40_000.0);
    println!("{name} fresh={fresh:.1} hz={hz:.0} gap={gap:.1} blank={blank} cpums={:.3} gpu={gpu:.1} hardfresh={:.1} hardblank={} mem={:.0} vram={:.0}", used / (fresh / 100.0 * hz * 2.5).max(1.0), hard.0, hard.2, pss(&pids), vram(&pids));
    if let Ok(f) = std::env::var("SHOT") { Command::new("grim").arg(f).status().unwrap(); }
    p.stop();
    end(c);
}

/// Tells the test desktop something, without starting a program for it.
fn sway(sock: &mut UnixStream, cmd: &str) {
    let mut m = b"i3-ipc".to_vec();
    m.extend((cmd.len() as u32).to_ne_bytes());
    m.extend([0; 4]);
    m.extend(cmd.as_bytes());
    sock.write_all(&m).unwrap();
    let mut head = [0; 14];
    sock.read_exact(&mut head).unwrap();
    let mut body = vec![0; u32::from_ne_bytes(head[6..10].try_into().unwrap()) as usize];
    sock.read_exact(&mut body).unwrap();
}

/// Changes the window's size again and again: how long until it is on screen in the new size, and CPU time for it.
fn resize(p: &mut Probe, name: &str, cmd: &[String]) {
    let (c, _) = launch(p, cmd, true);
    let mut sock = UnixStream::connect(std::env::var("SWAYSOCK").unwrap()).unwrap();
    sway(&mut sock, "[app_id=.*] fullscreen disable, floating enable, resize set 1200 900, move position 100 100");
    sleep(900);
    (p.region, p.buf) = ((0, 700, 2560, 2), None);
    let pids = tree(c.id());
    let (mut took, mut late, c0) = (vec![], 0, cpu(&pids));
    for i in 0..60u32 {
        let (w, h) = (1200 + i * 37 % 23 * 40, 900 + i * 29 % 17 * 25);
        let t = now();
        sway(&mut sock, &format!("[app_id=.*] resize set {w} {h}, move position 100 100"));
        loop {
            let s = p.shot(false);
            // The desktop is black, no window is.
            let edge = p.row().rposition(|v| *v != [0; 3]).map_or(0, |x| x + 1);
            if edge.abs_diff((100 + w as usize) * 3 / 2) <= 1 { took.push(s.t.max(t) - t); break }
            if now() - t > 400.0 { late += 1; break }
        }
        sleep(12);
    }
    let used = cpu(&pids) - c0;
    if let Ok(f) = std::env::var("SHOT") { Command::new("grim").arg(f).status().unwrap(); }
    if took.is_empty() { took.push(f64::NAN) }
    println!("{name} resize={:.2} resize95={:.2} cpums={:.2} missed={late}", med(&mut took, 0.5), med(&mut took, 0.95), used / 60.0);
    end(c);
}

/// One measurement of a screen from bench_scenes, as `name=value` pairs.
/// frames: how often a new picture appears and what it costs. open: click to a complete new view.
fn scene(p: &mut Probe, what: &str, name: &str, cmd: &[String]) {
    if what == "open" { p.region = (60, 200, 200, 160) } else if p.region == LIST { p.region = (400, 400, 200, 160) }
    p.to(1200, 5);
    let before = p.shot(false);
    let t = now();
    let c = {
        let mut c = Command::new(&cmd[0]);
        c.args(&cmd[1..]).stdout(Stdio::null()).stderr(if std::env::var_os("PROBE_ERR").is_some() { Stdio::inherit() } else { Stdio::null() });
        c.spawn().unwrap()
    };
    while p.shot(false).hash == before.hash { assert!(now() - t < 10_000.0, "nothing appeared") }
    sleep(1500);
    let pids = tree(c.id());
    if what == "open" {
        p.to(110, 30);
        sleep(200);
        let mut took = [vec![], vec![]];
        for i in 0..24 {
            sleep(120 + i * 7 % 13);
            let base = p.shot(false);
            let t = now();
            p.click();
            loop {
                let s = p.shot(false);
                if s.hash != base.hash { took[i as usize % 2].push(s.t - t); break }
                assert!(now() - t < 5000.0, "the click did nothing");
            }
        }
        // The first time includes warming up caches; that is its own number.
        let first = took[0].remove(0);
        println!("{name} first={first:.2} open={:.2} open95={:.2} close={:.2} mem={:.0}", med(&mut took[0], 0.5), med(&mut took[0], 0.95), med(&mut took[1], 0.5), pss(&pids));
    } else {
        let g = gpu(3);
        let (c0, t0) = (cpu(&pids), now());
        let (mut last, mut seen, mut shots, mut gaps) = (p.shot(false), 0, 0, vec![]);
        let mut changed = last.t;
        while now() - t0 < 3200.0 {
            let s = p.shot(false);
            if s.t == last.t { continue }
            shots += 1;
            if s.hash != last.hash { seen += 1; gaps.push(s.t - changed); if std::env::var_os("GAPS").is_some() && s.t - changed > 9.0 { eprintln!("at {:.0}: nothing new for {:.1} ms", s.t - t0, s.t - changed) } changed = s.t }
            last = s;
        }
        let (used, ms) = (cpu(&pids) - c0, now() - t0);
        gaps.push(last.t - changed);
        let (fps, gpu) = (seen as f64 / ms * 1e3, gpu_result(g, &pids, 3));
        println!("{name} fps={fps:.1} hz={:.1} fresh={:.1} gap50={:.2} gap99={:.2} cpu={:.1} cpums={:.3} gpu={gpu:.1} gpums={:.3} mem={:.0} vram={:.0}", shots as f64 / ms * 1e3, seen as f64 / shots.max(1) as f64 * 100.0,
            med(&mut gaps, 0.5), med(&mut gaps, 0.99), used / ms * 100.0, used / seen.max(1) as f64, gpu * 10.0 / fps.max(0.1), pss(&pids), vram(&pids));
    }
    if let Ok(f) = std::env::var("SHOT") { Command::new("grim").arg(f).status().unwrap(); }
    end(c);
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (label, runs, cmd) = (&a[0], a[1].parse::<usize>().unwrap_or(1), &a[3..]);
    let mut p = Probe::new();
    p.to(1200, 700);
    // In the chat the line that is being written, in the table the prices.
    match cmd.last().map(|c| c.trim_start_matches("scene=")) {
        Some("chat") => p.region = (900, 1395, 760, 40),
        Some("table") => p.region = (2300, 400, 200, 160),
        Some("page") => p.region = (1000, 400, 200, 160),
        _ => {}
    }
    if label == "shot" { // probe shot 1 -- cmd: scrolls a little, hovers the button, saves $SHOT
        let (c, _) = launch(&mut p, cmd, false);
        sleep(400); p.scroll(150.0); p.scroll(131.0); p.stop(); sleep(100); p.to(118, 1402); sleep(700);
        Command::new("grim").arg(std::env::var("SHOT").unwrap()).status().unwrap();
        return end(c);
    }
    if label == "click" { // probe click <x,y> -- cmd: scrolls down, clicks there, saves $SHOT
        let (c, _) = launch(&mut p, cmd, false);
        sleep(300); for _ in 0..40 { p.scroll(300.0); sleep(4); } p.stop(); sleep(500);
        let (x, y) = a[1].split_once(',').unwrap(); p.to(x.parse().unwrap(), y.parse().unwrap()); sleep(60); p.click(); sleep(400);
        Command::new("grim").arg(std::env::var("SHOT").unwrap()).status().unwrap();
        return end(c);
    }
    if ["frames", "open"].contains(&label.as_str()) {
        return scene(&mut p, label, &a[1], cmd);
    }
    if label == "resize" {
        return resize(&mut p, &a[1], cmd);
    }
    if label == "takeover" { // probe takeover <ms> -- cmd: every new picture from launch on, and how it differs from the one before
        return takeover(&mut p, a[1].parse().unwrap(), cmd);
    }
    if label == "latency" {
        return latency(&mut p, &a[1], cmd, false);
    }
    if label == "type" { // the same from a key to the letter
        return latency(&mut p, &a[1], cmd, true);
    }
    if label == "scroll" {
        return scroll(&mut p, &a[1], cmd);
    }
    if label == "launch" { // to the first picture with text
        let (c, t) = launch(&mut p, cmd, true);
        println!("{} launch={t:.1}", a[1]);
        return end(c);
    }
    if label == "sweep" { // probe sweep <px/s> -- cmd: 2.5 s of scrolling, then a picture
        let (c, _) = launch(&mut p, cmd, false);
        sleep(600);
        let r = p.sweep(2500.0, a[1].parse().unwrap());
        Command::new("grim").arg(std::env::var("SHOT").unwrap()).status().unwrap();
        println!("fresh {:.1}% gap {:.1} blank {} at {:.0}/s", r.0, r.1, r.2, r.3);
        Command::new("swaymsg").arg("[app_id=.*] kill").stdout(Stdio::null()).status().unwrap(); sleep(200);
        return end(c);
    }
    let mut starts: Vec<f64> = (0..runs).map(|_| { let (c, t) = launch(&mut p, cmd, true); sleep(100); end(c); t }).collect();

    let (c, _) = launch(&mut p, cmd, true);
    sleep(1200);
    let pids = tree(c.id());
    let (c0, t0) = (cpu(&pids), now()); sleep(1500);
    let idle = (cpu(&pids) - c0) / (now() - t0) * 100.0;
    let (mem, gpu) = (pss(&pids), vram(&pids));
    let mut lat = vec![];
    for i in 0..45 {
        let before = p.shot(false);
        p.stop(); sleep(70 + (i * 7) % 11);
        let base = p.shot(false); let _ = before;
        let t = now();
        p.scroll(if i % 2 == 0 { 24.0 } else { 17.0 });
        loop { let s = p.shot(false); if s.hash != base.hash { lat.push(s.t - t); break } if now() - t > 500.0 { lat.push(500.0); break } }
    }
    p.stop(); end(c);

    let (c, _) = launch(&mut p, cmd, false);
    sleep(1000);
    let pids = tree(c.id());
    p.sweep(400.0, 4000.0);
    let c0 = cpu(&pids); let t0 = now();
    let slow = p.sweep(3000.0, 4000.0);
    let per = (cpu(&pids) - c0) / (now() - t0) * 100.0;
    let fast = p.sweep(2000.0, 60_000.0);
    p.stop(); sleep(900);
    p.to(118, 1402); sleep(200); p.click(); sleep(60); p.to(1200, 700); sleep(40);
    let frozen = p.sweep(700.0, 1200.0);
    p.stop(); end(c);
    println!("{label}: start {:.0} ms (best {:.0}) | latency p50 {:.1} p95 {:.1} ms | scroll {:.1}% fresh, longest gap {:.1} ms, blank {} | hard scroll {:.1}% fresh, gap {:.1} ms, blank {} of {:.0} | frozen app {:.0}% fresh, gap {:.0} ms | cpu {:.1}% scrolling, {:.2}% idle | mem {:.0} MB, vram {:.0} MB | (capture {:.0}/s)",
        med(&mut starts, 0.5), med(&mut starts, 0.0), med(&mut lat, 0.5), med(&mut lat, 0.95), slow.0, slow.1, slow.2, fast.0, fast.1, fast.2, fast.3 * 2.0, frozen.0, frozen.1, per, idle, mem, gpu, slow.3);
}

impl Dispatch<Frame, ()> for S { fn event(s: &mut S, _: &Frame, e: fr::Event, _: &(), _: &Connection, _: &QueueHandle<S>) { match e {
    fr::Event::Buffer { format: WEnum::Value(f), width, height, stride } => s.spec = Some((width, height, stride, f)),
    fr::Event::Ready { tv_sec_hi, tv_sec_lo, tv_nsec } => s.ready = Some((((tv_sec_hi as u64) << 32 | tv_sec_lo as u64) as f64) * 1e3 + tv_nsec as f64 / 1e6),
    fr::Event::Failed => s.failed = true, _ => {} } } }
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for S { fn event(_: &mut S, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {} }
delegate_noop!(S: ignore wl_output::WlOutput); delegate_noop!(S: ignore wl_seat::WlSeat); delegate_noop!(S: ignore wl_shm::WlShm); delegate_noop!(S: ignore wl_shm_pool::WlShmPool);
delegate_noop!(S: ignore wl_buffer::WlBuffer); delegate_noop!(S: ignore Copy_); delegate_noop!(S: ignore Vpm); delegate_noop!(S: ignore Vkm); delegate_noop!(S: ignore Vk); delegate_noop!(S: ignore Vp);
