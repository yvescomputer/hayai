//! The view that fills a window: turns AppKit's events into `Input` and talks to input methods.
//! It never touches the app's state itself, it only queues what happened.

use super::{Ev, push, turn};
use crate::{input::*, scene::{WindowId, Zone}};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::{CADisplayLink, CALayer, CAMetalLayer};
use std::cell::{Cell, RefCell};

/// What the current key press turned into so far.
#[derive(Default)]
struct Press {
    event: Option<KeyEvent>,
    /// Went to the input method, so it is not a key for the app.
    taken: bool,
}

#[derive(Default)]
pub(super) struct Ivars {
    id: Cell<WindowId>,
    mods: Cell<Mods>,
    /// Where text is being typed, in the view. None: nothing takes text.
    caret: Cell<Option<NSRect>>,
    marked: RefCell<String>,
    press: RefCell<Press>,
    /// The last text typed in one go, so accents picked from the menu can replace a letter.
    typed: RefCell<String>,
    /// The text of the field, its cursor and the other end of the selection, if the app told. Then `typed` is not needed.
    text: RefCell<Option<(String, usize, usize)>>,
    /// What is dragged over the view can be dropped where it is.
    accepts: Cell<bool>,
    /// The newest press, which a window drag starts from.
    down: RefCell<Option<Retained<NSEvent>>>,
    cursor: RefCell<Option<Retained<NSCursor>>>,
    clicked_right: Cell<bool>,
    /// Where the pointer was last.
    at: Cell<NSPoint>,
    /// The parts of a title bar the app draws itself.
    zones: RefCell<Vec<(Zone, [f32; 4])>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HayaiView"]
    #[ivars = Ivars]
    pub(super) struct View;

    unsafe impl NSObjectProtocol for View {}

