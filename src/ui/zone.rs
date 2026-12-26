//! Title bars drawn by the app. The platform has to know where their parts are at all times: Windows asks for them
//! to show its snap layouts, and dragging works even while app code is busy.

use super::*;
use crate::{app::request, input::PointerButton};

/// What each window was last told.
#[derive(Default)]
pub(crate) struct Zones {
    nodes: Vec<NodeId>,
    pub(super) told: Vec<(WindowId, Vec<(Zone, [f32; 4])>)>,
}

impl El {
    /// Makes the element a part of the window's title bar, with everything the desktop does there. For windows with
    /// `decorations: false`. `Zone::Drag` goes on the bar itself: it moves the window, and a double click
    /// maximises it. Elements in it that can be clicked or focused keep working; mark others with `Zone::Content`.
    pub fn title_zone(self, z: Zone) -> El {
        ui(|u| {
            u.nodes[self.0 as usize].ext().zone = Some(z);
            u.zones.nodes.push(self.0);
        });
        let ask = move |r: fn(WindowId) -> Request| _ = self.window().map(|w| request(r(w)));
        match z {
            Zone::Content => self,
            Zone::Minimize => self.on_click(move || ask(Request::Minimize)),
            Zone::Maximize => self.on_click(move || ask(Request::ToggleMaximize)),
            Zone::Close => self.on_click(move || if let Some(w) = self.window() { crate::ui::handle_input(w, crate::input::Input::CloseRequest) }),
            // On Windows this never gets here.
            Zone::Drag => self.on_event(move |e| {
                let Event::Down(p) = e else { return false };
                let busy = ui(|u| u.window_of(self.0).is_some_and(|w| w.input.pressed.is_some()));
                if p.button != PointerButton::Left || busy {
                    return false;
                }
                ask(if p.clicks == 2 { Request::ToggleMaximize } else { Request::DragWindow });
                true
            }),
        }
    }
}

impl Ui {
    /// Tells the platform about title bars that moved or changed.
    pub(super) fn tell_zones(&mut self, commit: &mut Commit) {
        if self.zones.nodes.is_empty() {
            return;
        }
        let mut nodes = std::mem::take(&mut self.zones.nodes);
        nodes.retain(|n| self.n(*n).live && self.n(*n).ext.as_ref().is_some_and(|e| e.zone.is_some()));
        for w in 0..self.windows.len() {
            let (id, root) = (self.windows[w].id, self.windows[w].root);
            let mut out = vec![];
            for &n in &nodes {
                if self.window_of(n).is_some_and(|w| w.root == root) {
                    self.zones_in(n, true, &mut out);
                }
            }
            // Parts of the bar lie on top of it.
            out.sort_by_key(|z| z.0 != Zone::Drag);
            let old = self.zones.told.iter().position(|t| t.0 == id);
            if old.map_or(out.is_empty(), |o| self.zones.told[o].1 == out) {
                continue;
            }
            match old {
                Some(o) => self.zones.told[o].1 = out.clone(),
                None => self.zones.told.push((id, out.clone())),
            }
            commit.requests.push(Request::Zones(id, out));
        }
        let windows = &self.windows;
        self.zones.told.retain(|t| windows.iter().any(|w| w.id == t.0));
        self.zones.nodes = nodes;
    }

    fn zones_in(&self, id: NodeId, top: bool, out: &mut Vec<(Zone, [f32; 4])>) {
        let n = self.n(id);
        if n.st.away() {
            return;
        }
        let ext = n.ext.as_ref();
        let own = ext.and_then(|e| e.zone);
        if !top && own.is_some() {
            return; // comes on its own
        }
        let takes = ext.is_some_and(|e| e.on_click.is_some() || e.focusable || e.widget.is_some() || !e.on_event.is_empty());
        if let Some(z) = own.or(takes.then_some(Zone::Content)) {
            let b = self.bounds(id);
            out.push((z, [b.x, b.y, b.x + b.w, b.y + b.h]));
            if z != Zone::Drag {
                return;
            }
        }
        for &c in &n.children {
            self.zones_in(c, false, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::WindowOptions, testing::TestApp};

    #[test]
    fn the_platform_knows_the_title_bar() {
        let wide = signal(false);
        let search = row().size(100.0, 24.0).focusable();
        let close = row().size(46.0, 32.0).title_zone(Zone::Close);
        let bar = row().h(32.0).align(Align::Center).title_zone(Zone::Drag).children([
            text("Title").w(move || if wide.get() { 80.0 } else { 50.0 }), search, col().grow(), row().size(46.0, 32.0).title_zone(Zone::Maximize), close,
        ]);
        let root = col().child(bar);
        let zones = |c: &Commit| c.requests.iter().find_map(|r| if let Request::Zones(_, z) = r { Some(z.clone()) } else { None });
        let c = super::super::tests::show(root, 400.0, 300.0);
        assert_eq!(zones(&c).unwrap(), [
            (Zone::Drag, [0.0, 0.0, 400.0, 32.0]), (Zone::Close, [354.0, 0.0, 400.0, 32.0]),
            (Zone::Content, [50.0, 4.0, 150.0, 28.0]), (Zone::Maximize, [308.0, 0.0, 354.0, 32.0]),
        ]);
        assert_eq!(zones(&super::super::tests::commit()), None, "told once");
        wide.set(true);
        crate::reactive::flush();
        assert_eq!(zones(&super::super::tests::commit()).unwrap()[2].1[0], 80.0);
    }

    #[test]
    fn close_asks_the_app_first() {
        let asked = Rc::new(std::cell::Cell::new(0));
        let a = asked.clone();
        let mut app = TestApp::with(WindowOptions { width: 300, height: 200, ..Default::default() }, 1.0, move || {
            col().on_event(move |e| {
                a.set(a.get() + matches!(e, Event::CloseRequest) as i32);
                matches!(e, Event::CloseRequest)
            }).child(row().h(32.0).title_zone(Zone::Drag).child(row().size(46.0, 32.0).title_zone(Zone::Close)))
        });
        app.click_at(10.0, 10.0);
        assert_eq!((asked.get(), app.windows().len()), (1, 1));
    }
}
