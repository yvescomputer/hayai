//! Clipboard, selected text (pasted with the middle button), and dragging things in and out.
//!
//! X has no pipes: one window asks another for a property, and anything large comes in pieces, each of them once the
//! last one was taken. All of that happens in the loop, step by step, so a slow app at the other end stops nothing.

use super::*;
use crate::{
    input::Dragged,
    platform::linux_data::{FILES, IMAGE, MOST, TEXT, card, dropped, mark, pasted},
    scene::{Cursor, DragData},
};
use x11rb::protocol::{shape::{SK, SO}, xproto::{ClipOrdering, ConfigureWindowAux, ImageFormat, SelectionNotifyEvent, SelectionRequestEvent}};

/// So long another app may take for its next step.
const PATIENCE: Duration = Duration::from_secs(10);
/// What goes into one property. The rest follows.
const PIECE: usize = 256 << 10;

/// Something that has been asked for.
struct Ask {
    /// The property the answer comes in.
    prop: Atom,
    selection: Atom,
    kind: Atom,
    then: Then,
    /// The forms there are have been asked for, not the thing itself.
    listing: bool,
    /// It comes in pieces, these so far.
    pieces: Option<Vec<u8>>,
    since: Instant,
}
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Which form it is asked for depends on which there are.
    Choose(WindowId, Want),
    Paste(WindowId, &'static str),
    Drop(WindowId, bool, Window),
}

/// Something large on its way to another app.
struct Sending {
    to: Window,
    prop: Atom,
    kind: Atom,
    data: Arc<[u8]>,
    sent: usize,
    since: Instant,
}

/// Something another app holds over a window.
struct Over {
    from: Window,
    window: WindowId,
    kinds: Vec<Atom>,
    what: Dragged,
    accepted: bool,
    /// Let go: `Drop` comes once the data is there.
    asked: bool,
}

/// Something this app drags.
struct Out {
    window: WindowId,
    p: Payload,
    icon: Option<Window>,
    /// The window below, where messages for it go, and its version of the protocol.
    over: Option<(Window, Window, u32)>,
    accepted: bool,
    /// It has not answered the last position yet; this one is newer.
    waits: bool,
    next: Option<(i32, i32)>,
    let_go: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Data {
    /// The names of forms, as X numbers them.
    names: Vec<(&'static str, Atom)>,
    /// What this app itself put there: clipboard and selected text.
    own: [Option<Payload>; 2],
    asks: Vec<Ask>,
    count: u32,
    sending: Vec<Sending>,
    over: Option<Over>,
    out: Option<Out>,
}

impl Data {
    pub fn new(c: &XCBConnection) -> Data {
        let all: Vec<_> = TEXT.iter().chain(&IMAGE).chain([&FILES, &mark()]).map(|n| (*n, c.intern_atom(false, n.as_bytes()))).collect();
        Data { names: all.into_iter().filter_map(|(n, a)| Some((n, a.ok()?.reply().ok()?.atom))).collect(), ..Default::default() }
    }
    fn atom(&self, name: &str) -> Atom {
        self.names.iter().find(|n| n.0 == name).map_or(0, |n| n.1)
    }
    fn name(&self, a: Atom) -> Option<&'static str> {
        self.names.iter().find(|n| n.1 == a).map(|n| n.0)
    }
    /// The first of `kinds` that is offered. Old text in a form of its own is only taken if there is no other.
    fn pick(&self, kinds: &[&str], offered: &[Atom]) -> Option<Atom> {
        kinds.iter().filter(|k| **k != "TEXT").map(|k| self.atom(k)).find(|a| *a != 0 && offered.contains(a))
    }
    fn what(&self, offered: &[Atom]) -> Dragged {
        Dragged { files: self.pick(&[FILES], offered).is_some(), text: self.pick(&TEXT, offered).is_some() }
    }
    pub fn due(&self) -> Option<Instant> {
        let asks = self.asks.iter().map(|a| a.since).chain(self.sending.iter().map(|s| s.since));
        asks.chain(self.out.as_ref().and_then(|o| o.let_go)).min().map(|t| t + PATIENCE)
    }
}

impl State {
    fn which(&self, selection: Atom) -> Option<usize> {
        [self.a.CLIPBOARD, AtomEnum::PRIMARY.into()].iter().position(|a| *a == selection)
    }