    impl View {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }
        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {}
        #[unsafe(method_id(makeBackingLayer))]
        fn make_backing_layer(&self) -> Retained<CALayer> {
            CAMetalLayer::new().into_super()
        }
        /// Only real controls that nothing covers get events themselves. Glass and pictures never do.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, p: NSPoint) -> Option<Retained<NSView>> {
            self.hit(p)
        }

        // ---- Pointer ----

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.point(e);
            turn();
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.point(e);
            turn();
        }
        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, e: &NSEvent) {
            self.point(e);
            turn();
        }
        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, e: &NSEvent) {
            self.point(e);
            turn();
        }
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, e: &NSEvent) {
            self.point(e);
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            if NSEvent::pressedMouseButtons() == 0 {
                self.send(Input::Pointer(None));
            }
        }
        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _e: &NSEvent) {
            self.show_cursor();
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            if self.ivars().marked.borrow().len() > 0 {
                self.finish_composing();
            }
            self.ivars().typed.borrow_mut().clear();
            *self.ivars().down.borrow_mut() = Some(e.retain());
            // Control and a click is the Mac's other right click.
            let right = e.modifierFlags().contains(NSEventModifierFlags::Control);
            if !right && self.title_bar(e) {
                return;
            }
            self.ivars().clicked_right.set(right);
            self.button(e, if right { PointerButton::Right } else { PointerButton::Left }, true);
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.button(e, if self.ivars().clicked_right.take() { PointerButton::Right } else { PointerButton::Left }, false);
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            self.button(e, PointerButton::Right, true);
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, e: &NSEvent) {
            self.button(e, PointerButton::Right, false);
        }
        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, e: &NSEvent) {
            self.button(e, other_button(e), true);
        }
        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, e: &NSEvent) {
            self.button(e, other_button(e), false);
        }
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            self.point(e);
            let (dx, dy) = (-e.scrollingDeltaX() as f32, -e.scrollingDeltaY() as f32);
            if e.hasPreciseScrollingDeltas() {
                // Glides on by itself after the fingers lift: the system sends those steps too.
                if dx != 0.0 || dy != 0.0 {
                    self.send(Input::Finger { dx, dy });
                }
                let over = NSEventPhase::Ended | NSEventPhase::Cancelled;
                if e.momentumPhase().intersects(over) || e.phase().intersects(over) {
                    self.send(Input::FingerEnd);
                }
            } else if dx != 0.0 || dy != 0.0 {
                self.send(Input::Wheel { dx: dx * 40.0, dy: dy * 40.0 });
            }
            turn();
        }
        #[unsafe(method(magnifyWithEvent:))]
        fn magnify(&self, e: &NSEvent) {
            self.point(e);
            self.send(Input::Pinch(1.0 + e.magnification() as f32));
            turn();
        }

        // ---- Keyboard ----

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            NSCursor::setHiddenUntilMouseMoves(self.ivars().caret.get().is_some());
            let mut k = self.key(e, true);
            let shortcut = k.mods.meta || k.mods.ctrl && self.ivars().caret.get().is_none();
            if shortcut || self.ivars().caret.get().is_none() {
                if !shortcut {
                    k.text = e.characters().map(|c| c.to_string()).filter(|c| types(c));
                }
                self.send(Input::Key(k));
            } else {
                *self.ivars().press.borrow_mut() = Press { event: Some(k), taken: false };
                self.interpretKeyEvents(&NSArray::from_slice(&[e]));
                let p = self.ivars().press.take();
                if let Some(k) = p.event.filter(|_| !p.taken) {
                    self.press_key(k);
                }
            }
            turn();
        }
        #[unsafe(method(keyUp:))]
        fn key_up(&self, e: &NSEvent) {
            self.send(Input::Key(self.key(e, false)));
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            self.mods(e);
        }
        // The Edit menu. Text elements know these as the keys they stand for.
        #[unsafe(method(cut:))]
        fn cut(&self, _sender: Option<&AnyObject>) {
            self.command('x', false);
        }
        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            self.command('c', false);
        }
        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            self.command('v', false);
        }
        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            self.command('a', false);
        }
        #[unsafe(method(undo:))]
        fn undo(&self, _sender: Option<&AnyObject>) {
            self.command('z', false);
        }
        #[unsafe(method(redo:))]
        fn redo(&self, _sender: Option<&AnyObject>) {
            self.command('z', true);
        }

        #[unsafe(method(tick:))]
        fn tick(&self, link: &CADisplayLink) {
            push(Ev::Tick(self.id(), link.timestamp(), link.targetTimestamp() - link.timestamp()));
            turn();
        }
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            push(Ev::Look);
        }
    }

    unsafe impl NSTextInputClient for View {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text(&self, text: &AnyObject, replace: NSRange) {
            let text = plain(text);
            let v = self.ivars();
            let composing = !v.marked.take().is_empty();
            let mut p = v.press.borrow_mut();
            let mut typed = v.typed.borrow_mut();
            if !composing && self.make_way(replace) {
                p.taken = true;
            } else if let Some(cut) = replaced(&typed, replace).filter(|_| v.text.borrow().is_none()) {
                // An accent picked for the letter just typed: that letter goes first.
                let before = typed.len() - cut;
                typed.truncate(cut);
                self.send(Input::Ime(Ime::DeleteAround { before, after: 0 }));
                p.taken = true;
            }
            typed.push_str(&text);
            let taken = p.taken;
            match &mut p.event {
                Some(k) if !taken && !composing && k.text.is_none() => k.text = Some(text),
                _ => {
                    if composing {
                        self.send(Input::Ime(Ime::Preedit { text: String::new(), cursor: None }));
                    }
                    self.send(Input::Ime(Ime::Commit(text)));
                    p.taken = true;
                }
            }
        }
        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked_text(&self, text: &AnyObject, selected: NSRange, replace: NSRange) {
            let text = plain(text);
            let at = |n: usize| byte_at(&text, n);
            let cursor = Some((at(selected.location), at(selected.location.saturating_add(selected.length))));
            self.ivars().press.borrow_mut().taken = true;
            if self.ivars().marked.replace(text.clone()).is_empty() {
                self.make_way(replace);
            }
            self.send(Input::Ime(Ime::Preedit { text, cursor }));
        }
        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            let text = self.ivars().marked.take();
            if !text.is_empty() {
                self.send(Input::Ime(Ime::Preedit { text: String::new(), cursor: None }));
                self.send(Input::Ime(Ime::Commit(text)));
            }
        }
        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command(&self, s: Sel) {
            let mut p = self.ivars().press.borrow_mut();
            let Some(k) = &mut p.event else { return };
            // Control and a letter moves the cursor everywhere on a Mac.
            if let Some((key, shift, meta, alt)) = command_key(s).filter(|_| k.mods.ctrl) {
                (k.key, k.mods) = (key, Mods { shift: shift || k.mods.shift, ctrl: false, alt, meta });
            }
        }
        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            if self.ivars().caret.get().is_none() {
                return NSRange::new(NSNotFound as usize, 0);
            }
            match &*self.ivars().text.borrow() {
                Some((t, a, b)) => units(t, *a.min(b), *a.max(b)),
                None => NSRange::new(self.ivars().typed.borrow().encode_utf16().count(), 0),
            }
        }
        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            match self.ivars().marked.borrow().encode_utf16().count() {
                0 => NSRange::new(NSNotFound as usize, 0),
                n => NSRange::new(self.selectedRange().location, n),
            }
        }
        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            !self.ivars().marked.borrow().is_empty()
        }
        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributed_substring(&self, r: NSRange, actual: *mut NSRange) -> Option<Retained<NSAttributedString>> {
            let part = self.typed_part(r);
            if let Some(p) = part.as_ref().filter(|_| !actual.is_null()) {
                unsafe { *actual = NSRange::new(r.location, p.length()) };
            }
            part
        }
        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect(&self, r: NSRange, actual: *mut NSRange) -> NSRect {
            if !actual.is_null() {
                unsafe { *actual = r };
            }
            let caret = self.ivars().caret.get().unwrap_or_default();
            self.window().map_or(caret, |w| w.convertRectToScreen(self.convertRect_toView(caret, None)))
        }
        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _p: NSPoint) -> usize {
            NSNotFound as usize
        }
    }

    unsafe impl NSMenuItemValidation for View {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, _item: &NSMenuItem) -> bool {
            true
        }
    }

    unsafe impl NSDraggingDestination for View {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.dragged(info)
        }
        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.dragged(info)
        }
        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.ivars().accepts.set(false);
            self.send(Input::DragOver(None));
            self.send(Input::Pointer(None));
            turn();
        }
        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.dragged(info);
            let p = info.draggingPasteboard();
            let files = super::data::paths(&p);
            let text = super::data::text(&p).filter(|_| files.is_empty());
            let any = self.ivars().accepts.take() && (!files.is_empty() || text.is_some());
            self.send(match text {
                _ if !any => Input::DragOver(None),
                Some(t) => Input::DropText(t),
                None => Input::Drop(files),
            });
            turn();
            any
        }
    }

    unsafe impl NSDraggingSource for View {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operations(&self, _s: &NSDraggingSession, _c: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }
    }

    unsafe impl NSWindowDelegate for View {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _w: &NSWindow) -> bool {
            self.send(Input::CloseRequest);
            false // closed once the app agrees
        }
        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, _n: &NSNotification) {
            push(Ev::Resized(self.id()));
            push(Ev::State(self.id()));
            turn(); // the new picture belongs to this very screen update
        }
        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn did_change_backing(&self, _n: &NSNotification) {
            push(Ev::Resized(self.id()));
            turn();
        }
        #[unsafe(method(windowWillStartLiveResize:))]
        fn will_start_live_resize(&self, _n: &NSNotification) {
            push(Ev::Live(self.id(), true));
        }
        #[unsafe(method(windowDidEndLiveResize:))]
        fn did_end_live_resize(&self, _n: &NSNotification) {
            push(Ev::Live(self.id(), false));
        }
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _n: &NSNotification) {
            self.send(Input::Focus(true));
            push(Ev::State(self.id()));
        }
        #[unsafe(method(windowDidBecomeMain:))]
        fn did_become_main(&self, _n: &NSNotification) {
            push(Ev::State(self.id()));
        }
        #[unsafe(method(windowDidResignMain:))]
        fn did_resign_main(&self, _n: &NSNotification) {
            push(Ev::State(self.id()));
        }
        #[unsafe(method(windowDidResignKey:))]
        fn did_resign_key(&self, _n: &NSNotification) {
            if self.ivars().mods.take() != Mods::default() {
                self.send(Input::Mods(Mods::default()));
            }
            self.send(Input::Focus(false));
            push(Ev::State(self.id()));
            if !self.pressed_in_other() {
                push(Ev::Resigned(self.id()));
            }
        }
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn did_change_occlusion(&self, _n: &NSNotification) {
            push(Ev::Seen(self.id()));
        }
        #[unsafe(method(windowDidChangeScreen:))]
        fn did_change_screen(&self, _n: &NSNotification) {
            push(Ev::Seen(self.id()));
        }
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn did_enter_full_screen(&self, _n: &NSNotification) {
            push(Ev::State(self.id()));
        }
        #[unsafe(method(windowDidExitFullScreen:))]
        fn did_exit_full_screen(&self, _n: &NSNotification) {
            push(Ev::Resized(self.id()));
            push(Ev::State(self.id()));
        }
    }
);

