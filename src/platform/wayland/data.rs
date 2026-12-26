//! Clipboard, selected text (pasted with the middle button), and dragging things in and out.
//! Data goes through pipes, and the program at the other end may be slow, so helper threads do the waiting.

use super::{Qh, State, cursor::buffer};
use crate::{
    app::AppEvent,
    input::*,
    platform::linux_data::{FILES, Payload, TEXT, Want, card, dropped, helper, mark, pasted, read},
    scene::{DragData, WindowId},
};
use std::{os::fd::{AsFd, FromRawFd, OwnedFd}, sync::{Arc, Mutex}};
use wayland_client::{
    Connection, Dispatch, Proxy, delegate_noop, event_created_child,
    protocol::{wl_data_device, wl_data_device_manager::{self as manager, DndAction}, wl_data_offer, wl_data_source, wl_surface},
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1 as pmanager, zwp_primary_selection_device_v1 as pdevice, zwp_primary_selection_offer_v1 as poffer,
    zwp_primary_selection_source_v1 as psource,
};

/// The forms in which something is offered to this app.
type Kinds = Mutex<Vec<String>>;

/// Something another app offers, on the clipboard or as the current selection.
trait Offer: Proxy {
    fn receive(&self, kind: String, to: &OwnedFd);
    fn kinds(&self) -> Vec<String> {
        self.data::<Kinds>().map(|k| k.lock().unwrap().clone()).unwrap_or_default()
    }
    /// The first of `kinds` that is offered.
    fn pick(&self, kinds: &[&str]) -> Option<String> {
        let has = self.kinds();
        kinds.iter().find(|k| has.iter().any(|h| h == *k)).map(|k| k.to_string())
    }
}
impl Offer for wl_data_offer::WlDataOffer {
    fn receive(&self, kind: String, to: &OwnedFd) {
        self.receive(kind, to.as_fd());
    }
}
impl Offer for poffer::ZwpPrimarySelectionOfferV1 {
    fn receive(&self, kind: String, to: &OwnedFd) {
        self.receive(kind, to.as_fd());
    }
}

struct Drag {
    offer: wl_data_offer::WlDataOffer,
    window: Option<WindowId>,
    serial: u32,
    what: Dragged,
    accepted: bool,
}

#[derive(Default)]
pub(super) struct Data {
    pub device: Option<wl_data_device::WlDataDevice>,
    pub primary: Option<pdevice::ZwpPrimarySelectionDeviceV1>,
    clip: Option<wl_data_offer::WlDataOffer>,
    selected: Option<poffer::ZwpPrimarySelectionOfferV1>,
    /// What this app itself put there, so pasting it back needs no pipe.
    own_clip: Option<(wl_data_source::WlDataSource, Arc<Payload>)>,
    own_selected: Option<(psource::ZwpPrimarySelectionSourceV1, Arc<Payload>)>,
    drag: Option<Drag>,
    /// What is being dragged out, and the picture of it under the pointer.
    dragged: Option<(wl_data_source::WlDataSource, Option<wl_surface::WlSurface>)>,
}

/// Reads everything `offer` sends as `kind` on a helper thread, then calls `done` there. With nothing if it fails.
fn fetch(conn: &Connection, offer: &impl Offer, kind: String, done: impl FnOnce(Option<Vec<u8>>) + Send + 'static) {
    let mut p = [0; 2];
    if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return done(None);
    }
    let [from, to] = p.map(|f| unsafe { OwnedFd::from_raw_fd(f) });
    offer.receive(kind, &to);
    // The other app gets its end only now; ours must be closed, or the data would never end.
    _ = conn.flush();
    drop(to);
    helper(move || done(read(from)));
}

impl State {
    pub(super) fn copy(&mut self, p: Payload) {
        let (Some(m), Some(d)) = (&self.g.data, &self.data.device) else { return };
        let p = Arc::new(p);
        let s = m.create_data_source(&self.qh, p.clone());
        p.0.iter().flat_map(|p| &p.0).chain([&mark()]).for_each(|k| s.offer(k.to_string()));
        d.set_selection(Some(&s), self.serial);
        self.data.own_clip = Some((s, p));
    }
    pub(super) fn select(&mut self, text: &str) {
        let (Some(m), Some(d)) = (&self.g.primary, &self.data.primary) else { return };
        let p = Arc::new(Payload::text(text));
        let s = m.create_source(&self.qh, p.clone());
        TEXT.iter().chain([&mark()]).for_each(|k| s.offer(k.to_string()));
        d.set_selection(Some(&s), self.serial);
        self.data.own_selected = Some((s, p));
    }