    pub(super) fn copy(&mut self, p: Payload) {
        self.own(0, self.a.CLIPBOARD, p);
    }
    pub(super) fn select(&mut self, text: &str) {
        self.own(1, AtomEnum::PRIMARY.into(), Payload::text(text));
    }
    fn own(&mut self, i: usize, selection: Atom, p: Payload) {
        _ = self.c.set_selection_owner(self.hidden, selection, self.time);
        // Another app may have been faster.
        let ours = self.c.get_selection_owner(selection).ok().and_then(|r| r.reply().ok()).is_some_and(|r| r.owner == self.hidden);
        self.data.own[i] = Some(p).filter(|_| ours);
    }

    pub(super) fn paste(&mut self, id: WindowId, want: Want, selected: bool) {
        if let Some(o) = &self.data.own[selected as usize] {
            if let Some((k, b)) = o.pick(want.kinds()) {
                self.push(Some(id), pasted(k, b.to_vec()));
            }
            return;
        }
        let selection = if selected { AtomEnum::PRIMARY.into() } else { self.a.CLIPBOARD };
        self.ask(selection, self.a.TARGETS, true, Then::Choose(id, want));
    }

    // ---- Getting things ----

    fn ask(&mut self, selection: Atom, kind: Atom, listing: bool, then: Then) {
        self.data.count += 1;
        let name = format!("HAYAI_{}", self.data.count % 64);
        let Some(prop) = self.c.intern_atom(false, name.as_bytes()).ok().and_then(|r| r.reply().ok()).map(|r| r.atom) else { return };
        _ = self.c.delete_property(self.hidden, prop);
        _ = self.c.convert_selection(self.hidden, selection, kind, prop, self.time);
        self.data.asks.push(Ask { prop, selection, kind, then, listing, pieces: None, since: Instant::now() });
    }

    pub(super) fn answered(&mut self, e: &SelectionNotifyEvent) {
        if e.requestor != self.hidden {
            return;
        }
        let known = |a: &Ask| a.pieces.is_none() && a.selection == e.selection && a.kind == e.target && (e.property == 0 || a.prop == e.property);
        let Some(i) = self.data.asks.iter().position(known) else { return };
        let r = (e.property != 0).then(|| self.take_property(e.property)).flatten();
        let Some((kind, b)) = r else {
            let a = self.data.asks.remove(i);
            return if a.listing { self.listed(a, vec![]) } else { self.got(a.then, None) };
        };
        if kind == self.a.INCR {
            // Taking the property away has started it.
            (self.data.asks[i].pieces, self.data.asks[i].since) = (Some(vec![]), Instant::now());
            return;
        }
        let a = self.data.asks.remove(i);
        if a.listing { self.listed(a, b) } else { self.got(a.then, Some(self.plain(kind, b))) }
    }
    /// The oldest kind of text has one byte for each letter.
    fn plain(&self, kind: Atom, b: Vec<u8>) -> Vec<u8> {
        if kind == u32::from(AtomEnum::STRING) && std::str::from_utf8(&b).is_err() { b.iter().map(|b| *b as char).collect::<String>().into_bytes() } else { b }
    }
    fn take_property(&self, prop: Atom) -> Option<(Atom, Vec<u8>)> {
        let mut out = vec![];
        loop {
            let r = self.c.get_property(false, self.hidden, prop, AtomEnum::ANY, out.len() as u32 / 4, 1 << 20).ok()?.reply().ok()?;
            out.extend(r.value);
            if r.bytes_after == 0 || out.len() as u64 > MOST {
                _ = self.c.delete_property(self.hidden, prop);
                return (r.type_ != 0).then_some((r.type_, out));
            }
        }
    }
    fn listed(&mut self, a: Ask, b: Vec<u8>) {
        let offered: Vec<Atom> = b.as_chunks::<4>().0.iter().map(|b| u32::from_ne_bytes(*b)).collect();
        let Then::Choose(id, want) = a.then else { return };
        // Some old apps offer text without saying so.
        let kind = self.data.pick(want.kinds(), &offered).or_else(|| (want != Want::Image && offered.is_empty()).then_some(self.a.UTF8_STRING));
        if let Some(k) = kind {
            let name = self.data.name(k).unwrap_or(TEXT[0]);
            self.ask(a.selection, k, false, Then::Paste(id, name));
        }
    }