impl View {
    pub fn new(mtm: MainThreadMarker, id: WindowId, frame: NSRect) -> Retained<View> {
        let this = Self::alloc(mtm).set_ivars(Ivars { id: Cell::new(id), ..Default::default() });
        let v: Retained<View> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        v.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never);
        let o = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::CursorUpdate
            | NSTrackingAreaOptions::ActiveInActiveApp | NSTrackingAreaOptions::InVisibleRect | NSTrackingAreaOptions::EnabledDuringMouseDrag;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, o, Some(&v), None) };
        v.addTrackingArea(&area);
        v.registerForDraggedTypes(&NSArray::from_slice(&unsafe { [NSPasteboardTypeFileURL, NSPasteboardTypeString] }));
        v
    }

    fn hit(&self, p: NSPoint) -> Option<Retained<NSView>> {
        let at = self.convertPoint_fromView(p, unsafe { self.superview() }.as_deref());
        if !self.mouse_inRect(at, self.bounds()) {
            return None;
        }
        super::stage::control_at(self.id(), at).or_else(|| Some(Retained::into_super(self.retain())))
    }

    pub fn id(&self) -> WindowId {
        self.ivars().id.get()
    }
    pub fn metal(&self) -> Retained<CAMetalLayer> {
        self.layer().and_then(|l| l.downcast().ok()).expect("the view is made with a Metal layer")
    }
    fn send(&self, i: Input) {
        push(Ev::Input(self.id(), i));
    }

    /// Where text is typed now, or None when nothing takes text.
    pub fn set_caret(&self, r: Option<[f32; 4]>) {
        let r = r.map(|[x, y, w, h]| NSRect::new(NSPoint::new(x as f64, y as f64), NSSize::new(w as f64, h as f64)));
        let old = self.ivars().caret.replace(r);
        if r.is_none() && old.is_some() {
            self.finish_composing();
            self.ivars().typed.borrow_mut().clear();
            self.ivars().text.take();
        } else if r != old {
            if let Some(c) = self.inputContext() {
                c.invalidateCharacterCoordinates();
            }
        }
    }
    /// The text around the cursor, so input methods can work with words that are there already.
    pub fn set_text(&self, t: String, cursor: usize, anchor: usize) {
        *self.ivars().text.borrow_mut() = Some((t, cursor, anchor));
    }
    /// Deletes the text at `r`, which is about to be replaced. False: nothing is, or only the selection.
    fn make_way(&self, r: NSRange) -> bool {
        let text = self.ivars().text.borrow();
        let Some((t, cursor, anchor)) = text.as_ref().filter(|_| r.location != NSNotFound as usize && r.length > 0) else { return false };
        let (a, b) = (byte_at(t, r.location), byte_at(t, r.location + r.length));
        if (a, b) == (*cursor.min(anchor), *cursor.max(anchor)) || a > *cursor || b < *cursor {
            return false;
        }
        self.send(Input::Ime(Ime::DeleteAround { before: cursor - a, after: b - cursor }));
        true
    }
    fn typed_part(&self, r: NSRange) -> Option<Retained<NSAttributedString>> {
        let (typed, text) = (self.ivars().typed.borrow(), self.ivars().text.borrow());
        let typed = text.as_ref().map_or(&*typed, |t| &t.0);
        let part = typed.get(byte_at(typed, r.location)..byte_at(typed, r.location.saturating_add(r.length))).filter(|p| !p.is_empty())?;
        Some(NSAttributedString::initWithString(NSAttributedString::alloc(), &NSString::from_str(part)))
    }
    fn finish_composing(&self) {
        self.unmarkText();
        if let Some(c) = self.inputContext() {
            c.discardMarkedText();
        }
    }

    /// The keyboard goes to another window of ours because of a press there, which will arrive as such.
    fn pressed_in_other(&self) -> bool {
        let Some(e) = NSApplication::sharedApplication(self.mtm()).currentEvent().filter(|e| e.r#type() == NSEventType::LeftMouseDown) else { return false };
        let Some(v) = e.window(self.mtm()).and_then(|w| w.contentView()) else { return false };
        v.hitTest(e.locationInWindow()).is_some_and(|h| h.downcast_ref::<View>().is_some())
    }

    pub fn set_cursor(&self, c: Option<Retained<NSCursor>>) {
        *self.ivars().cursor.borrow_mut() = c;
        self.show_cursor();
    }
    fn show_cursor(&self) {
        let Some(w) = self.window() else { return };
        let at = self.convertPoint_fromView(w.mouseLocationOutsideOfEventStream(), None);
        if self.mouse_inRect(at, self.bounds()) {
            match &*self.ivars().cursor.borrow() {
                Some(c) => c.set(),
                None => NSCursor::arrowCursor().set(),
            }
        }
    }
    pub fn last_press(&self) -> Option<Retained<NSEvent>> {
        self.ivars().down.borrow().clone()
    }

    pub fn set_zones(&self, z: Vec<(Zone, [f32; 4])>) {
        *self.ivars().zones.borrow_mut() = z;
    }
    /// Moves the window right here, without waiting for the app. False: this is not the title bar.
    fn title_bar(&self, e: &NSEvent) -> bool {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        let (x, y) = (p.x as f32, p.y as f32);
        let hit = self.ivars().zones.borrow().iter().rev().find(|(_, r)| x >= r[0] && y >= r[1] && x < r[2] && y < r[3]).map(|z| z.0);
        let Some(w) = self.window().filter(|_| hit == Some(Zone::Drag)) else { return false };
        if e.clickCount() == 2 {
            // What a double click does is the user's choice in System Settings.
            let d = NSUserDefaults::standardUserDefaults();
            match d.stringForKey(ns_string!("AppleActionOnDoubleClick")).map(|s| s.to_string()).as_deref() {
                Some("Minimize") => w.miniaturize(None),
                Some("None") => {}
                _ => w.zoom(None),
            }
        } else {
            w.performWindowDragWithEvent(e);
        }
        true
    }

    fn point(&self, e: &NSEvent) {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        self.mods(e);
        self.ivars().at.set(p);
        self.send(Input::Pointer(Some((p.x as f32, p.y as f32))));
    }
    fn button(&self, e: &NSEvent, button: PointerButton, down: bool) {
        self.point(e);
        self.send(Input::Button { button, down });
        turn();
    }
    fn mods(&self, e: &NSEvent) {
        let m = mods(e.modifierFlags());
        if self.ivars().mods.replace(m) != m {
            self.send(Input::Mods(m));
        }
    }
    fn dragged(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
        let p = self.convertPoint_fromView(info.draggingLocation(), None);
        self.send(Input::Pointer(Some((p.x as f32, p.y as f32))));
        self.send(Input::DragOver(Some(super::data::kinds(&info.draggingPasteboard()))));
        turn();
        // The app has said by the next update what it thinks of this place.
        if self.ivars().accepts.get() { NSDragOperation::Copy } else { NSDragOperation::None }
    }
    pub fn accept_drag(&self, yes: bool) {
        self.ivars().accepts.set(yes);
    }
    pub fn pointer(&self) -> NSPoint {
        self.ivars().at.get()
    }

    fn key(&self, e: &NSEvent, down: bool) -> KeyEvent {
        self.mods(e);
        let code = e.keyCode();
        let mods = mods(e.modifierFlags());
        let key = named(code).unwrap_or_else(|| {
            // With Command held, `characters` is the Latin letter even on a Greek or Russian layout.
            let c = if mods.meta { e.characters() } else { e.charactersByApplyingModifiers(NSEventModifierFlags::empty()) };
            c.and_then(|c| c.to_string().chars().next()).filter(|c| !c.is_control()).map_or(Key::Other(code as u32), |c| Key::Char(c.to_lowercase().next().unwrap_or(c)))
        });
        KeyEvent { key, text: None, mods, down, repeat: down && e.isARepeat() }
    }
    fn press_key(&self, k: KeyEvent) {
        if k.text.is_none() {
            // The cursor may have moved: what was typed before is no longer right in front of it.
            self.ivars().typed.borrow_mut().clear();
        }
        self.send(Input::Key(k));
    }
    fn command(&self, c: char, shift: bool) {
        let k = KeyEvent { key: Key::Char(c), text: None, mods: Mods { meta: true, shift, ..Default::default() }, down: true, repeat: false };
        self.send(Input::Key(k.clone()));
        self.send(Input::Key(KeyEvent { down: false, ..k }));
        turn();
    }
}