    pub(super) fn paste(&mut self, id: WindowId, want: Want, selection: bool) {
        let kinds = want.kinds();
        let own = if selection { self.data.own_selected.as_ref().map(|o| &o.1) } else { self.data.own_clip.as_ref().map(|o| &o.1) };
        if let Some(o) = own {
            if let Some((k, b)) = o.pick(kinds) {
                self.push(Some(id), pasted(k, b.to_vec()));
            }
            return;
        }
        let app = self.app.clone();
        let done = |k: &str| {
            let k = k.to_string();
            move |b: Option<Vec<u8>>| if let Some(b) = b.filter(|b| !b.is_empty()) {
                _ = app.send(AppEvent::Input(id, pasted(&k, b)));
            }
        };
        if selection {
            if let Some((o, k)) = self.data.selected.as_ref().and_then(|o| Some((o, o.pick(kinds)?))) {
                let done = done(&k);
                fetch(&self.conn, o, k, done);
            }
        } else if let Some((o, k)) = self.data.clip.as_ref().and_then(|o| Some((o, o.pick(kinds)?))) {
            let done = done(&k);
            fetch(&self.conn, o, k, done);
        }
    }

    // ---- Dragging ----

    pub(super) fn start_drag(&mut self, id: WindowId, what: DragData) {
        let (Some(m), Some(d)) = (&self.g.data, &self.data.device) else { return };
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return };
        let p = Arc::new(Payload::dragged(&what));
        if p.0.is_empty() || self.held.is_empty() {
            return;
        }
        let s = m.create_data_source(&self.qh, p.clone());
        p.0.iter().flat_map(|p| &p.0).for_each(|k| s.offer(k.to_string()));
        if s.version() >= 3 {
            s.set_actions(DndAction::Copy | DndAction::Move);
        }
        let icon = self.g.shm.as_ref().and_then(|shm| {
            let scale = w.scale.ceil() as u32;
            let (side, pixels) = card(scale, what.files.len());
            let b = buffer(shm, &self.qh, side, side, &pixels, true)?;
            let s = self.g.compositor.create_surface(&self.qh, ());
            s.set_buffer_scale(scale as i32);
            Some((s, b))
        });
        d.start_drag(Some(&s), &w.surface, icon.as_ref().map(|i| &i.0), self.press_serial);
        let mut icon_surface = None;
        if let Some((s, b)) = icon {
            // A little to the side, so the pointer does not hide it.
            if s.version() >= 5 {
                s.offset(8, 8);
                s.attach(Some(&b), 0, 0);
            } else {
                s.attach(Some(&b), 8, 8);
            }
            s.damage_buffer(0, 0, i32::MAX, i32::MAX);
            s.commit();
            icon_surface = Some(s);
        }
        if let Some((_, Some(old))) = self.data.dragged.replace((s, icon_surface)) {
            old.destroy();
        }
        self.pointer_gone(id);
    }

    pub(super) fn accept_drag(&mut self, yes: bool) {
        let Some(d) = &mut self.data.drag else { return };
        d.accepted = yes;
        let kind = if d.what.files { d.offer.pick(&[FILES]) } else { d.offer.pick(&TEXT) };
        d.offer.accept(d.serial, kind.filter(|_| yes));
        if d.offer.version() >= 3 {
            let a = if yes { DndAction::Copy } else { DndAction::None };
            d.offer.set_actions(a, a);
        }
    }

    fn drop_here(&mut self, d: Drag) {
        let kind = if d.what.files { d.offer.pick(&[FILES]) } else { d.offer.pick(&TEXT) };
        let (Some(id), Some(kind), true) = (d.window, kind, d.accepted) else {
            d.offer.destroy();
            self.push(d.window, Input::DragOver(None));
            return;
        };
        let (app, conn, offer, files) = (self.app.clone(), self.conn.clone(), d.offer.clone(), d.what.files);
        fetch(&self.conn, &d.offer, kind, move |b| {
            let got = b.is_some();
            let input = b.map_or(Input::DragOver(None), |b| dropped(files, b));
            _ = app.send(AppEvent::Input(id, input));
            if got && offer.version() >= 3 {
                offer.finish();
            }
            offer.destroy();
            _ = conn.flush();
        });
    }
}

