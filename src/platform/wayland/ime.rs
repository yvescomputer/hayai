//! Input methods (text-input-v3), only switched on while something in the app takes text.

use super::{MOST_TEXT, Qh, State, clip, wire};
use crate::{input::{Ime, Input}, scene::WindowId};
use wayland_client::{Connection, Dispatch, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::{zwp_text_input_manager_v3 as manager, zwp_text_input_v3::{self as text_input, ContentHint, ContentPurpose}};

#[derive(Default)]
pub(super) struct Method {
    pub input: Option<text_input::ZwpTextInputV3>,
    /// The window it follows, once the desktop says so.
    window: Option<WindowId>,
    on: bool,
    /// Where text is typed, per window.
    places: Vec<(WindowId, [f32; 4])>,
    /// The text there, or none for a password.
    around: Option<(WindowId, Option<(String, i32, i32)>)>,
    // Collected until `Done`.
    delete: Option<(u32, u32)>,
    commit: Option<String>,
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// A composition is on screen.
    composing: bool,
}

impl State {
    pub(super) fn text_place(&mut self, id: WindowId, at: Option<[f32; 4]>) {
        self.ime.places.retain(|p| p.0 != id);
        self.ime.places.extend(at.map(|a| (id, a)));
        self.update_ime();
    }

    pub(super) fn forget_text(&mut self, id: WindowId) {
        self.ime.places.retain(|p| p.0 != id);
        self.ime.window = self.ime.window.filter(|w| *w != id);
    }

    pub(super) fn text_around(&mut self, id: WindowId, around: Option<(String, usize, usize)>) {
        self.ime.around = Some((id, around.map(|(t, c, a)| excerpt(&t, c, a).unwrap_or_default())));
    }

    /// Tells the input method what there is to know, or switches it off.
    fn update_ime(&mut self) {
        let m = &mut self.ime;
        let Some(t) = &m.input else { return };
        // The desktop only knows whole windows; a menu that has the keyboard counts as its parent.
        let place = m.window.and(self.focus_told).and_then(|w| m.places.iter().find(|p| p.0 == w));
        let Some((id, [x, y, w, h])) = place else {
            if std::mem::take(&mut m.on) {
                t.disable();
                t.commit();
            }
            return;
        };
        if !std::mem::replace(&mut m.on, true) {
            t.enable();
        }
        let secret = match m.around.as_ref().filter(|a| a.0 == *id) {
            Some((_, Some((text, cursor, anchor)))) => {
                t.set_surrounding_text(text.clone(), *cursor, *anchor);
                false
            }
            Some((_, None)) => true,
            None => false,
        };
        let (hint, purpose) = if secret {
            (ContentHint::HiddenText | ContentHint::SensitiveData, ContentPurpose::Password)
        } else {
            (ContentHint::None, ContentPurpose::Normal)
        };
        t.set_content_type(hint, purpose);
        t.set_cursor_rectangle(x.round() as i32, y.round() as i32, w.ceil().max(1.0) as i32, h.ceil().max(1.0) as i32);
        t.commit();
    }

    pub(super) fn end_composing(&mut self) {
        if std::mem::take(&mut self.ime.composing) {
            self.push(self.focus_told, Input::Ime(Ime::Preedit { text: String::new(), cursor: None }));
        }
    }
}

/// The part of a long text around the cursor, with positions in it.
fn excerpt(text: &str, cursor: usize, anchor: usize) -> Option<(String, i32, i32)> {
    if !text.is_char_boundary(cursor) || !text.is_char_boundary(anchor) {
        return None;
    }
    let mut from = cursor.saturating_sub(MOST_TEXT / 2);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let part = clip(&text[from..], MOST_TEXT);
    let anchor = anchor.clamp(from, from + part.len());
    Some((wire(part), (cursor - from) as i32, (anchor - from) as i32))
}

impl Dispatch<text_input::ZwpTextInputV3, ()> for State {
    fn event(s: &mut Self, _: &text_input::ZwpTextInputV3, e: text_input::Event, _: &(), _: &Connection, _: &Qh) {
        use text_input::Event as E;
        if let E::Enter { surface } = &e {
            s.ime.window = s.surface_window(surface);
            return s.update_ime();
        }
        let m = &mut s.ime;
        match e {
            E::Leave { .. } => {
                s.end_composing();
                s.ime.window = None;
                s.update_ime();
            }
            E::PreeditString { text, cursor_begin, cursor_end } => {
                let text = text.unwrap_or_default();
                let at = |v: i32| usize::try_from(v).ok().filter(|v| text.is_char_boundary(*v));
                let cursor = at(cursor_begin).zip(at(cursor_end));
                m.preedit = Some((text, cursor));
            }
            E::CommitString { text } => m.commit = text,
            E::DeleteSurroundingText { before_length, after_length } => m.delete = Some((before_length, after_length)),
            // What came before counts now, in this order.
            E::Done { .. } => {
                let (delete, commit, preedit) = (m.delete.take(), m.commit.take(), m.preedit.take());
                let (text, cursor) = preedit.unwrap_or_default();
                let was = std::mem::replace(&mut m.composing, !text.is_empty());
                let to = s.focus_told;
                if let Some((before, after)) = delete.filter(|d| *d != (0, 0)) {
                    s.push(to, Input::Ime(Ime::DeleteAround { before: before as usize, after: after as usize }));
                }
                if let Some(c) = commit.filter(|c| !c.is_empty()) {
                    s.push(to, Input::Ime(Ime::Commit(c)));
                }
                if was || !text.is_empty() {
                    s.push(to, Input::Ime(Ime::Preedit { text, cursor }));
                }
            }
            _ => {}
        }
    }
}
delegate_noop!(State: ignore manager::ZwpTextInputManagerV3);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_texts_are_cut_around_the_cursor() {
        assert_eq!(excerpt("abc", 1, 3), Some(("abc".into(), 1, 3)));
        let long = "ü".repeat(5000);
        let (t, c, a) = excerpt(&long, 6000, 0).unwrap();
        assert!(t.len() <= MOST_TEXT && t.is_char_boundary(c as usize));
        assert_eq!((c, a), (2000, 0));
        assert_eq!(excerpt("ü", 1, 0), None);
    }

    #[test]
    fn any_text_can_be_told() {
        let mut d = crate::testing::dice();
        for _ in 0..crate::testing::rounds(300) {
            let text: String = (0..d(3000)).map(|_| ["a", "ü", "日", "😀", "\0", "\n"][d(6)]).collect();
            let [c, a] = [0; 2].map(|_| d(text.len() + 2));
            let fits = text.is_char_boundary(c) && text.is_char_boundary(a);
            let e = excerpt(&text, c, a);
            assert_eq!(e.is_some(), fits);
            let Some((t, cursor, anchor)) = e else { continue };
            assert!(t.len() <= MOST_TEXT && !t.contains('\0'));
            let [cursor, anchor] = [cursor, anchor].map(|v| v as usize);
            assert!(t.is_char_boundary(cursor) && t.is_char_boundary(anchor));
            assert!(text[..c].replace('\0', " ").ends_with(&t[..cursor]) && text[c..].replace('\0', " ").starts_with(&t[cursor..]));
        }
    }
}