fn other_button(e: &NSEvent) -> PointerButton {
    match e.buttonNumber() {
        2 => PointerButton::Middle,
        3 => PointerButton::Back,
        4 => PointerButton::Forward,
        n => PointerButton::Other(n as u16),
    }
}

fn mods(f: NSEventModifierFlags) -> Mods {
    use NSEventModifierFlags as F;
    Mods { shift: f.contains(F::Shift), ctrl: f.contains(F::Control), alt: f.contains(F::Option), meta: f.contains(F::Command) }
}

/// Text from a key, as opposed to the codes AppKit uses for arrows and the like.
fn types(c: &str) -> bool {
    !c.is_empty() && c.chars().all(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c))
}

fn plain(s: &AnyObject) -> String {
    match s.downcast_ref::<NSAttributedString>() {
        Some(a) => a.string().to_string(),
        None => s.downcast_ref::<NSString>().map(|s| s.to_string()).unwrap_or_default(),
    }
}

/// Byte position of the n-th UTF-16 unit, which is how AppKit counts.
fn byte_at(s: &str, n: usize) -> usize {
    let mut units = 0;
    s.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > n
    }).map_or(s.len(), |(i, _)| i)
}

/// Bytes `a..b` in units of UTF-16.
fn units(s: &str, a: usize, b: usize) -> NSRange {
    let n = |s: Option<&str>| s.map_or(0, |s| s.encode_utf16().count());
    NSRange::new(n(s.get(..a)), n(s.get(a..b)))
}

