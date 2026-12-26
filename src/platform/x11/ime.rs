//! Input methods, through X's old protocol for them (XIM), which fcitx, ibus and the others all speak.
//!
//! While something takes text, every key first goes to the input method. It hands back what it has no use for. Some
//! also say when they are done with a key, and are left out from then on if that takes too long.

use super::*;
use crate::input::Ime;
use std::collections::VecDeque;
use x11rb::protocol::xinput::KeyPressEvent;
use xim_parser::{Attribute, AttributeName as Name, CommitData, Endian, ForwardEventFlag, InputStyle, InputStyleList, Point, Request as Say, XEvent, XimWrite};

const PATIENCE: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Stage {
    /// Not tried yet, or it went away.
    #[default]
    Off,
    /// Asked for a connection, and since then waiting for its answers.
    Starting(Instant),
    Ready,
    /// There is none, or it does not work.
    Never,
}

#[derive(Default)]
pub(super) struct Method {
    stage: Stage,
    /// Ours, only for talking to it.
    line: Window,
    /// The input method's.
    server: Window,
    owner: Window,
    /// Longer messages go through a property.
    most: usize,
    count: u16,
    im: u16,
    names: Vec<(Name, u16)>,
    /// It lets the app show what is being composed. Otherwise it does that in a window of its own.
    in_place: bool,
    /// It answers every key. Otherwise only those it hands back.
    answers: bool,
    /// The session, and the window it is for.
    session: Option<(u16, Window)>,
    asked: Option<Window>,
    /// Where text is typed, per window.
    places: Vec<(WindowId, [f32; 4])>,
    focused: bool,
    told: Option<[i16; 2]>,
    /// Keys it has not answered yet, or never will.
    keys: VecDeque<(KeyPressEvent, bool, Instant)>,
    /// What is being composed.
    text: Vec<char>,
}

impl State {
    pub(super) fn text_place(&mut self, id: WindowId, at: Option<[f32; 4]>) {
        self.ime.places.retain(|p| p.0 != id);
        self.ime.places.extend(at.map(|a| (id, a)));
        self.update_ime();
    }
    pub(super) fn forget_text(&mut self, id: WindowId) {
        self.ime.places.retain(|p| p.0 != id);
        let gone = self.ime.session.filter(|s| self.windows.iter().all(|w| w.xid != s.1));
        if let Some((ic, _)) = gone {
            self.say(Say::DestroyIc { input_method_id: self.ime.im, input_context_id: ic });
            (self.ime.session, self.ime.focused, self.ime.told) = (None, false, None);
        }
    }

    /// The window where text is typed now, and the place in it.
    fn typing(&self) -> Option<(Window, [f32; 4])> {
        let id = self.focus_told?;
        let place = self.ime.places.iter().find(|p| p.0 == id)?.1;
        Some((self.windows.iter().find(|w| w.id == id)?.xid, place))
    }

