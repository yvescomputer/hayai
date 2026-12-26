//! Input as every platform reports it.

/// The keys that are held along with another one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Mods {
    /// Shift.
    pub shift: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt, or Option on a Mac.
    pub alt: bool,
    /// Super, Command or the Windows key.
    pub meta: bool,
}

impl Mods {
    /// The key for shortcuts such as copy: Command on macOS, Control elsewhere.
    pub fn command(self) -> bool {
        if cfg!(target_os = "macos") { self.meta } else { self.ctrl }
    }
}

/// A key, by what is printed on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[allow(missing_docs)]
pub enum Key {
    /// The character on the key without modifiers, lower case.
    Char(char),
    Enter,
    Tab,
    Space,
    Escape,
    Backspace,
    Delete,
    Insert,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    /// Raw platform code.
    Other(u32),
}

/// A key going down or up.
#[derive(Clone, PartialEq, Debug)]
pub struct KeyEvent {
    /// Which one.
    pub key: Key,
    /// What the key types, with modifiers and dead keys applied. None for shortcuts.
    pub text: Option<String>,
    /// What was held along with it.
    pub mods: Mods,
    /// Whether it went down.
    pub down: bool,
    /// Sent again because it is still held.
    pub repeat: bool,
}

/// A button of the mouse; a finger or pen is `Left`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[allow(missing_docs)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    /// The side button that goes to the page before.
    Back,
    /// The side button that goes to the page after.
    Forward,
    /// Any more there are, by the number the desktop gives them.
    Other(u16),
}

/// What an input method says, for languages with more letters than keys.
#[derive(Clone, PartialEq, Debug)]
pub enum Ime {
    /// Text being composed, with the cursor as a byte range in it.
    #[allow(missing_docs)]
    Preedit { text: String, cursor: Option<(usize, usize)> },
    /// Text that is done.
    Commit(String),
    /// Bytes to delete before and after the cursor.
    #[allow(missing_docs)]
    DeleteAround { before: usize, after: usize },
}

/// What is being dragged over a window from another app.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Dragged {
    /// Has files.
    pub files: bool,
    /// Has text.
    pub text: bool,
}

/// What the desktop does with a window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WindowState {
    /// It is the one being used. Inactive windows usually look calmer.
    pub active: bool,
    /// Fills the screen but for bars.
    pub maximized: bool,
    /// Has the whole screen.
    pub fullscreen: bool,
    /// Touches something at the top, right, bottom or left, so it should have no rounding there.
    pub tiled: [bool; 4],
    /// The desktop draws no title bar although the app asked for one; Hayai then draws it.
    pub needs_frame: bool,
}

/// How far one step of a mouse wheel scrolls.
#[cfg(target_os = "linux")]
pub(crate) const NOTCH: f32 = 90.0;

/// Height of the title bar Hayai draws where the desktop does not.
pub(crate) const FRAME_BAR: f32 = 38.0;

impl WindowState {
    /// See-through space around a window that draws its own frame, for the shadow.
    pub(crate) fn margin(&self) -> f32 {
        if self.needs_frame && !self.maximized && !self.fullscreen && self.tiled == [false; 4] { 28.0 } else { 0.0 }
    }
}

/// Positions and distances are logical pixels.
#[derive(Clone, PartialEq, Debug)]
pub enum Input {
    /// Where the pointer is now. None: it left the window.
    Pointer(Option<(f32, f32)>),
    #[allow(missing_docs)]
    Button { button: PointerButton, down: bool },
    /// The desktop took the pointer away in the middle of a press. No release follows.
    PointerCancel,
    /// A mouse wheel: glides to its target.
    #[allow(missing_docs)]
    Wheel { dx: f32, dy: f32 },
    /// A touchpad or touch screen: content sticks to the finger.
    #[allow(missing_docs)]
    Finger { dx: f32, dy: f32 },
    /// The fingers let go: what was moving glides on.
    FingerEnd,
    /// Relative scale since the last event.
    Pinch(f32),
    /// A key.
    Key(KeyEvent),
    /// What is held changed.
    Mods(Mods),
    /// From an input method.
    Ime(Ime),
    /// The window got or lost the keyboard.
    Focus(bool),
    /// Text the app asked for with `Request::PasteText`.
    Paste(String),
    /// An encoded image, such as the bytes of a PNG file.
    PasteImage(std::sync::Arc<[u8]>),
    /// Files that were copied in a file manager.
    PasteFiles(Vec<std::path::PathBuf>),
    /// Something from another app is over the window, at the pointer's position. None when it left again.
    DragOver(Option<Dragged>),
    /// Files were let go over the window.
    Drop(Vec<std::path::PathBuf>),
    /// Text was let go over the window.
    DropText(String),
    /// The desktop changed something about the window.
    State(WindowState),
    /// The user wants to close a window with `confirm_close`.
    CloseRequest,
}
