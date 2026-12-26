//! Finished components: buttons, fields, sliders, choices and small things, in several looks.
//!
//! ```
//! use hayai::{*, kit::*};
//! # let mut app = testing::TestApp::new(400.0, 200.0, || {
//! set_look(Look::native());                                      // one line; without it, Hayai's own look
//! let (name, loud) = (signal(String::new()), signal(true));
//! page().pad(24.0, 24.0).gap(12.0).children([
//!     labelled("Name", text_field(name).hint("Ada Lovelace")),
//!     checkbox(loud, "Read it out loud"),
//!     button("Save", move || println!("{}", name.get())).primary(),
//! ])
//! # });
//! # app.get("Save");
//! ```
//!
//! Every component is an ordinary [`El`], so everything that works on elements works on them, and what an app sets
//! itself stays when the look changes. A change of look only changes what differs: nothing is built again.
//!
//! * [`set_look`] for the app, [`with_look`] for part of it, [`Skin::change`] for single values,
//!   [`Tokens::redraw`] for how a component is drawn.
//! * [`theme`] gives the current values to your own elements: `text("Hi").color(|| theme().dim)`.

mod bars;
mod button;
mod chart;
mod choose;
mod color;
mod date;
mod extras;
mod field;
mod fold;
#[allow(missing_docs)]
pub mod icons;
mod lists;
mod looks;
mod menus;
mod nav;
mod palette;
mod panels;
mod progress;
mod select;
mod slider;
mod small;
mod tabs;
mod toast;
mod tokens;
mod wear;
mod window;

pub use bars::{split_view, title_bar, toolbar};
pub use button::{button, icon_button};
pub use chart::{Chart, Series, area_chart, bar_chart, donut_chart, line_chart, series, sparkline};
pub use choose::{checkbox, radios, segmented, toggle};
pub use color::{color_picker, color_well};
pub use date::{Date, Time, calendar, calendar_where, date_field, local_time, range_calendar, time_field};
pub use extras::{Stop, avatars, drop_zone, empty, stop, tour};
pub use field::{labelled, number_field, search_field, setting, text_area, text_field};
pub use fold::{Leaf, Tree, accordion, branch, disclosure, leaf, tree_view};
pub use lists::{Selection, data_table, select_list};
pub use menus::{menu_button, menus};
pub use nav::{Entry, Section, breadcrumbs, entry, live_section, pagination, section, sidebar, stepper, steps};
pub use palette::{open_palette, open_palette_with};
pub use panels::{Modal, alert, modal, sheet};
pub use progress::{progress, progress_ring, skeleton, spinner};
pub use select::{Choices, combobox, select};
pub use slider::{range_slider, slider};
pub use small::{avatar, badge, body, card, divider, frame, heading, kbd, link, note, open_url, page, title};
#[cfg(feature = "images")]
pub use small::avatar_picture;
pub use tabs::{Tab, TabBar, tab, tab_bar, tabs};
pub use toast::{Shown, Toast, toast};
pub use tokens::*;
// Closer than the ones of the same name in `ui`.
pub use tokens::Part;
pub use window::{app_window, back_button, tools};
pub(crate) use wear::{Control, disabled};

use crate::{
    base::*,
    reactive::{Signal, ambient, carry, effect, global, memo, scope_at, signal, under, untrack},
    ui::*,
};
use std::{cell::OnceCell, rc::Rc};
use wear::*;

struct App {
    skin: Signal<Skin>,
    tokens: Signal<Rc<Tokens>>,
}

thread_local!(static APP: OnceCell<App> = const { OnceCell::new() });
/// The look of the whole app, made when something first asks for it.
fn app<R>(f: impl FnOnce(&App) -> R) -> R {
    APP.with(|a| {
        if a.get().is_none() {
            let skin = global(Skin::default());
            // A memo, so that what is built right after `set_look` finds the new one. It belongs to nobody, like the signal.
            let (tokens, all) = under::<(), _>(None, || scope_at(0, || memo(move || Rc::new(skin.with(Skin::tokens)))));
            std::mem::forget(all);
            _ = a.set(App { skin, tokens });
            menu_look_here(|| ambient::<Rc<Tokens>>().map(|t| menu_colors(&t.peek())));
            // What Hayai draws by itself goes along.
            std::mem::forget(under::<(), _>(None, || scope_at(0, || effect(move || {
                let t = tokens.get();
                set_menu_look(menu_colors(&t));
                set_focus_ring(t.ring);
                set_selection_color(t.selection);
            }))));
        }
        f(a.get().unwrap())
    })
}

/// Back to the look nobody asked for, for the next test on this thread.
pub(crate) fn forget() {
    if APP.with(|a| a.get().is_some()) {
        app(|a| a.skin).update(|s| *s = Skin::default());
    }
    toast::forget();
}

/// The look of the app: `set_look(Look::native())`, `set_look(Look::Hayai.dark(true))`, or a closure or signal that
/// gives one, which the app then follows.
pub fn set_look<M>(look: impl Prop<Skin, M>) {
    let skin = app(|a| a.skin);
    look.bind(move |s| skin.update(|v| *v = s));
}

/// Another look for everything built in `build`: `with_look(Look::Mac, || sidebar())`.
///
/// It also applies to what is built there later, such as rows of a list, and to what buttons of the kit open. Handlers
/// of your own that build something, such as a dialog, use the look of the app unless they say `with_look` too.
pub fn with_look<M>(look: impl Prop<Skin, M>, build: impl FnOnce() -> El) -> El {
    let skin = signal(Skin::default());
    look.bind(move |s| skin.update(|v| *v = s));
    let tokens = memo(move || Rc::new(skin.with(Skin::tokens)));
    under(Some(tokens), build)
}

/// The current look: colours, sizes, type. Inside an effect or the closure of a property it is followed, so
/// `col().bg(|| theme().surface)` is always right.
pub fn theme() -> Rc<Tokens> {
    now().get()
}
fn now() -> Signal<Rc<Tokens>> {
    ambient().unwrap_or_else(|| app(|a| a.tokens))
}

fn menu_colors(t: &Tokens) -> MenuLook {
    let row = t.face(Part::Row, State { focus: true, ..Default::default() });
    let panel = t.face(Part::Popup, State::default());
    let hot = Color(row.fill.colors[0]);
    MenuLook {
        material: t.glass, native: panel.native, ink: t.ink, dim: t.dim, hot, hot_ink: row.ink, danger: t.bad.ink, line: t.line, edge: (panel.line.0 > 0.0).then_some(panel.line), shadow: panel.shadow.map_or(Color::CLEAR, |s| s.color),
        font: t.text.control.size, family: t.font, weight: if t.look == Look::Hayai { 480.0 } else { t.text.body.weight }, row: t.size.row, pad: t.size.popup_pad, item_pad: t.size.field_pad, radius: t.radius.popup, item_radius: row.radius, outside: menu_look().outside,
    }
}