    /// Tells the input method what there is to know, or that nothing takes text.
    pub(super) fn update_ime(&mut self) {
        let typing = self.typing();
        if typing.is_some() && self.ime.stage == Stage::Off {
            self.ime.stage = if self.call_ime().is_some() { Stage::Starting(Instant::now()) } else { Stage::Never };
        }
        if self.ime.stage != Stage::Ready {
            return;
        }
        let im = self.ime.im;
        let Some((window, [x, y, _, h])) = typing else {
            if let (Some((ic, _)), true) = (self.ime.session, std::mem::take(&mut self.ime.focused)) {
                self.say(Say::ResetIc { input_method_id: im, input_context_id: ic });
                self.say(Say::UnsetIcFocus { input_method_id: im, input_context_id: ic });
            }
            return self.compose(vec![], 0);
        };
        let at = |v: f32| (v as f64 * self.scale).round().clamp(-30_000.0, 30_000.0) as i16;
        // It opens its list below this point.
        let spot = [at(x), at(y + h)];
        let ic = match self.ime.session {
            Some((ic, w)) if w == window => ic,
            _ if self.ime.asked == Some(window) => return,
            old => {
                if let Some((ic, _)) = old {
                    self.say(Say::DestroyIc { input_method_id: im, input_context_id: ic });
                }
                (self.ime.session, self.ime.asked, self.ime.focused, self.ime.told) = (None, Some(window), false, Some(spot));
                let style = InputStyle::STATUS_NOTHING | if self.ime.in_place { InputStyle::PREEDIT_CALLBACKS } else { InputStyle::PREEDIT_POSITION };
                let mut all = vec![];
                self.attribute(&mut all, Name::InputStyle, style);
                self.attribute(&mut all, Name::ClientWindow, window);
                self.attribute(&mut all, Name::FocusWindow, window);
                all.extend(self.spot(spot));
                return self.say(Say::CreateIc { input_method_id: im, ic_attributes: all });
            }
        };
        if !std::mem::replace(&mut self.ime.focused, true) {
            self.say(Say::SetIcFocus { input_method_id: im, input_context_id: ic });
        }
        if self.ime.told.replace(spot) != Some(spot) {
            let ic_attributes = self.spot(spot).into_iter().collect();
            self.say(Say::SetIcValues { input_method_id: im, input_context_id: ic, ic_attributes });
        }
    }
    fn attribute(&self, to: &mut Vec<Attribute>, name: Name, v: impl XimWrite) {
        to.extend(self.ime.names.iter().find(|n| n.0 == name).map(|n| Attribute { id: n.1, value: xim_parser::write_to_vec(v) }));
    }
    fn spot(&self, [x, y]: [i16; 2]) -> Option<Attribute> {
        let mut inner = vec![];
        self.attribute(&mut inner, Name::SpotLocation, Point { x, y });
        let id = self.ime.names.iter().find(|n| n.0 == Name::PreeditAttributes)?.1;
        let mut value = vec![];
        inner.into_iter().for_each(|a| xim_parser::write_extend_vec(a, &mut value));
        Some(Attribute { id, value })
    }

    // ---- The connection ----