/// Where in `typed` the text to replace starts, if a replacement up to its end was asked for.
fn replaced(typed: &str, r: NSRange) -> Option<usize> {
    let n = typed.encode_utf16().count();
    (r.location != NSNotFound as usize && r.length > 0 && r.location + r.length == n).then(|| byte_at(typed, r.location))
}

/// The key that does the same as a system text command: key, Shift, Command, Option.
fn command_key(s: Sel) -> Option<(Key, bool, bool, bool)> {
    let table = [
        (sel!(moveForward:), Key::Right, false, false, false),
        (sel!(moveBackward:), Key::Left, false, false, false),
        (sel!(moveUp:), Key::Up, false, false, false),
        (sel!(moveDown:), Key::Down, false, false, false),
        (sel!(moveToBeginningOfParagraph:), Key::Left, false, true, false),
        (sel!(moveToEndOfParagraph:), Key::Right, false, true, false),
        (sel!(moveToBeginningOfParagraphAndModifySelection:), Key::Left, true, true, false),
        (sel!(moveToEndOfParagraphAndModifySelection:), Key::Right, true, true, false),
        (sel!(moveForwardAndModifySelection:), Key::Right, true, false, false),
        (sel!(moveBackwardAndModifySelection:), Key::Left, true, false, false),
        (sel!(deleteForward:), Key::Delete, false, false, false),
        (sel!(deleteBackward:), Key::Backspace, false, false, false),
        (sel!(pageDown:), Key::PageDown, false, false, false),
    ];
    table.into_iter().find(|t| t.0 == s).map(|t| (t.1, t.2, t.3, t.4))
}

