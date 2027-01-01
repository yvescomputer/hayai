//! The app's menus in the system's menu bar. Only macOS has one; elsewhere this does nothing.

/// A menu of the menu bar. `AppMenu::new("File", [item("New", || ..).keys("cmd+n"), separator()])`
#[must_use]
pub struct AppMenu {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) title: String,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) items: Vec<AppMenuItem>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) enum What {
    Separator,
    /// The name of a group, or whatever else is shown between items.
    Note(Option<std::rc::Rc<dyn Fn() -> crate::ui::El>>),
    Run(std::rc::Rc<dyn Fn()>),
    Sub(AppMenu),
}

/// A line in a menu. The functions `item`, `submenu` and `separator` make the same with fewer words.
#[must_use]
pub struct AppMenuItem {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) what: What,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) title: String,
    pub(crate) keys: String,
    pub(crate) disabled: bool,
    pub(crate) checked: Option<bool>,
    /// One of several instead of on or off.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) radio: bool,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) danger: bool,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) icon: String,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) icon_color: Option<crate::Color>,
}

impl AppMenu {
    /// A menu and what is in it.
    pub fn new(title: impl Into<String>, items: impl IntoIterator<Item = AppMenuItem>) -> AppMenu {
        AppMenu { title: title.into(), items: items.into_iter().collect() }
    }
}

impl AppMenuItem {
    fn make(title: String, what: What) -> AppMenuItem {
        AppMenuItem { what, title, keys: String::new(), disabled: false, checked: None, radio: false, danger: false, icon: String::new(), icon_color: None }
    }
    /// A line that does something.
    pub fn new(title: impl Into<String>, on_click: impl Fn() + 'static) -> AppMenuItem {
        Self::make(title.into(), What::Run(std::rc::Rc::new(on_click)))
    }
    /// A thin line between groups.
    pub fn separator() -> AppMenuItem {
        Self::make(String::new(), What::Separator)
    }
    /// The name of the group below it.
    pub fn heading(title: impl Into<String>) -> AppMenuItem {
        Self::make(title.into(), What::Note(None))
    }
    /// Something to look at, like the picture and name of who is signed in. Menus of the system show only `title`.
    pub fn show(title: impl Into<String>, build: impl Fn() -> crate::ui::El + 'static) -> AppMenuItem {
        Self::make(title.into(), What::Note(Some(std::rc::Rc::new(build))))
    }
    /// A line that opens another menu.
    pub fn submenu(m: AppMenu) -> AppMenuItem {
        Self::make(m.title.clone(), What::Sub(m))
    }
    /// Its shortcut, written as in `El::shortcut`. Works while the app is in front, wherever focus is.
    pub fn keys(mut self, k: impl Into<String>) -> AppMenuItem {
        self.keys = k.into();
        self
    }
    /// Greyed out, and does nothing.
    pub fn disabled(mut self, d: bool) -> AppMenuItem {
        self.disabled = d;
        self
    }
    /// Deletes or ends something: shown in red in menus Hayai draws.
    pub fn danger(mut self) -> AppMenuItem {
        self.danger = true;
        self
    }
    /// An svg in front of its name, in menus Hayai draws.
    pub fn icon(mut self, svg: &str) -> AppMenuItem {
        self.icon = svg.into();
        self
    }
    /// A colour of its own for the icon, instead of the one of the text.
    pub fn icon_color(mut self, c: crate::Color) -> AppMenuItem {
        self.icon_color = Some(c);
        self
    }
    /// On or off: shows a tick when it is on.
    pub fn checked(mut self, c: bool) -> AppMenuItem {
        (self.checked, self.radio) = (Some(c), false);
        self
    }
    /// One of several that exclude each other: shows a tick at the one that is chosen.
    pub fn chosen(mut self, c: bool) -> AppMenuItem {
        (self.checked, self.radio) = (Some(c), true);
        self
    }
}

/// Puts menus into the menu bar, between the app's own menu and the Window menu. The Edit menu is there anyway,
/// so copy and paste work; one called "Edit" or "Window" replaces it. What is in one called like the app comes first in the
/// app's own menu, in place of its "About".
///
/// To keep it up to date, call it in an `effect`: it then changes with the signals it reads.
/// Call on the app thread.
pub fn menu_bar(menus: impl IntoIterator<Item = AppMenu>) {
    #[cfg(target_os = "macos")]
    crate::platform::menu_bar(menus.into_iter().collect());
    #[cfg(not(target_os = "macos"))]
    menus.into_iter().for_each(drop);
}