    /// Looks for the one the user has chosen and asks it for a connection.
    fn call_ime(&mut self) -> Option<()> {
        let name = std::env::var("XMODIFIERS").ok()?;
        let name = format!("@server={}", name.split('@').find_map(|p| p.strip_prefix("im="))?);
        let servers = self.get(self.root, self.a.XIM_SERVERS)?;
        let server = self.c.intern_atom(true, name.as_bytes()).ok()?.reply().ok()?.atom;
        let owner = self.c.get_selection_owner(server).ok()?.reply().ok()?.owner;
        if server == 0 || owner == 0 || !servers.contains(&server) {
            return None;
        }
        if self.ime.line == 0 {
            let line = self.c.generate_id().ok()?;
            self.c.create_window(0, line, self.root, -10, -10, 1, 1, 0, xproto::WindowClass::INPUT_ONLY, 0, &Default::default()).ok()?;
            self.ime.line = line;
        }
        self.ime.owner = owner;
        // Its end is ours, too.
        _ = self.c.change_window_attributes(owner, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY));
        self.c.convert_selection(self.ime.line, server, self.a.XIM_TRANSPORT, self.a.XIM_TRANSPORT, x11rb::CURRENT_TIME).ok()?;
        Some(())
    }

    fn ime_failed(&mut self, stage: Stage) {
        let old = std::mem::take(&mut self.ime);
        self.ime = Method { stage, line: old.line, places: old.places, ..Default::default() };
        // What it had not looked at yet was still typed.
        old.keys.into_iter().filter(|k| old.answers && k.0.detail != 0).for_each(|(e, down, _)| self.typed(&e, down));
        if !old.text.is_empty() {
            self.ime.text = old.text;
            self.compose(vec![], 0);
        }
    }

    fn say(&mut self, what: Say) {
        let Method { server, most, count, .. } = &mut self.ime;
        if *server == 0 {
            return;
        }
        let mut b = xim_parser::write_to_vec(&what);
        let e = if b.len() <= 20 && b.len() <= *most {
            b.resize(20, 0);
            xproto::ClientMessageEvent::new(8, *server, self.a._XIM_PROTOCOL, <[u8; 20]>::try_from(&b[..]).unwrap())
        } else {
            *count = count.wrapping_add(1);
            let Some(prop) = self.c.intern_atom(false, format!("_client{}", *count % 32).as_bytes()).ok().and_then(|r| r.reply().ok()) else { return };
            _ = self.c.change_property8(PropMode::APPEND, *server, prop.atom, AtomEnum::STRING, &b);
            xproto::ClientMessageEvent::new(32, *server, self.a._XIM_PROTOCOL, [b.len() as u32, prop.atom, 0, 0, 0])
        };
        _ = self.c.send_event(false, *server, EventMask::NO_EVENT, e);
    }

    /// Returns whether the event was about input methods.
    pub(super) fn ime_event(&mut self, e: &Event) -> bool {
        match e {
            Event::DestroyNotify(e) if e.window != 0 && [self.ime.owner, self.ime.server].contains(&e.window) => self.ime_failed(Stage::Off),
            Event::SelectionNotify(e) if e.requestor == self.ime.line && self.ime.line != 0 => {
                let how = self.c.get_property(true, self.ime.line, self.a.XIM_TRANSPORT, AtomEnum::ANY, 0, 1024).ok().and_then(|r| r.reply().ok());
                if e.property == 0 || !how.is_some_and(|h| h.value.starts_with(b"@transport=X/")) {
                    self.ime_failed(Stage::Never);
                    return true;
                }
                let e = xproto::ClientMessageEvent::new(32, self.ime.owner, self.a._XIM_XCONNECT, [self.ime.line, 0, 0, 0, 0]);
                _ = self.c.send_event(false, self.ime.owner, EventMask::NO_EVENT, e);
            }
            Event::ClientMessage(e) if e.window == self.ime.line && self.ime.line != 0 => {
                if e.type_ == self.a._XIM_XCONNECT {
                    let [server, _, _, most, _] = e.data.as_data32();
                    (self.ime.server, self.ime.most) = (server, if most == 0 { 20 } else { most as usize });
                    _ = self.c.change_window_attributes(server, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY));
                    self.say(Say::Connect { client_major_protocol_version: 1, client_minor_protocol_version: 0, endian: Endian::Native, client_auth_protocol_names: vec![] });
                } else if e.type_ == self.a._XIM_PROTOCOL {
                    let b = if e.format == 32 {
                        let [len, prop, ..] = e.data.as_data32();
                        let r = self.c.get_property(true, e.window, prop, AtomEnum::ANY, 0, len.div_ceil(4)).ok().and_then(|r| r.reply().ok());
                        r.map_or(vec![], |r| r.value)
                    } else {
                        e.data.as_data8().to_vec()
                    };
                    if let Ok(r) = xim_parser::read(&b) {
                        self.ime_said(r);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn ime_said(&mut self, r: Say) {
        match r {
            Say::ConnectReply { .. } => {
                let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or("en_US.UTF-8".into());
                self.say(Say::Open { locale });
            }
            Say::OpenReply { input_method_id, im_attrs, ic_attrs } => {
                self.ime.im = input_method_id;
                if let Some(a) = im_attrs.iter().find(|a| a.name == Name::QueryInputStyle) {
                    self.say(Say::GetImValues { input_method_id, im_attributes: vec![a.id] });
                }
                self.ime.names = ic_attrs.into_iter().map(|a| (a.name, a.id)).collect();
                self.say(Say::EncodingNegotiation { encodings: vec!["COMPOUND_TEXT".into()], encoding_infos: vec![], input_method_id });
            }
            Say::GetImValuesReply { im_attributes, .. } => {
                let all = im_attributes.iter().filter_map(|a| xim_parser::read::<InputStyleList>(&a.value).ok()).flat_map(|l| l.styles);
                self.ime.in_place = all.into_iter().any(|s| s == InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NOTHING);
            }
            // The first two events X has are keys that go down and up.
            Say::SetEventMask { synchronous_event_mask, .. } => self.ime.answers = synchronous_event_mask & 1 == 1,
            Say::EncodingNegotiationReply { .. } => {
                self.ime.stage = Stage::Ready;
                self.update_ime();
            }
            Say::CreateIcReply { input_context_id, .. } => {
                self.ime.session = self.ime.asked.take().map(|w| (input_context_id, w));
                self.update_ime();
            }
            Say::ForwardEvent { flag, xev, input_method_id, input_context_id, .. } => {
                // It has no use for this one: the key counts as typed.
                let code = xev.detail as u32;
                match self.ime.keys.iter().position(|k| k.0.detail == code && k.1 == (xev.response_type & 0x7F == xproto::KEY_PRESS_EVENT)) {
                    Some(i) => {
                        let (e, down, _) = self.ime.keys[i].clone();
                        self.typed(&e, down);
                        if self.ime.answers {
                            // Its place stays taken until the answer that is to come.
                            self.ime.keys[i].0.detail = 0;
                        } else {
                            // It took all those before.
                            self.ime.keys.drain(..=i);
                        }
                    }
                    None => {
                        let e = made_up(&xev);
                        self.typed(&e, xev.response_type & 0x7F == xproto::KEY_PRESS_EVENT);
                    }
                }
                if flag.contains(ForwardEventFlag::SYNCHRONOUS) {
                    self.say(Say::SyncReply { input_method_id, input_context_id });
                }
            }
            Say::SyncReply { .. } if self.ime.answers => _ = self.ime.keys.pop_front(),
            Say::Sync { input_method_id, input_context_id } => self.say(Say::SyncReply { input_method_id, input_context_id }),
            Say::Commit { data, input_method_id, input_context_id } => {
                let (text, sync) = match data {
                    CommitData::Chars { commited, syncronous } => (commited, syncronous),
                    CommitData::Both { commited, syncronous, .. } => (commited, syncronous),
                    CommitData::Keysym { syncronous, .. } => (vec![], syncronous),
                };
                if let Some(t) = xim_ctext::compound_text_to_utf8(&text).ok().filter(|t| !t.is_empty()) {
                    self.type_keys();
                    self.push(self.focus_told, Input::Ime(Ime::Commit(t)));
                }
                if sync {
                    self.say(Say::SyncReply { input_method_id, input_context_id });
                }
            }
            Say::PreeditStart { input_method_id, input_context_id } => self.say(Say::PreeditStartReply { input_method_id, input_context_id, return_value: -1 }),
            Say::PreeditDraw { caret, chg_first, chg_length, preedit_string, .. } => {
                let new = xim_ctext::compound_text_to_utf8(&preedit_string).unwrap_or_default();
                let text = replaced(std::mem::take(&mut self.ime.text), chg_first, chg_length, &new);
                self.ime.text = text.clone();
                self.compose(text, caret);
            }
            Say::PreeditCaret { input_method_id, input_context_id, position, .. } => {
                let text = self.ime.text.clone();
                self.compose(text, position);
                self.say(Say::PreeditCaretReply { input_method_id, input_context_id, position });
            }
            Say::PreeditDone { .. } => self.compose(vec![], 0),
            // It cannot do what was asked. Without a session there is no use for it.
            Say::Error { .. } if self.ime.session.is_none() => self.ime_failed(Stage::Never),
            _ => {}
        }
    }

    /// Shows what is being composed.
    fn compose(&mut self, text: Vec<char>, caret: i32) {
        if text.is_empty() && self.ime.text.is_empty() && caret == 0 {
            return;
        }
        let cursor = text.iter().take(caret.max(0) as usize).map(|c| c.len_utf8()).sum();
        self.ime.text = text;
        self.type_keys();
        self.push(self.focus_told, Input::Ime(Ime::Preedit { text: self.ime.text.iter().collect(), cursor: Some((cursor, cursor)).filter(|_| !self.ime.text.is_empty()) }));
    }

    // ---- Keys ----

    /// Hands a key to the input method. Returns false if it is not interested in any.
    pub(super) fn ime_key(&mut self, e: &KeyPressEvent, down: bool) -> bool {
        let Some((ic, window)) = self.ime.session.filter(|_| self.ime.focused && self.ime.stage == Stage::Ready) else { return false };
        let state = (e.mods.effective & 0xFF) as u16 | (e.group.effective as u16 & 3) << 13;
        let xev = XEvent {
            response_type: if down { xproto::KEY_PRESS_EVENT } else { xproto::KEY_RELEASE_EVENT }, detail: e.detail as u8, sequence: e.sequence, time: e.time, root: e.root, event: window, child: 0,
            root_x: (e.root_x >> 16) as i16, root_y: (e.root_y >> 16) as i16, event_x: (e.event_x >> 16) as i16, event_y: (e.event_y >> 16) as i16, state, same_screen: true,
        };
        if !self.ime.answers && self.ime.keys.len() == 64 {
            self.ime.keys.pop_front();
        }
        self.ime.keys.push_back((e.clone(), down, Instant::now()));
        let flag = if self.ime.answers { ForwardEventFlag::SYNCHRONOUS } else { ForwardEventFlag::empty() };
        self.say(Say::ForwardEvent { input_method_id: self.ime.im, input_context_id: ic, flag, serial_number: e.sequence, xev });
        true
    }

    pub(super) fn ime_tick(&mut self) {
        let late = match self.ime.stage {
            Stage::Starting(t) => t.elapsed() >= PATIENCE,
            _ => self.ime.answers && self.ime.keys.front().is_some_and(|k| k.2.elapsed() >= PATIENCE),
        };
        if late {
            eprintln!("hayai: the input method does not answer, so it is left out");
            self.ime_failed(Stage::Never);
        }
    }
}

impl Method {
    pub fn due(&self) -> Option<Instant> {
        let start = if let Stage::Starting(t) = self.stage { Some(t) } else { None };
        start.into_iter().chain(self.keys.front().filter(|_| self.answers).map(|k| k.2)).min().map(|t| t + PATIENCE)
    }
}

/// A key the input method made by itself.
fn made_up(x: &XEvent) -> KeyPressEvent {
    let mut e = KeyPressEvent { detail: x.detail as u32, time: x.time, event: x.event, root: x.root, ..Default::default() };
    (e.mods.base, e.group.effective) = ((x.state & 0xFF) as u32, (x.state >> 13 & 3) as u8);
    e
}

/// Puts `new` where `len` characters from `from` on were.
fn replaced(mut old: Vec<char>, from: i32, len: i32, new: &str) -> Vec<char> {
    let from = (from.max(0) as usize).min(old.len());
    let to = from.saturating_add(len.max(0) as usize).min(old.len());
    old.splice(from..to, new.chars());
    old
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_to_what_is_composed() {
        let r = |old: &str, from, len, new| replaced(old.chars().collect(), from, len, new).into_iter().collect::<String>();
        assert_eq!((r("", 0, 0, "に"), r("にほ", 1, 1, "ほん"), r("日本", 0, 2, "")), ("に".into(), "にほん".into(), "".into()));
        // Nonsense changes nothing it should not.
        assert_eq!((r("ab", 9, 9, "c"), r("ab", -3, i32::MAX, "c")), ("abc".into(), "c".into()));
    }
}