/// Keys that mean the same on every layout.
fn named(code: u16) -> Option<Key> {
    Some(match code {
        36 | 76 => Key::Enter,
        48 => Key::Tab,
        49 => Key::Space,
        51 => Key::Backspace,
        53 => Key::Escape,
        114 => Key::Insert,
        115 => Key::Home,
        116 => Key::PageUp,
        117 => Key::Delete,
        119 => Key::End,
        121 => Key::PageDown,
        123 => Key::Left,
        124 => Key::Right,
        125 => Key::Down,
        126 => Key::Up,
        122 => Key::F(1),
        120 => Key::F(2),
        99 => Key::F(3),
        118 => Key::F(4),
        96 => Key::F(5),
        97 => Key::F(6),
        98 => Key::F(7),
        100 => Key::F(8),
        101 => Key::F(9),
        109 => Key::F(10),
        103 => Key::F(11),
        111 => Key::F(12),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_like_appkit() {
        let s = "a\u{1F600}é";
        assert_eq!([0, 1, 3, 4].map(|n| byte_at(s, n)), [0, 1, 5, 7]);
        assert_eq!(units(s, 1, 7), NSRange::new(1, 3));
    }

    #[test]
    fn an_accent_replaces_only_the_letter_before_the_cursor() {
        assert_eq!(replaced("cafe", NSRange::new(3, 1)), Some(3));
        assert_eq!(replaced("cafe", NSRange::new(1, 1)), None);
        assert_eq!(replaced("cafe", NSRange::new(NSNotFound as usize, 0)), None);
    }

    #[test]
    fn arrows_are_not_text() {
        assert!(types("é") && !types("\u{F700}") && !types("\r") && !types(""));
    }
}
