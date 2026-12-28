//! Tells the message loop when a monitor has shown a frame. One thread per monitor, asleep while nothing is drawn.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::*},
    },
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::Graphics::Direct3D::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Threading::*,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{s, w},
};

type WaitForBlank = unsafe extern "system" fn(*const D3DKMT_WAITFORVERTICALBLANKEVENT) -> NTSTATUS;

pub struct Pacer {
    pub monitor: HMONITOR,
    pub period: Duration,
    shared: Arc<Shared>,
    thread: std::thread::Thread,
}

struct Shared {
    armed: AtomicBool,
    quit: AtomicBool,
    shown: Mutex<Option<Instant>>,
}

impl Pacer {
    /// `hub` gets `message` after every refresh that was asked for.
    pub fn new(monitor: HMONITOR, hub: HWND, message: u32) -> Pacer {
        let (device, hz) = unsafe { describe(monitor) };
        let period = Duration::from_secs_f64(1.0 / hz as f64);
        let shared = Arc::new(Shared { armed: AtomicBool::new(false), quit: AtomicBool::new(false), shown: Mutex::new(None) });
        let (s, hub) = (shared.clone(), hub as usize);
        let t = std::thread::Builder::new().name("vsync".into()).stack_size(64 << 10).spawn(move || {
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
            let mut blank = Blank::new(device, period);
            loop {
                while !s.armed.swap(false, Acquire) {
                    if s.quit.load(Acquire) {
                        return;
                    }
                    std::thread::park();
                }
                let at = blank.wait();
                *s.shown.lock().unwrap() = Some(at);
                unsafe { PostMessageW(hub as HWND, message, 0, 0) };
            }
        }).expect("could not start a thread");
        Pacer { monitor, period, shared, thread: t.thread().clone() }
    }
    /// Asks for a message at the next refresh.
    pub fn arm(&self) {
        self.shared.armed.store(true, Release);
        self.thread.unpark();
    }
    /// When the screen was last refreshed, once.
    pub fn take(&self) -> Option<Instant> {
        self.shared.shown.lock().unwrap().take()
    }
}

impl Drop for Pacer {
    fn drop(&mut self) {
        self.shared.quit.store(true, Release);
        self.thread.unpark();
    }
}

/// Device name and refresh rate.
unsafe fn describe(m: HMONITOR) -> ([u16; 32], u32) {
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO);
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        let ok = EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0;
        // 0 and 1 stand for "whatever the hardware does".
        let hz = if ok && mode.dmDisplayFrequency > 1 { mode.dmDisplayFrequency } else { 60 };
        (info.szDevice, hz)
    }
}

enum Source {
    /// The monitor's own vertical blank: right for every monitor, also when they differ.
    Driver { wait: WaitForBlank, adapter: u32, output: u32 },
    /// The desktop's composition.
    Desktop,
    Timer,
}

struct Blank {
    source: Source,
    period: Duration,
    last: Instant,
    /// Waits in a row that came back far too early: the source does not really wait.
    early: u32,
}

impl Blank {
    fn new(device: [u16; 32], period: Duration) -> Blank {
        let mut open = D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME { DeviceName: device, ..Default::default() };
        // Looked up by hand, because Wine does not have it.
        let wait = unsafe { GetProcAddress(GetModuleHandleW(w!("gdi32.dll")), s!("D3DKMTWaitForVerticalBlankEvent")) };
        let source = match wait {
            Some(f) if unsafe { D3DKMTOpenAdapterFromGdiDisplayName(&mut open) } == 0 => {
                Source::Driver { wait: unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, WaitForBlank>(f) }, adapter: open.hAdapter, output: open.VidPnSourceId }
            }
            _ => Source::Desktop,
        };
        Blank { source, period, last: Instant::now(), early: 0 }
    }

    fn wait(&mut self) -> Instant {
        loop {
            let before = self.last;
            let ok = match self.source {
                Source::Driver { wait, adapter, output } => unsafe {
                    wait(&D3DKMT_WAITFORVERTICALBLANKEVENT { hAdapter: adapter, hDevice: 0, VidPnSourceId: output }) == 0
                },
                Source::Desktop => unsafe { DwmFlush() == 0 },
                Source::Timer => {
                    // Keeps the beat from the last refresh on.
                    let p = self.period.as_secs_f64();
                    let n = (before.elapsed().as_secs_f64() / p).floor() + 1.0;
                    std::thread::sleep((before + Duration::from_secs_f64(n * p)).saturating_duration_since(Instant::now()));
                    self.last = before + Duration::from_secs_f64(n * p);
                    return self.last;
                }
            };
            self.last = Instant::now();
            let early = self.last - before < self.period / 4;
            self.early = if early { self.early + 1 } else { 0 };
            if ok && !early {
                return self.last;
            }
            if !ok || self.early > 2 {
                self.early = 0;
                self.source = match self.source {
                    Source::Driver { .. } => Source::Desktop,
                    _ => Source::Timer,
                };
            }
        }
    }
}

impl Drop for Blank {
    fn drop(&mut self) {
        if let Source::Driver { adapter, .. } = self.source {
            unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter }) };
        }
    }
}

/// Wakes the message loop at an exact moment; plain timeouts are only good to 15 ms.
pub struct Alarm(HANDLE);

impl Alarm {
    pub fn new() -> Alarm {
        const HIGH_RESOLUTION: u32 = 2; // from Windows 10 1803 on
        unsafe {
            let access = TIMER_ALL_ACCESS;
            let t = CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), HIGH_RESOLUTION, access);
            Alarm(if t.is_null() { CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, access) } else { t })
        }
    }
    pub fn set(&self, after: Duration) -> HANDLE {
        let due = -((after.as_nanos() / 100) as i64).max(1);
        unsafe { SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0) };
        self.0
    }
}