    /// Returns whether the change was about data on its way.
    pub(super) fn data_property(&mut self, e: &xproto::PropertyNotifyEvent) -> bool {
        if e.window == self.hidden && e.state == xproto::Property::NEW_VALUE {
            if let Some(i) = self.data.asks.iter().position(|a| a.prop == e.atom && a.pieces.is_some()) {
                let (kind, piece) = self.take_property(e.atom).unwrap_or_default();
                let a = &mut self.data.asks[i];
                a.since = Instant::now();
                let all = a.pieces.as_mut().unwrap();
                if piece.is_empty() || all.len() as u64 > MOST {
                    let a = self.data.asks.remove(i);
                    self.got(a.then, Some(self.plain(kind, a.pieces.unwrap())));
                } else {
                    all.extend(piece);
                }
            }
            return true;
        }
        if e.state == xproto::Property::DELETE {
            if let Some(i) = self.data.sending.iter().position(|s| s.to == e.window && s.prop == e.atom) {
                self.send_piece(i);
                return true;
            }
        }
        e.window == self.hidden
    }

    fn got(&mut self, then: Then, b: Option<Vec<u8>>) {
        match then {
            Then::Choose(..) => {}
            Then::Paste(id, kind) => if let Some(b) = b.filter(|b| !b.is_empty()) {
                self.push(Some(id), pasted(kind, b));
            },
            Then::Drop(id, files, from) => {
                self.finished(from, b.is_some());
                self.data.over = None;
                self.push(Some(id), b.map_or(Input::DragOver(None), |b| dropped(files, b)));
            }
        }
    }

    // ---- Giving things ----

    pub(super) fn asked_for(&mut self, e: &SelectionRequestEvent) {
        // The oldest apps leave out where they want it.
        let prop = if e.property == 0 { e.target } else { e.property };
        let done = if e.target == self.a.MULTIPLE {
            // Pairs of a form and where it is wanted.
            let mut pairs = self.get(e.requestor, prop).unwrap_or_default();
            for p in pairs.as_chunks_mut::<2>().0 {
                if !self.give(e.requestor, e.selection, p[0], p[1]) {
                    p[1] = 0;
                }
            }
            self.set32(e.requestor, prop, self.a.ATOM_PAIR, &pairs);
            true
        } else {
            self.give(e.requestor, e.selection, e.target, prop)
        };
        let answer = SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property: if done { prop } else { 0 },
        };
        _ = self.c.send_event(false, e.requestor, EventMask::NO_EVENT, answer);
    }

