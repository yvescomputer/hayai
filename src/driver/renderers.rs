//! Who draws. The CPU can right away, so it shows the first pictures while the GPU gets ready on a thread of its own.
//! It also steps in when a renderer fails, which happens when a driver is updated or crashes, or a graphics card is
//! unplugged: everything on the GPU is lost then, and the app sends it again.

use super::*;
use std::sync::mpsc::{SyncSender, sync_channel};

/// Makes a renderer that is ready at once.
pub(crate) type StandIn = Box<dyn Fn() -> Box<dyn Renderer>>;
/// Makes the one that is to do the work. It takes its time.
pub(crate) type MakeGpu = fn() -> R<Box<dyn Renderer + Send>>;

/// A graphics driver that fails this often within a minute is left alone.
const TOO_OFTEN: usize = 3;

/// The GPU while it is getting ready.
struct Setup(Receiver<R<Box<dyn Renderer + Send>>>);
impl Setup {
    fn start(make: MakeGpu, wake: Wake, first: Receiver<()>, wait: Duration) -> Setup {
        let (out, back) = sync_channel(1);
        std::thread::Builder::new().name("gpu-init".into()).spawn(move || {
            _ = first.recv_timeout(wait);
            _ = out.send(make());
            drop(out);
            wake.wake();
            #[cfg(target_os = "linux")]
            {
                // When this thread ends, NVIDIA's driver tidies up for 10 to 20 ms and lets nobody else in. Right now the
                // window would wait for that.
                std::thread::sleep(Duration::from_secs(2));
                #[cfg(target_env = "gnu")]
                crate::platform::glibc::trim();
            }
        }).expect("could not start a thread");
        Setup(back)
    }
}
impl Drop for Setup {
    /// Drivers crash if the app ends in the middle of this.
    fn drop(&mut self) {
        _ = self.0.recv_timeout(Duration::from_secs(3));
    }
}

#[derive(Default)]
pub(super) struct Renderers {
    stand_in: Option<StandIn>,
    gpu: Option<(MakeGpu, Wake)>,
    setup: Option<Setup>,
    /// Its end tells the setup that the first picture is up.
    pub shown: Option<SyncSender<()>>,
    failed: Vec<Instant>,
}

impl Driver {
    /// Starts drawing. HAYAI_RENDERER picks one of them: "cpu" or "gpu".
    pub fn start(&mut self, stand_in: Option<StandIn>, gpu: MakeGpu, wake: Wake) -> R<()> {
        let only = std::env::var("HAYAI_RENDERER").unwrap_or_default();
        self.by.stand_in = stand_in.filter(|_| only != "gpu");
        self.by.gpu = (only != "cpu").then_some((gpu, wake));
        if let Some(s) = &self.by.stand_in {
            let s = s();
            self.set_renderer(s, self.by.gpu.is_some())?;
        }
        self.get_gpu_ready();
        Ok(())
    }

    fn get_gpu_ready(&mut self) {
        let Some((make, wake)) = self.by.gpu.clone() else { return };
        // Loading a driver holds a lock in Linux' C library that every new thread needs, so it waits for the first
        // picture, but not for long.
        let wait = Duration::from_millis(if cfg!(target_os = "linux") && self.by.stand_in.is_some() { 10 } else { 0 });
        let (shown, first) = sync_channel(1);
        self.by.shown = Some(shown);
        self.by.setup = Some(Setup::start(make, wake, first, wait));
    }