// ---- Events ----

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(s: &mut Self, _: &wl_data_device::WlDataDevice, e: wl_data_device::Event, _: &(), _: &Connection, _: &Qh) {
        use wl_data_device::Event as E;
        match e {
            E::Selection { id } => {
                // The desktop may not have taken what this app copied, or another app was faster.
                s.data.own_clip.take_if(|_| id.as_ref().is_some_and(|o| o.pick(&[mark()]).is_none()));
                if let Some(old) = std::mem::replace(&mut s.data.clip, id) {
                    old.destroy();
                }
            }
            E::Enter { serial, surface, x, y, id: Some(offer) } => {
                let window = s.surface_window(&surface);
                let what = Dragged { files: offer.pick(&[FILES]).is_some(), text: offer.pick(&TEXT).is_some() };
                s.data.drag = Some(Drag { offer, window, serial, what, accepted: false });
                s.push(window, Input::Pointer(Some((x as f32, y as f32))));
                s.push(window, Input::DragOver(Some(what)));
            }
            E::Motion { x, y, .. } => {
                let Some(d) = &s.data.drag else { return };
                let (window, what) = (d.window, d.what);
                s.push(window, Input::Pointer(Some((x as f32, y as f32))));
                s.push(window, Input::DragOver(Some(what)));
            }
            E::Leave => {
                if let Some(d) = s.data.drag.take() {
                    d.offer.destroy();
                    s.push(d.window, Input::DragOver(None));
                    s.push(d.window, Input::Pointer(None));
                }
            }
            E::Drop => {
                if let Some(d) = s.data.drag.take() {
                    s.drop_here(d);
                }
            }
            _ => {}
        }
    }
    event_created_child!(State, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Kinds::default()),
    ]);
}
impl Dispatch<wl_data_offer::WlDataOffer, Kinds> for State {
    fn event(_: &mut Self, _: &wl_data_offer::WlDataOffer, e: wl_data_offer::Event, kinds: &Kinds, _: &Connection, _: &Qh) {
        if let wl_data_offer::Event::Offer { mime_type } = e {
            kinds.lock().unwrap().push(mime_type);
        }
    }
}
impl Dispatch<wl_data_source::WlDataSource, Arc<Payload>> for State {
    fn event(s: &mut Self, src: &wl_data_source::WlDataSource, e: wl_data_source::Event, p: &Arc<Payload>, _: &Connection, _: &Qh) {
        use wl_data_source::Event as E;
        match e {
            E::Send { mime_type, fd } => p.send(&mime_type, fd),
            // Another app copied something, or a drag is over.
            E::Cancelled | E::DndFinished => {
                src.destroy();
                if s.data.own_clip.as_ref().is_some_and(|o| o.0 == *src) {
                    s.data.own_clip = None;
                } else if let Some((_, Some(i))) = s.data.dragged.take_if(|d| d.0 == *src) {
                    i.destroy();
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<pdevice::ZwpPrimarySelectionDeviceV1, ()> for State {
    fn event(s: &mut Self, _: &pdevice::ZwpPrimarySelectionDeviceV1, e: pdevice::Event, _: &(), _: &Connection, _: &Qh) {
        if let pdevice::Event::Selection { id } = e {
            s.data.own_selected.take_if(|_| id.as_ref().is_some_and(|o| o.pick(&[mark()]).is_none()));
            if let Some(old) = std::mem::replace(&mut s.data.selected, id) {
                old.destroy();
            }
        }
    }
    event_created_child!(State, pdevice::ZwpPrimarySelectionDeviceV1, [
        pdevice::EVT_DATA_OFFER_OPCODE => (poffer::ZwpPrimarySelectionOfferV1, Kinds::default()),
    ]);
}
impl Dispatch<poffer::ZwpPrimarySelectionOfferV1, Kinds> for State {
    fn event(_: &mut Self, _: &poffer::ZwpPrimarySelectionOfferV1, e: poffer::Event, kinds: &Kinds, _: &Connection, _: &Qh) {
        if let poffer::Event::Offer { mime_type } = e {
            kinds.lock().unwrap().push(mime_type);
        }
    }
}
impl Dispatch<psource::ZwpPrimarySelectionSourceV1, Arc<Payload>> for State {
    fn event(s: &mut Self, src: &psource::ZwpPrimarySelectionSourceV1, e: psource::Event, p: &Arc<Payload>, _: &Connection, _: &Qh) {
        match e {
            psource::Event::Send { mime_type, fd } => p.send(&mime_type, fd),
            psource::Event::Cancelled => {
                src.destroy();
                if s.data.own_selected.as_ref().is_some_and(|o| o.0 == *src) {
                    s.data.own_selected = None;
                }
            }
            _ => {}
        }
    }
}
delegate_noop!(State: ignore manager::WlDataDeviceManager);
delegate_noop!(State: ignore pmanager::ZwpPrimarySelectionDeviceManagerV1);