    fn give(&mut self, to: Window, selection: Atom, target: Atom, prop: Atom) -> bool {
        let p = match self.which(selection) {
            Some(i) => self.data.own[i].as_ref(),
            None if selection == self.a.XdndSelection => self.data.out.as_ref().map(|o| &o.p),
            None => None,
        };
        let Some(p) = p else { return false };
        if target == self.a.TARGETS {
            let own = p.0.iter().flat_map(|p| &p.0).map(|k| self.data.atom(k));
            let all: Vec<u32> = [self.a.TARGETS, self.a.TIMESTAMP, self.a.MULTIPLE].into_iter().chain(own).filter(|a| *a != 0).collect();
            self.set32(to, prop, AtomEnum::ATOM, &all);
            return true;
        }
        if target == self.a.TIMESTAMP {
            self.set32(to, prop, AtomEnum::INTEGER, &[self.time]);
            return true;
        }
        let Some(data) = self.data.name(target).and_then(|n| p.get(&[n])) else { return false };
        // "TEXT" means: in whatever form you like.
        let kind = if self.data.name(target) == Some("TEXT") { self.a.UTF8_STRING } else { target };
        if data.len() <= PIECE {
            self.set8(to, prop, kind, &data);
            return true;
        }
        _ = self.c.change_window_attributes(to, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE));
        self.set32(to, prop, self.a.INCR, &[data.len() as u32]);
        self.data.sending.push(Sending { to, prop, kind, data, sent: 0, since: Instant::now() });
        true
    }
    fn send_piece(&mut self, i: usize) {
        let s = &mut self.data.sending[i];
        let end = (s.sent + PIECE).min(s.data.len());
        _ = self.c.change_property8(PropMode::REPLACE, s.to, s.prop, s.kind, &s.data[s.sent..end]);
        // One without anything in it is the end.
        if s.sent == end {
            self.data.sending.remove(i);
        } else {
            (s.sent, s.since) = (end, Instant::now());
        }
    }

    pub(super) fn no_longer_ours(&mut self, e: &xproto::SelectionClearEvent) {
        if let Some(i) = self.which(e.selection).filter(|_| e.owner == self.hidden) {
            self.data.own[i] = None;
        }
    }

    pub(super) fn data_tick(&mut self) {
        while let Some(i) = self.data.asks.iter().position(|a| a.since.elapsed() >= PATIENCE) {
            let a = self.data.asks.remove(i);
            self.got(a.then, None);
        }
        self.data.sending.retain(|s| s.since.elapsed() < PATIENCE);
        if self.data.out.as_ref().is_some_and(|o| o.let_go.is_some_and(|t| t.elapsed() >= PATIENCE)) {
            self.data.out = None;
        }
    }

    /// What was copied would go with the app. If there is somebody who keeps such things, it gets a moment to take it.
    pub(super) fn leave_clipboard(&mut self) {
        let keeper = || self.c.get_selection_owner(self.a.CLIPBOARD_MANAGER).ok()?.reply().ok().map(|r| r.owner).filter(|o| *o != 0);
        if self.data.own[0].is_none() || keeper().is_none() {
            return;
        }
        let kinds: Vec<u32> = self.data.own[0].iter().flat_map(|p| &p.0).flat_map(|p| &p.0).map(|k| self.data.atom(k)).filter(|a| *a != 0).collect();
        self.set32(self.hidden, self.a.SAVE_TARGETS, AtomEnum::ATOM, &kinds);
        _ = self.c.convert_selection(self.hidden, self.a.CLIPBOARD_MANAGER, self.a.SAVE_TARGETS, self.a.SAVE_TARGETS, self.time);
        let end = Instant::now() + Duration::from_millis(700);
        while Instant::now() < end && self.c.flush().is_ok() {
            match self.c.poll_for_event() {
                Ok(Some(Event::SelectionRequest(e))) => self.asked_for(&e),
                Ok(Some(Event::PropertyNotify(e))) => _ = self.data_property(&e),
                Ok(Some(Event::SelectionNotify(e))) if e.selection == self.a.CLIPBOARD_MANAGER => return,
                Ok(Some(_)) => {}
                Ok(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(_) => return,
            }
        }
    }

    // ---- Something is dragged over a window ----

    fn tell(&self, to: Window, about: Window, kind: Atom, data: [u32; 5]) {
        _ = self.c.send_event(false, to, EventMask::NO_EVENT, xproto::ClientMessageEvent::new(32, about, kind, data));
    }

    /// Messages of the protocol for dragging, XDND, in both directions.
    pub(super) fn drag_message(&mut self, kind: Atom, target: Window, d: [u32; 5]) {
        let a = self.a;
        if kind == a.XdndEnter {
            let Some(window) = self.id_of(target) else { return };
            let kinds = if d[1] & 1 == 1 { self.get(d[0], a.XdndTypeList).unwrap_or_default() } else { d[2..].to_vec() };
            let what = self.data.what(&kinds);
            self.data.over = Some(Over { from: d[0], window, kinds, what, accepted: false, asked: false });
        } else if kind == a.XdndPosition {
            let (x, y, scale) = ((d[2] >> 16) as i32, (d[2] & 0xFFFF) as i32, self.scale);
            let Some(o) = self.data.over.as_ref().filter(|o| o.from == d[0] && !o.asked) else { return };
            let (id, what) = (o.window, o.what);
            self.time = d[3];
            let Some(at) = self.win(id).map(|w| (((x - w.at.0) as f64 / scale) as f32, ((y - w.at.1) as f64 / scale) as f32)) else { return };
            self.push(Some(id), Input::Pointer(Some(at)));
            self.push(Some(id), Input::DragOver(Some(what)));
            // The app may still change its mind.
            self.say_status();
        } else if kind == a.XdndLeave {
            if let Some(o) = self.data.over.take_if(|o| o.from == d[0] && !o.asked) {
                self.push(Some(o.window), Input::DragOver(None));
                self.push(Some(o.window), Input::Pointer(None));
            }
        } else if kind == a.XdndDrop {
            let Some(o) = self.data.over.as_mut().filter(|o| o.from == d[0] && !o.asked) else { return };
            let (from, id, files) = (o.from, o.window, o.what.files);
            let pick = self.data.pick(if files { &[FILES] } else { &TEXT }, &self.data.over.as_ref().unwrap().kinds);
            self.time = d[2];
            match pick.filter(|_| self.data.over.as_ref().unwrap().accepted) {
                Some(k) => {
                    self.data.over.as_mut().unwrap().asked = true;
                    self.ask(a.XdndSelection, k, false, Then::Drop(id, files, from));
                }
                None => {
                    self.data.over = None;
                    self.finished(from, false);
                    self.push(Some(id), Input::DragOver(None));
                }
            }
        } else if kind == a.XdndStatus {
            let Some(o) = self.data.out.as_mut().filter(|o| o.over.is_some_and(|t| t.0 == d[0])) else { return };
            (o.accepted, o.waits) = (d[1] & 1 == 1, false);
            let next = o.next.take();
            if o.let_go.is_some() {
                self.drop_there();
            } else if let Some(at) = next {
                self.drag_to(at);
            }
            self.drag_cursor();
        } else if kind == a.XdndFinished && self.data.out.as_ref().is_some_and(|o| o.let_go.is_some()) {
            self.data.out = None;
        }
    }
    fn say_status(&self) {
        if let Some(o) = &self.data.over {
            let own = self.windows.iter().find(|w| w.id == o.window).map_or(0, |w| w.xid);
            // 2: also tell about small movements.
            self.tell(o.from, o.from, self.a.XdndStatus, [own, o.accepted as u32 | 2, 0, 0, if o.accepted { self.a.XdndActionCopy } else { 0 }]);
        }
    }
    pub(super) fn accept_drag(&mut self, yes: bool) {
        if let Some(o) = self.data.over.as_mut().filter(|o| !o.asked && o.accepted != yes) {
            o.accepted = yes;
            self.say_status();
        }
    }
    fn finished(&self, to: Window, yes: bool) {
        let own = self.data.over.as_ref().and_then(|o| self.windows.iter().find(|w| w.id == o.window)).map_or(self.hidden, |w| w.xid);
        self.tell(to, to, self.a.XdndFinished, [own, yes as u32, if yes { self.a.XdndActionCopy } else { 0 }, 0, 0]);
    }

    // ---- This app drags something ----

    /// Whether the pointer belongs to something being dragged.
    pub(super) fn drags(&self) -> bool {
        self.data.out.as_ref().is_some_and(|o| o.let_go.is_none())
    }

    pub(super) fn start_drag(&mut self, id: WindowId, what: DragData) {
        let p = Payload::dragged(&what);
        let Some(xid) = self.win(id).map(|w| w.xid) else { return };
        if p.0.is_empty() || self.held.is_empty() || self.drags() {
            return;
        }
        let kinds: Vec<u32> = p.0.iter().flat_map(|p| &p.0).map(|k| self.data.atom(k)).filter(|a| *a != 0).collect();
        self.set32(self.hidden, self.a.XdndTypeList, AtomEnum::ATOM, &kinds);
        _ = self.c.set_selection_owner(self.hidden, self.a.XdndSelection, self.time);
        let cursor = self.cursor(Cursor::Grabbing);
        self.grab(xid, xinput::GrabOwner::NO_OWNER, cursor);
        let icon = self.drag_icon(what.files.len());
        self.data.out = Some(Out { window: id, p, icon, over: None, accepted: false, waits: false, next: None, let_go: None });
        self.pointer_gone(id);
        self.push(Some(id), Input::Pointer(None));
        self.drag_to(self.root_at);
    }

    /// The picture that goes along with the pointer.
    fn drag_icon(&self, files: usize) -> Option<Window> {
        let (side, pixels) = card(self.scale.ceil() as u32, files);
        let (depth, visual) = self.visuals.clear.filter(|_| self.has.compositor)?;
        let (w, gc) = (self.c.generate_id().ok()?, self.c.generate_id().ok()?);
        let map = self.c.generate_id().ok()?;
        self.c.create_pixmap(depth, map, self.root, side as u16, side as u16).ok()?;
        self.c.create_gc(gc, map, &Default::default()).ok()?;
        self.c.put_image(ImageFormat::Z_PIXMAP, map, gc, side as u16, side as u16, 0, 0, 0, depth, &pixels).ok()?;
        let aux = xproto::CreateWindowAux::new().background_pixmap(map).border_pixel(0).colormap(self.visuals.colormap).override_redirect(1);
        self.c.create_window(depth, w, self.root, self.root_at.0 as i16 + 8, self.root_at.1 as i16 + 8, side as u16, side as u16, 0, xproto::WindowClass::INPUT_OUTPUT, visual, &aux).ok()?;
        self.set32(w, self.a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[self.a._NET_WM_WINDOW_TYPE_DND]);
        if self.has.shape {
            // The window below is the one that counts.
            _ = self.c.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, w, 0, 0, &[]);
        }
        _ = self.c.map_window(w);
        _ = self.c.free_gc(gc);
        _ = self.c.free_pixmap(map);
        Some(w)
    }

    /// The window at a place that takes part in dragging, where to send messages for it, and its version.
    fn drop_window(&self, (x, y): (i32, i32), not: Option<Window>) -> Option<(Window, Window, u32)> {
        let mut at = self.root;
        for _ in 0..32 {
            let r = self.c.translate_coordinates(self.root, at, x as i16, y as i16).ok()?.reply().ok()?;
            if r.child == 0 || Some(r.child) == not {
                return None;
            }
            at = r.child;
            let to = self.get(at, self.a.XdndProxy).and_then(|p| p.first().copied()).filter(|p| self.get(*p, self.a.XdndProxy).is_some_and(|q| q.first() == Some(p))).unwrap_or(at);
            if let Some(v) = self.get(to, self.a.XdndAware).and_then(|v| v.first().copied()).filter(|v| *v >= 3) {
                return Some((at, to, v.min(5)));
            }
        }
        None
    }

    pub(super) fn drag_to(&mut self, at: (i32, i32)) {
        let Some(o) = &self.data.out else { return };
        if let Some(i) = o.icon {
            _ = self.c.configure_window(i, &ConfigureWindowAux::new().x(at.0 + 8).y(at.1 + 8));
        }
        let (now, old) = (self.drop_window(at, o.icon), o.over);
        if now.map(|n| n.0) != old.map(|n| n.0) {
            if let Some((w, to, _)) = old {
                self.tell(to, w, self.a.XdndLeave, [self.hidden, 0, 0, 0, 0]);
            }
            let o = self.data.out.as_mut().unwrap();
            (o.over, o.accepted, o.waits, o.next) = (now, false, false, None);
            if let Some((w, to, v)) = now {
                let kinds: Vec<u32> = self.data.out.as_ref().unwrap().p.0.iter().flat_map(|p| &p.0).map(|k| self.data.atom(k)).filter(|a| *a != 0).collect();
                let first = |i: usize| kinds.get(i).copied().unwrap_or(0);
                self.tell(to, w, self.a.XdndEnter, [self.hidden, v << 24 | (kinds.len() > 3) as u32, first(0), first(1), first(2)]);
            }
            self.drag_cursor();
        }
        let o = self.data.out.as_mut().unwrap();
        let Some((w, to, _)) = o.over else { return };
        if o.waits {
            o.next = Some(at);
            return;
        }
        o.waits = true;
        self.tell(to, w, self.a.XdndPosition, [self.hidden, 0, (at.0 as u32) << 16 | (at.1 as u32 & 0xFFFF), self.time, self.a.XdndActionCopy]);
    }
    fn drag_cursor(&mut self) {
        let Some(o) = self.data.out.as_ref().filter(|o| o.let_go.is_none()) else { return };
        let c = self.cursor(if o.accepted { Cursor::Copy } else { Cursor::Grabbing });
        _ = self.c.change_active_pointer_grab(c, x11rb::CURRENT_TIME, EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION);
    }

    /// The button was let go.
    pub(super) fn let_go(&mut self) {
        self.end_grab();
        let Some(o) = &mut self.data.out else { return };
        o.let_go = Some(Instant::now());
        // It may still be about to say whether it wants it.
        if !o.waits {
            self.drop_there();
        }
    }
    fn drop_there(&mut self) {
        let Some(o) = &self.data.out else { return };
        match o.over.filter(|_| o.accepted) {
            // Its `Finished` ends it.
            Some((w, to, _)) => self.tell(to, w, self.a.XdndDrop, [self.hidden, 0, self.time, 0, 0]),
            None => self.cancel_drag(),
        }
    }
    pub(super) fn cancel_drag(&mut self) {
        self.end_grab();
        if let Some((w, to, _)) = self.data.out.take().and_then(|o| o.over) {
            self.tell(to, w, self.a.XdndLeave, [self.hidden, 0, 0, 0, 0]);
        }
    }
    fn end_grab(&mut self) {
        if !self.drags() {
            return;
        }
        self.ungrab();
        self.regrab();
        if let Some(i) = self.data.out.as_mut().and_then(|o| o.icon.take()) {
            _ = self.c.destroy_window(i);
        }
    }
    /// The window it came from is gone.
    pub(super) fn forget_drag(&mut self, id: WindowId) {
        if self.drags() && self.data.out.as_ref().is_some_and(|o| o.window == id) {
            self.cancel_drag();
        }
        self.data.over.take_if(|o| o.window == id);
    }
}