    /// Lets the GPU take over from the CPU as soon as it is ready. Without a usable one, the CPU goes on.
    pub fn check_gpu(&mut self) -> R<()> {
        let Some(s) = &self.by.setup else { return Ok(()) };
        let got = match s.0.try_recv() {
            Ok(g) => g,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => Err("its setup crashed".into()),
        };
        self.by.setup = None;
        self.step("GPU ready");
        match got.and_then(|g| self.set_renderer(g, false)) {
            Ok(()) => self.step("swapchain ready"),
            Err(e) if self.by.stand_in.is_some() => {
                eprintln!("hayai: drawing without the GPU: {e}");
                self.keep_renderer();
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// Hands drawing to `r`, together with everything on screen. With `temporary`, copies are kept
    /// so another renderer can take over later. If `r` cannot draw to the windows, nothing changes.
    pub fn set_renderer(&mut self, mut r: Box<dyn Renderer>, temporary: bool) -> R<()> {
        self.retire();
        for w in self.windows.iter().filter(|w| w.physical.0 > 0) {
            r.attach(w.id, w.raw, w.physical.0, w.physical.1)?;
        }
        for (id, s) in &self.kept_shaders {
            _ = r.shader(*id, s);
        }
        for (id, t) in &self.kept_textures {
            _ = r.texture(*id, t);
        }
        r.atlas(self.kept_atlas.clone());
        let ids = self.layers.iter().map(|l| l.as_ref()?.content.as_ref()?.cpu.as_ref().map(|c| r.upload(c)).transpose().transpose()).map(Option::transpose);
        let ids: Vec<Option<ContentId>> = ids.collect::<R<_>>()?;
        for (l, id) in self.layers.iter_mut().zip(ids) {
            let Some(s) = l.as_mut().and_then(|l| l.content.as_mut()) else { continue };
            s.id = id;
        }
        self.retired = self.renderer.replace(r);
        self.temporary = temporary;
        for w in &mut self.windows {
            w.attached = w.physical.0 > 0;
            w.dirty = true;
            w.replaced_at = self.retired.is_some().then_some(w.stats.frames);
            (w.known, w.roomy) = (false, false);
        }
        if !temporary {
            self.forget_copies();
        }
        Ok(())
    }

    /// No other renderer will come: the stand-in is the real one.
    fn keep_renderer(&mut self) {
        self.temporary = false;
        self.forget_copies();
    }

    fn forget_copies(&mut self) {
        self.kept_atlas = vec![];
        self.kept_textures.clear();
        self.kept_shaders.clear();
        let patches = self.renderer.as_ref().is_some_and(|r| r.patches());
        for s in self.layers.iter_mut().flatten().filter_map(|l| l.content.as_mut()) {
            if patches || s.cpu.as_ref().is_some_and(|c| !c.changing) {
                s.cpu = None;
            }
        }
    }

    /// Ends the renderer before this one.
    pub(super) fn retire(&mut self) {
        if let Some(mut old) = self.retired.take() {
            old.finish();
            self.windows.iter().for_each(|w| old.detach(w.id));
        }
    }

    /// If something the renderer was asked to do went wrong, another one starts over. Fails if there is none, or if the
    /// stand-in itself failed: then the desktop is gone.
    pub(super) fn repair(&mut self) -> R<()> {
        let Some(e) = self.broken.take() else { return Ok(()) };
        let (Some(new), false) = (&self.by.stand_in, self.temporary || self.by.gpu.is_none()) else { return Err(e) };
        let mut new = new();
        eprintln!("hayai: the graphics driver failed, everything is drawn anew: {e}");
        (self.renderer, self.retired) = (None, None);
        for w in self.windows.iter_mut().filter(|w| w.physical.0 > 0) {
            new.attach(w.id, w.raw, w.physical.0, w.physical.1)?;
            // Not drawn before the app has sent everything again.
            w.serial += 1;
            (w.attached, w.laid_out, w.least, w.waiting, w.known, w.roomy, w.replaced_at) = (true, 0, w.serial, false, false, false, None);
        }
        self.renderer = Some(new);
        for s in self.layers.iter_mut().flatten().filter_map(|l| l.content.as_mut()) {
            (s.id, s.cpu) = (None, None);
        }
        _ = self.app.send(AppEvent::Lost);
        for w in self.windows.iter().filter(|w| w.serial > 0) {
            _ = self.app.send(AppEvent::Resize { window: w.id, w: w.size.0, h: w.size.1, scale: w.scale, serial: w.serial });
        }
        let now = now();
        self.by.failed.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(60));
        self.by.failed.push(now);
        self.temporary = self.by.failed.len() < TOO_OFTEN;
        if self.temporary {
            self.get_gpu_ready();
        } else {
            eprintln!("hayai: that happens too often, drawing goes on without the GPU");
            self.by.gpu = None;
        }
        Ok(())
    }

    /// What a renderer returned, or nothing if it failed. `repair` has to follow.
    pub(super) fn or_broken<T>(broken: &mut Option<String>, r: R<T>) -> Option<T> {
        r.map_err(|e| _ = broken.get_or_insert(e)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{*, app::WindowOptions, render::soft::Soft, testing::TestApp};
    use std::{cell::Cell, rc::Rc};

    /// Works until it was asked for something `left` times.
    struct Fragile(Soft, Rc<Cell<i32>>);
    impl Fragile {
        fn asked(&self) -> R<()> {
            self.1.set(self.1.get() - 1);
            if self.1.get() < 0 { Err("out of order, for a test".into()) } else { Ok(()) }
        }
    }
    impl Renderer for Fragile {
        fn attach(&mut self, id: WindowId, raw: RawWindow, w: u32, h: u32) -> R<()> {
            self.asked()?;
            self.0.attach(id, raw, w, h)
        }
        fn detach(&mut self, id: WindowId) {
            self.0.detach(id)
        }
        fn resize(&mut self, id: WindowId, w: u32, h: u32) -> R<()> {
            self.asked()?;
            self.0.resize(id, w, h)
        }
        fn upload(&mut self, c: &Content) -> R<ContentId> {
            self.asked()?;
            self.0.upload(c)
        }
        fn release(&mut self, c: ContentId) {
            self.0.release(c)
        }
        fn atlas(&mut self, u: Vec<AtlasUpload>) {
            self.0.atlas(u)
        }
        fn texture(&mut self, id: TextureId, t: &Texture) -> R<()> {
            self.0.texture(id, t)
        }
        fn drop_texture(&mut self, id: TextureId) {
            self.0.drop_texture(id)
        }
        fn shader(&mut self, id: ShaderId, s: &Arc<str>) -> R<()> {
            self.0.shader(id, s)
        }
        fn draw(&mut self, id: WindowId, f: &Frame, before: &mut dyn FnMut()) -> R<bool> {
            self.asked()?;
            self.0.draw(id, f, before)
        }
        fn read(&mut self, id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
            self.0.read(id)
        }
    }

    /// Something of everything that a renderer keeps, changing as the app runs.
    fn run(calls: i32) -> (testing::Picture, bool) {
        let left = Rc::new(Cell::new(i32::MAX));
        let n = signal(0);
        let small: Vec<u8> = (0..20 * 20 * 4).map(|i| if i % 4 == 3 { 255 } else { (i * 7) as u8 }).collect();
        let large: Vec<u8> = (0..600 * 600 * 4).map(|i| if i % 4 == 3 { 255 } else { (i / 9000) as u8 }).collect();
        let options = WindowOptions { width: 420, height: 320, ..Default::default() };
        let mut app = TestApp::with_renderer(options, 1.0, Box::new(Fragile(Soft::new(), left.clone())), move || {
            row().fill().children([
                col().w(200.0).children([
                    text(move || format!("Number {}", n.get())),
                    text("L").font(150.0, 700.0),
                    icon("M4 12h16v2h-16z").size(24.0, 24.0),
                    icon("M4 4h16v16h-16z").size(290.0, 290.0),
                ]),
                col().children([
                    image(ImageSource::rgba(20, 20, small)).w(40.0).h(40.0),
                    image(ImageSource::rgba(600, 600, large)).w(60.0).h(60.0),
                    canvas(move |c| c.fill(&Path::new().circle(80.0, 60.0, 50.0 + n.get() as f32), Fill::vertical(rgb(0xFF8800), rgb(0x0088FF)))).w(160.0).h(130.0),
                    list(50, 20.0, |i| text(format!("Row {i}"))).w(150.0).h(80.0),
                ]),
            ])
        });
        app.driver.by.stand_in = Some(Box::new(|| Box::new(Soft::new())));
        app.driver.by.gpu = Some((|| Err("there is no other".into()), Wake::new(|| ())));
        left.set(calls);
        app.settle();
        for _ in 0..8 {
            n.update(|n| *n += 1);
            app.update();
            app.driver.check_gpu().unwrap();
        }
        app.resize(400.0, 300.0, 1.0);
        n.update(|n| *n += 1);
        // A picture that was lost late is made smaller in the background once more.
        for _ in 0..3 {
            app.settle();
            app.wait_background();
        }
        app.settle();
        (app.picture(), left.get() < 0)
    }

    #[test]
    fn a_renderer_may_fail_at_any_time() {
        let (good, _) = run(i32::MAX);
        let mut n = 0;
        loop {
            n += 1;
            let (p, failed) = run(n);
            if !failed {
                break;
            }
            assert_eq!(p.difference(&good).max, 0, "after {n} calls");
        }
        assert!(n > 10, "{n}");
    }
}
