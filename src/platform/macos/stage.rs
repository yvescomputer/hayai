//! Real glass and real controls between Hayai's own pictures.
//!
//! The window's view shows level 0. For every further level there are, from back to front: a container for
//! that level's glass, a plain view for its controls, and a Metal layer just big enough for what Hayai draws there.

use super::native;
use crate::{
    render::{Frame, Scissor, SystemItem, levels::Level, metal::Stage},
    scene::{LayerId, NativeGlass, System, WindowId},
};
use objc2::{MainThreadMarker, MainThreadOnly, available, define_class, msg_send, rc::Retained};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CAMetalLayer, CATransaction};
use rustc_hash::FxHashMap;
use std::cell::RefCell;

define_class!(
    /// Just holds others, with y counted from the top like everywhere in Hayai.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "HayaiHolder"]
    struct Holder;
    unsafe impl NSObjectProtocol for Holder {}
    impl Holder {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

fn holder(mtm: MainThreadMarker) -> Retained<NSView> {
    let h: Retained<Holder> = unsafe { msg_send![Holder::alloc(mtm), initWithFrame: NSRect::ZERO] };
    h.into_super()
}

struct LevelViews {
    /// The system's container, and the view in it that takes the glass. Before macOS 26 both are the same plain view.
    container: Retained<NSView>,
    glass: Retained<NSView>,
    controls: Retained<NSView>,
    metal: Retained<NSView>,
    layer: Retained<CAMetalLayer>,
    area: Scissor,
    merge: f32,
    size: NSSize,
}

struct Item {
    view: Retained<NSView>,
    /// Cuts the view off where it leaves the area it scrolls in.
    clip: Option<Retained<NSView>>,
    level: usize,
    shown: Option<Look>,
    gone: bool,
    seen: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct Look {
    rect: [f64; 4],
    cut: Option<[f64; 4]>,
    radius: f32,
    opacity: f32,
    glass: Option<NativeGlass>,
    dark: Option<bool>,
}

struct Window {
    root: Retained<NSView>,
    levels: Vec<LevelViews>,
    items: FxHashMap<LayerId, Item>,
    /// Controls from front to back, with what Hayai draws on top of them. In points.
    controls: Vec<(Retained<NSView>, Vec<NSRect>)>,
    /// Pictures and window size have to change together until this is off.
    in_step: bool,
}

thread_local!(static WINDOWS: RefCell<FxHashMap<WindowId, Window>> = RefCell::default());

pub(super) fn add(id: WindowId, root: Retained<NSView>) {
    let w = Window { root, levels: vec![], items: Default::default(), controls: vec![], in_step: true };
    WINDOWS.with(|s| s.borrow_mut().insert(id, w));
}
pub(super) fn remove(id: WindowId) {
    let w = WINDOWS.with(|s| s.borrow_mut().remove(&id));
    drop(w);
}
pub(super) fn set_in_step(id: WindowId, on: bool) {
    WINDOWS.with(|s| _ = s.borrow_mut().get_mut(&id).map(|w| w.in_step = on));
}

/// The real control at a point of the window's view, unless Hayai draws something over it.
pub(super) fn control_at(id: WindowId, p: NSPoint) -> Option<Retained<NSView>> {
    let (root, views) = WINDOWS.with(|s| {
        let s = s.try_borrow().ok()?;
        let w = s.get(&id)?;
        let hits = w.controls.iter().filter(|(_, over)| !over.iter().any(|r| within(r, p))).map(|c| c.0.clone()).collect::<Vec<_>>();
        Some((w.root.clone(), hits))
    })?;
    views.into_iter().find_map(|v| {
        let parent = unsafe { v.superview() }?;
        v.hitTest(parent.convertPoint_fromView(p, Some(&root)))
    })
}

fn within(r: &NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.y >= r.origin.y && p.x < r.origin.x + r.size.width && p.y < r.origin.y + r.size.height
}
fn rect([x0, y0, x1, y1]: [f64; 4]) -> NSRect {
    NSRect::new(NSPoint::new(x0, y0), NSSize::new(x1 - x0, y1 - y0))
}

/// Whether this system has Liquid Glass. `HAYAI_OLD_GLASS` shows what the ones before it get.
pub(super) fn liquid() -> bool {
    available!(macos = 26.0) && std::env::var_os("HAYAI_OLD_GLASS").is_none()
}

pub(super) struct Views;

impl Stage for Views {
    fn resizing(&self, id: WindowId) -> bool {
        super::PRETEND.with(|p| p.get()) || WINDOWS.with(|s| s.borrow().get(&id).is_some_and(|w| w.in_step))
    }

    fn arrange(&mut self, id: WindowId, f: &Frame, levels: &[Level]) -> (Vec<(Retained<CAMetalLayer>, Scissor)>, bool) {
        let mtm = MainThreadMarker::new().expect("the renderer runs on the main thread");
        // Views of the app may do anything when they are made, so that happens before the stage is in use.
        native::make(f.system.iter().filter_map(|s| if let System::View(v) = s.kind { Some(v) } else { None }), mtm);
        WINDOWS.with(|s| {
            let mut s = s.borrow_mut();
            let Some(w) = s.get_mut(&id) else { return (vec![], false) };
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            let r = w.arrange(f, levels, mtm);
            CATransaction::commit();
            r
        })
    }
}

impl Window {
    fn arrange(&mut self, f: &Frame, levels: &[Level], mtm: MainThreadMarker) -> (Vec<(Retained<CAMetalLayer>, Scissor)>, bool) {
        let scale = self.root.window().map_or(1.0, |w| w.backingScaleFactor());
        let full = self.root.bounds();
        let mut moved = false;
        while self.levels.len() + 1 < levels.len() {
            self.levels.push(LevelViews::new(&self.root, mtm));
            moved = true;
        }
        let stamp = self.items.values().map(|i| i.seen).max().unwrap_or(0) + 1;
        self.controls.clear();
        let mut out = vec![];
        for (n, v) in self.levels.iter_mut().enumerate() {
            let Some(level) = levels.get(n + 1) else {
                for v in [&v.container, &v.controls, &v.metal] {
                    v.setHidden(true);
                }
                v.area = [0; 4];
                continue;
            };
            moved |= v.fit(level, full, scale);
            out.push((v.layer.clone(), v.area));
            let over: Vec<NSRect> = levels[n + 1..].iter().flat_map(|l| l.taken()).map(|a| rect(a.map(|v| v as f64 / scale))).collect();
            let mut merge = 0.0f32;
            for s in level.items.iter().map(|i| &f.system[*i]) {
                if let System::Glass(g) = s.kind {
                    merge = merge.max(g.merge);
                }
                let item = self.items.entry(s.layer).or_insert_with(|| Item { view: view(s, mtm), clip: None, level: usize::MAX, shown: None, gone: false, seen: 0 });
                item.seen = stamp;
                moved |= item.show(s, n, v, scale, mtm);
                if matches!(s.kind, System::View(_)) {
                    self.controls.insert(0, (item.view.clone(), over.clone()));
                }
            }
            if v.merge != merge {
                v.merge = merge;
                if let Some(c) = v.container.downcast_ref::<NSGlassEffectContainerView>() {
                    c.setSpacing(merge as f64);
                }
            }
        }
        self.items.retain(|_, i| {
            if i.seen != stamp {
                i.clip.as_ref().unwrap_or(&i.view).removeFromSuperview();
                moved = true;
            }
            i.seen == stamp
        });
        (out, moved)
    }
}

impl LevelViews {
    fn new(root: &NSView, mtm: MainThreadMarker) -> LevelViews {
        let glass = holder(mtm);
        let container = if liquid() {
            let c = NSGlassEffectContainerView::new(mtm);
            c.setContentView(Some(&glass));
            c.setSpacing(0.0);
            c.into_super()
        } else {
            glass.clone()
        };
        let (controls, metal, layer) = (holder(mtm), holder(mtm), CAMetalLayer::new());
        layer.setOpaque(false);
        super::set_up_layer(&layer);
        metal.setLayer(Some(&layer));
        metal.setWantsLayer(true);
        for v in [&container, &controls, &metal] {
            root.addSubview(v);
        }
        LevelViews { container, glass, controls, metal, layer, area: [0; 4], merge: 0.0, size: NSSize::ZERO }
    }

    /// Makes room for what this level shows. Areas grow in steps and shrink rarely, so scrolling changes nothing here.
    fn fit(&mut self, level: &Level, full: NSRect, scale: f64) -> bool {
        const STEP: i32 = 64;
        let mut moved = false;
        if self.size != full.size {
            self.size = full.size;
            for v in [&self.container, &self.glass, &self.controls] {
                v.setFrame(full);
            }
            moved = true;
        }
        let end = [(full.size.width * scale).round() as i32, (full.size.height * scale).round() as i32];
        let [x0, y0, x1, y1] = level.area;
        let need = if x0 < x1 && y0 < y1 {
            [
                (x0.floor() as i32).div_euclid(STEP).max(0) * STEP, (y0.floor() as i32).div_euclid(STEP).max(0) * STEP,
                ((x1.ceil() as i32 + STEP - 1) / STEP * STEP).min(end[0]), ((y1.ceil() as i32 + STEP - 1) / STEP * STEP).min(end[1]),
            ]
        } else {
            [0; 4]
        };
        let a = self.area;
        let size = |a: Scissor| (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64;
        let fits = a[0] <= need[0] && a[1] <= need[1] && a[2] >= need[2] && a[3] >= need[3] && a[2] <= end[0] && a[3] <= end[1];
        if need != a && !(fits && size(a) <= size(need) * 2 && size(need) > 0) {
            self.area = need;
            self.metal.setFrame(rect(need.map(|v| v as f64 / scale)));
            self.layer.setDrawableSize(NSSize::new((need[2] - need[0]).max(1) as f64, (need[3] - need[1]).max(1) as f64));
            moved = true;
        }
        self.layer.setContentsScale(scale);
        let hide = [(&self.container, level.items.is_empty()), (&self.controls, level.items.is_empty()), (&self.metal, size(self.area) == 0)];
        for (v, hidden) in hide {
            if v.isHidden() != hidden {
                v.setHidden(hidden);
                moved = true;
            }
        }
        moved
    }
}

/// The view for something new on screen.
fn view(s: &SystemItem, mtm: MainThreadMarker) -> Retained<NSView> {
    match s.kind {
        System::View(id) => native::view(id).unwrap_or_else(|| holder(mtm)),
        System::Glass(_) if liquid() => NSGlassEffectView::new(mtm).into_super(),
        System::Glass(_) => {
            let v = NSVisualEffectView::new(mtm);
            v.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
            v.setMaterial(NSVisualEffectMaterial::HUDWindow);
            v.setState(NSVisualEffectState::Active);
            v.setWantsLayer(true);
            v.into_super()
        }
    }
}

impl Item {
    fn show(&mut self, s: &SystemItem, level: usize, to: &LevelViews, scale: f64, mtm: MainThreadMarker) -> bool {
        let r = s.rect.map(|v| v as f64 / scale);
        let c = s.scissor.map(|v| v as f64 / scale);
        let cut = (r[0] < c[0] || r[1] < c[1] || r[2] > c[2] || r[3] > c[3]).then(|| {
            let c = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
            [c[0], c[1], c[2].max(c[0]), c[3].max(c[1])]
        });
        let glass = if let System::Glass(g) = s.kind { Some(g) } else { None };
        // Scrolled out of sight: it only has to go away once, wherever it moves then.
        let gone = cut.is_some_and(|c| c[0] >= c[2] || c[1] >= c[3]);
        if gone && self.gone {
            return false;
        }
        if gone != self.gone {
            self.gone = gone;
            self.clip.as_ref().unwrap_or(&self.view).setHidden(gone);
            if gone {
                self.shown = None;
                return true;
            }
        }
        let look = Look { rect: r, cut, radius: s.radius, opacity: s.opacity, glass, dark: s.dark };
        if self.shown == Some(look) && self.level == level {
            return false;
        }
        let old = self.shown.replace(look);
        let changed = |f: &dyn Fn(&Look) -> bool| old.as_ref().is_none_or(f);
        if std::mem::replace(&mut self.level, level) != level || changed(&|o| o.cut.is_some() != cut.is_some()) {
            self.view.removeFromSuperview();
            if let Some(c) = self.clip.take() {
                c.removeFromSuperview();
            }
            // Glass that is cut off cannot be in the container: it would escape the cut.
            let parent = if glass.is_some() && cut.is_none() { &to.glass } else { &to.controls };
            if cut.is_some() {
                let c = holder(mtm);
                c.setClipsToBounds(true);
                c.addSubview(&self.view);
                // Controls lie on glass, so glass goes below them.
                let order = if glass.is_some() { NSWindowOrderingMode::Below } else { NSWindowOrderingMode::Above };
                parent.addSubview_positioned_relativeTo(&c, order, None);
                self.clip = Some(c);
            } else {
                parent.addSubview(&self.view);
            }
        }
        match (&self.clip, cut) {
            (Some(c), Some(k)) => {
                c.setFrame(rect(k));
                self.view.setFrame(rect([r[0] - k[0], r[1] - k[1], r[2] - k[0], r[3] - k[1]]));
            }
            _ => self.view.setFrame(rect(r)),
        }
        if changed(&|o| o.opacity != s.opacity) {
            self.view.setAlphaValue(s.opacity as f64);
        }
        if changed(&|o| o.dark != s.dark) && glass.is_some() {
            let name = s.dark.map(|d| unsafe { if d { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } });
            self.view.setAppearance(name.and_then(NSAppearance::appearanceNamed).as_deref());
        }
        let radius = s.radius as f64 / scale;
        if let Some(g) = self.view.downcast_ref::<NSGlassEffectView>() {
            g.setCornerRadius(radius);
            if changed(&|o| o.glass != glass) {
                let n = glass.unwrap_or_default();
                g.setStyle(if n.clear { NSGlassEffectViewStyle::Clear } else { NSGlassEffectViewStyle::Regular });
                g.setTintColor(n.tint.map(super::color).as_deref());
            }
        } else if let Some(l) = self.view.layer().filter(|_| glass.is_some()) {
            l.setCornerRadius(radius);
            l.setMasksToBounds(true);
        }
        true
    }
}
