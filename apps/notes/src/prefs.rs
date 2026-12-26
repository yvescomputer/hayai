//! What the user can choose: look, light or dark, and the letters to write in. Remembered with the size of the window.

use hayai::{kit::*, *};

#[derive(Clone, Copy)]
pub struct Prefs {
    /// The name of a look, or nothing for that of the desktop.
    pub look: Signal<String>,
    /// None: as the desktop.
    pub dark: Signal<Option<bool>>,
    /// Which letters to write in, see `FONTS`.
    pub font: Signal<String>,
    pub size: Signal<f32>,
}
pub const FONTS: [(&str, &str); 4] = [("", "As the rest"), ("sans", "Plain"), ("serif", "Book"), ("mono", "Typewriter")];
const SIZES: (f32, f32) = (12.0, 26.0);

fn named(look: &str) -> Look {
    Look::ALL.into_iter().find(|n| n.name() == look).unwrap_or_else(Look::native)
}
impl Prefs {
    pub fn new(m: &Memory) -> Prefs {
        Prefs { look: m.signal("look", String::new), dark: m.signal("dark", || None), font: m.signal("font", String::new), size: m.signal("letters", || 16.0) }
    }
    /// Before there is a window: it depends on the look what kind it is.
    pub fn look_of(m: &Memory) -> Look {
        named(&m.get::<String>("look").unwrap_or_default())
    }
    pub fn skin(self) -> Skin {
        let look = self.look.with(|l| named(l));
        self.dark.get().map_or(look.into(), |d| look.dark(d))
    }
    pub fn letters(self, t: &Tokens) -> Font {
        self.font.with(|f| match f.as_str() {
            "sans" => Font::SANS,
            "serif" => Font::SERIF,
            "mono" => t.mono,
            _ => t.font,
        })
    }
    pub fn resize(self, by: f32) {
        self.size.set((self.size.peek() + by).clamp(SIZES.0, SIZES.1));
    }
    pub fn flip(self) {
        self.dark.set(Some(!theme().dark));
    }
    /// Everything about it, for the menu of the window.
    pub fn menu(self) -> Vec<AppMenuItem> {
        let look = |name: &'static str, words: &str| item(words, move || self.look.set(name.into())).checked(self.look.with(|l| l == name));
        let looks = std::iter::once(look("", "As the desktop")).chain(Look::ALL.map(|l| look(l.name(), l.name())));
        let dark = [(None, "As the desktop"), (Some(false), "Light"), (Some(true), "Dark")].map(|(d, n)| item(n, move || self.dark.set(d)).checked(self.dark.get() == d));
        let fonts = FONTS.map(|(f, n)| item(n, move || self.font.set(f.into())).checked(self.font.with(|l| l == f)));
        vec![submenu("Look", looks), submenu("Brightness", dark), submenu("Letters", fonts), item("Larger", move || self.resize(1.0)).keys("ctrl+="), item("Smaller", move || self.resize(-1.0)).keys("ctrl+-")]
    }
}
