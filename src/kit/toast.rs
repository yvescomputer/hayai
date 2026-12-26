//! Short messages that come and go by themselves. Older ones wait behind the newest; under the pointer they fan out
//! and stay as long as it is there.

use super::*;
use crate::{motion::Motion, scene::WindowId, task::{Timer, after}};
use std::{cell::RefCell, time::Duration};

/// A message being put together. Made by [`toast`], ends with `show`.
#[must_use = "call `show` to show it"]
#[derive(Clone)]
pub struct Toast {
    words: String,
    about: String,
    mood: Mood,
    icon: Option<String>,
    action: Option<(String, Rc<dyn Fn()>)>,
    seconds: Option<f32>,
}

/// A short message in the corner of the window: `toast("Moved to the bin").action("Undo", undo).show()`.
pub fn toast(words: impl Into<String>) -> Toast {
    Toast { words: words.into(), about: String::new(), mood: Mood::Neutral, icon: None, action: None, seconds: Some(5.0) }
}

impl Toast {
    /// A second line that says more.
    pub fn about(self, words: impl Into<String>) -> Toast {
        Toast { about: words.into(), ..self }
    }
    /// Whether it is good news. Bad ones are read out at once by screen readers.
    pub fn mood(self, mood: Mood) -> Toast {
        Toast { mood, ..self }
    }
    /// An icon instead of the one that belongs to the mood.
    pub fn icon(self, svg: &str) -> Toast {
        Toast { icon: Some(svg.into()), ..self }
    }
    /// A button in it. The message goes when it is pressed.
    pub fn action(self, name: impl Into<String>, f: impl Fn() + 'static) -> Toast {
        Toast { action: Some((name.into(), Rc::new(f))), ..self }
    }
    /// How long it stays, 5 seconds without this. `None`: until someone closes it.
    pub fn seconds(self, seconds: impl Into<Option<f32>>) -> Toast {
        Toast { seconds: seconds.into(), ..self }
    }
    /// Shows it in the window that is in use.
    pub fn show(self) -> Shown {
        // An effect that says something does not depend on what else is said.
        untrack(|| self.put_up())
    }
    fn put_up(self) -> Shown {
        let Some(win) = ui(|u| u.active.or(u.windows.first().map(|w| w.id))) else { return Shown(0) };
        let id = ui(|u| u.next_id());
        let stack = stack(win);
        stack.items.update(|i| i.push(Item { id, toast: Rc::new(self) }));
        // More than that nobody reads.
        let old = stack.items.with(|i| (i.len() > 5).then(|| i[0].id));
        if let Some(old) = old {
            Shown(old).close();
        }
        stack.restart();
        Shown(id)
    }
}

/// A message on screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shown(u32);
impl Shown {
    /// Takes it away before its time.
    pub fn close(self) {
        STACKS.with(|s| s.borrow().clone()).iter().for_each(|s| if s.items.with(|i| i.iter().any(|i| i.id == self.0)) {
            s.items.update(|i| i.retain(|i| i.id != self.0));
        });
    }
}

#[derive(Clone)]
struct Item {
    id: u32,
    toast: Rc<Toast>,
}
impl PartialEq for Item {
    fn eq(&self, o: &Item) -> bool {
        self.id == o.id
    }
}

/// The messages of one window.
#[derive(Clone)]
struct Stack {
    win: WindowId,
    items: Signal<Vec<Item>>,
    /// The pointer or the keyboard is here: nothing goes.
    held: Signal<bool>,
    waits: Rc<RefCell<Vec<(u32, Timer)>>>,
}
thread_local!(static STACKS: RefCell<Vec<Stack>> = const { RefCell::new(vec![]) });

pub(super) fn forget() {
    STACKS.with(|s| s.borrow_mut().clear());
}

fn stack(win: WindowId) -> Stack {
    let have = STACKS.with(|s| {
        s.borrow_mut().retain(|s| ui(|u| u.win(s.win).is_some()));
        s.borrow().iter().find(|s| s.win == win).cloned()
    });
    have.unwrap_or_else(|| {
        let s = under::<Rc<Tokens>, _>(None, || Stack { win, items: global(vec![]), held: global(false), waits: Rc::default() });
        STACKS.with(|a| a.borrow_mut().push(s.clone()));
        let me = s.clone();
        overlay(Anchor::Window).window(win).within(Align::End, Align::End).margin(20.0).no_focus().stays().motion(None).open(move || me.build());
        s
    })
}

/// Height of what shows of a message behind another one, and the space between them when fanned out.
const PEEK: f32 = 10.0;
const APART: f32 = 10.0;
const WIDTH: f32 = 356.0;

