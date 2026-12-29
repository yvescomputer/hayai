//! An app without a window or GPU, stepped by hand: for benchmarks and tests that need the whole path
//! from a signal to the list of draws.

use crate::{
    app::{AppEvent, handle, produce},
    base::Color,
    clock,
    driver::Driver,
    input::Input,
    reactive::{Scope, scope},
    render::*,
    scene::*,
    ui::{El, ui},
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, mpsc::{Receiver, Sender, channel}},
    time::{Duration, Instant},
};

/// What reached the renderer since the start.
#[derive(Default, Debug)]
pub struct Counts {
    pub uploads: Cell<u64>,
    pub patches: Cell<u64>,
    pub instances: Cell<u64>,
    pub bytes: Cell<u64>,
    /// Of the last frame.
    pub draws: Cell<u64>,
    pub layers: Cell<u64>,
}

struct Null(Rc<Counts>, u32);

fn add(c: &Cell<u64>, v: usize) {
    c.set(c.get() + v as u64);
}

impl Renderer for Null {
    fn attach(&mut self, _: WindowId, _: RawWindow, _: u32, _: u32) -> R<()> { Ok(()) }
    fn detach(&mut self, _: WindowId) {}
    fn resize(&mut self, _: WindowId, _: u32, _: u32) -> R<()> { Ok(()) }
    fn upload(&mut self, c: &Content) -> R<ContentId> {
        add(&self.0.uploads, 1);
        add(&self.0.instances, c.shapes.len() + c.glyphs.len());
        add(&self.0.bytes, size_of_val(&c.shapes[..]) + size_of_val(&c.glyphs[..]));
        self.1 += 1;
        Ok(ContentId(self.1))
    }
    fn release(&mut self, _: ContentId) {}
    fn patches(&self) -> bool { true }
    fn patch(&mut self, _: ContentId, p: Box<Patch>) -> R<()> {
        add(&self.0.patches, 1);
        add(&self.0.instances, p.shapes.len() + p.glyphs.len());
        add(&self.0.bytes, size_of_val(&p.shapes[..]) + size_of_val(&p.glyphs[..]));
        Ok(())
    }
    fn atlas(&mut self, _: Vec<AtlasUpload>) {}
    fn texture(&mut self, _: TextureId, _: &Texture) -> R<()> { Ok(()) }
    fn drop_texture(&mut self, _: TextureId) {}
    fn shader(&mut self, _: ShaderId, _: &Arc<str>) -> R<()> { Ok(()) }
    fn draw(&mut self, _: WindowId, f: &Frame, _: &mut dyn FnMut()) -> R<bool> {
        self.0.draws.set(f.runs.len() as u64);
        self.0.layers.set(f.layers.len() as u64);
        Ok(true)
    }
}

pub struct Headless {
    id: WindowId,
    driver: Driver,
    out: Sender<Commit>,
    events: Receiver<AppEvent>,
    pub counts: Rc<Counts>,
    now: Instant,
    _scope: Scope,
}

impl Headless {
    pub fn new(w: f32, h: f32, scale: f32, build: impl FnOnce() -> El) -> Headless {
        let (to_app, events) = channel();
        let (out, commits) = channel();
        let mut driver = Driver::new(commits, to_app, Instant::now());
        let counts = Rc::new(Counts::default());
        let (root, scope) = scope(build);
        let id = ui(|u| u.add_window(root.0));
        driver.open(id, RawWindow::Headless, Color::CLEAR);
        driver.set_renderer(Box::new(Null(counts.clone(), 0)), false).unwrap();
        driver.set_size(id, w, h, scale).unwrap();
        Headless { id, driver, out, events, counts, now: Instant::now(), _scope: scope }
    }
    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        self.driver.set_size(self.id, w, h, scale).unwrap();
    }
    /// Waits for the system fonts that text needs.
    pub fn wait_fonts(&mut self) {
        while ui(|u| u.text.settle_fonts()) {
            crate::ui::fonts_changed();
            self.update();
            self.apply();
        }
    }
    pub fn input(&mut self, i: Input) {
        self.driver.input(self.id, i);
    }
    /// The app thread's part: events, effects, layout, painting. Returns whether anything changed.
    pub fn update(&mut self) -> bool {
        while let Ok(e) = self.events.try_recv() {
            handle(e);
        }
        produce(false, &mut false).is_some_and(|c| self.out.send(c).is_ok())
    }
    /// The render thread's first part: applying what the app sent.
    pub fn apply(&mut self) {
        self.driver.pump().unwrap();
    }
    /// The render thread's second part. Returns whether something was drawn or still moves, if only by
    /// less than can be seen. Time moves on by a 240th of a second, however long things really take.
    pub fn frame(&mut self) -> bool {
        self.driver.vsync(self.id, self.now);
        self.now += Duration::from_micros(4167);
        clock::hold(Some(self.now));
        let drew = self.driver.draw(self.id, &mut || ()).unwrap();
        clock::hold(None);
        drew || self.driver.unsettled(self.id)
    }
}

impl Drop for Headless {
    fn drop(&mut self) {
        ui(|u| u.remove_window(self.id));
    }
}