impl Stack {
    /// Messages count their time anew whenever something happens to them.
    fn restart(&self) {
        self.waits.borrow_mut().drain(..).for_each(|w| w.1.stop());
        if self.held.peek() {
            return;
        }
        let new = self.items.with(|i| i.iter().filter_map(|i| Some((i.id, i.toast.seconds?))).collect::<Vec<_>>());
        *self.waits.borrow_mut() = new.into_iter().map(|(id, s)| (id, after(Duration::from_secs_f32(s.clamp(0.1, 1e6)), move || Shown(id).close()))).collect();
    }

    fn build(self) -> El {
        let el = col().role(Role::Group).w(WIDTH);
        let (held, items) = (self.held, self.items);
        let heights: Signal<Vec<(u32, f32)>> = signal(vec![]);
        let me = self.clone();
        let hold = move |on| if held.peek() != on {
            held.set(on);
            me.restart();
        };
        let lay = move |id: u32| {
            // Which one from the front, and how much of the others lies below it.
            let order = items.with(|i| i.iter().rev().position(|i| i.id == id));
            let below = items.with(|i| i.iter().rev().take(order.unwrap_or(0)).map(|i| heights.with(|h| h.iter().find(|h| h.0 == i.id).map_or(60.0, |h| h.1)) + APART).sum::<f32>());
            (order, below)
        };
        el.on_hover(hold).each(items, |i| i.id, move |item| {
            let Item { id, toast } = item.peek();
            let card = toast.build(id);
            let size = card.measured();
            effect(move || {
                let h = size.get().1;
                heights.update(|v| {
                    v.retain(|x| x.0 != id && items.with(|i| i.iter().any(|i| i.id == x.0)));
                    v.push((id, h));
                });
            });
            let slot = col().pin(Some(0.0), None, Some(0.0), Some(0.0)).spring(Spring { response: 0.36, damping: 0.86 }).child(card);
            effect(move || {
                let (Some(n), below) = lay(id) else { return };
                let own = size.get().1;
                let front = items.with(|i| i.last().map_or(0, |i| i.id));
                let first = heights.with(|h| h.iter().find(|h| h.0 == front).map_or(own, |h| h.1));
                let (y, k) = if held.get() { (-below, 1.0) } else {
                    // Its top edge looks out above the one in front, and nothing of it below.
                    let k = 1.0 - 0.05 * n as f32;
                    (((own + own * k) / 2.0 - first - PEEK * n as f32).min((own - own * k) / 2.0), k)
                };
                slot.offset((0.0, y)).scale(k).opacity(if n < 3 || held.get() { 1.0 } else { 0.0 }).z(100 - n as i16);
            });
            slot.transition(Motion::FADE.up(40.0).scale(0.96).spring(Spring { response: 0.36, damping: 0.9 }))
        }).h(move || {
            // As high as what is seen, so the pointer can go from one to the next.
            let n = items.with(|i| i.len());
            let all = items.with(|i| i.iter().map(|i| heights.with(|h| h.iter().find(|h| h.0 == i.id).map_or(0.0, |h| h.1))).fold((0.0f32, 0.0f32), |a, h| (a.0 + h + APART, h)));
            if n == 0 { 0.0 } else if held.get() { all.0 - APART } else { all.1 + PEEK * (n.min(3) - 1) as f32 }
        })
    }
}

impl Toast {
    fn build(&self, id: u32) -> El {
        let mood = self.mood;
        let svg = self.icon.clone().or(match mood {
            Mood::Good => Some(icons::DONE.into()),
            Mood::Caution | Mood::Bad => Some(icons::WARN.into()),
            Mood::Accent => Some(icons::INFO.into()),
            Mood::Neutral => None,
        });
        let el = fit(row().align(Align::Center), |t| Room { pad: [14.0, 11.0, 8.0, 11.0], gap: t.size.gap + 2.0, ..Default::default() });
        wear(el, |t| Face { radius: t.radius.popup.min(14.0), ..t.face(Part::Popup, State::default()) }).role(if mood == Mood::Bad { Role::Alert } else { Role::Status });
        if let Some(svg) = svg {
            el.child(glyph(&svg, move |t| t.mood(mood).ink).size(18.0, 18.0));
        }
        let mut words = vec![inked(typed(text(self.words.clone()), |t| t.text.control), |t| t.ink)];
        if !self.about.is_empty() {
            words.push(note(self.about.clone()));
        }
        el.child(col().grow().gap(1.0).pad(0.0, 2.0).children(words));
        if let Some((name, f)) = &self.action {
            let f = f.clone();
            el.child(button(name.clone(), move || {
                Shown(id).close();
                f()
            }).small());
        }
        el.child(icon_button(icons::CLOSE, theme().names.close, move || Shown(id).close()).small())
    }
}
