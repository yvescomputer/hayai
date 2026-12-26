//! Fine-grained state. A signal knows exactly which effects read it, so a change re-runs
//! those and nothing else: no tree rebuild, no diffing. Lives on the app thread only.
//!
//! Signals and the effects reading them hold links to each other, and each link knows where its
//! counterpart sits, so both subscribing and letting go take the same short time with one reader or
//! 100,000. An effect that reads the same signals as last time keeps its links untouched.
//!
//! What waits runs from the outside in (`Slot::depth`): when a value disappears, the part of the app that
//! was only there because of it is removed before anything in it can look for the value. A memo that is
//! read while it waits is worked out right then, so nobody sees one that is behind.

use crate::dev::{self, Site};
use rustc_hash::FxHashMap;
use std::{any::Any, cell::RefCell, collections::VecDeque, marker::PhantomData, rc::Rc};

type Id = (u32, u32); // slot, generation
const NO_ONE: u32 = u32::MAX;

/// A list that needs no memory of its own while it has one entry, as most have here.
#[derive(Default)]
struct Few<T> {
    len: u32,
    first: T,
    rest: Vec<T>,
}
impl<T: Copy> Few<T> {
    fn get(&self, i: usize) -> T {
        if i == 0 { self.first } else { self.rest[i - 1] }
    }
    fn at(&mut self, i: usize) -> &mut T {
        if i == 0 { &mut self.first } else { &mut self.rest[i - 1] }
    }
    fn push(&mut self, v: T) {
        if self.len == 0 { self.first = v } else { self.rest.push(v) }
        self.len += 1;
    }
    fn pop(&mut self) -> Option<T> {
        self.len = self.len.checked_sub(1)?;
        Some(if self.len == 0 { self.first } else { self.rest.pop().unwrap() })
    }
}

/// One end of "effect reads signal": the slot at the other end, and which of its links points back.
#[derive(Clone, Copy, Default)]
struct Link {
    slot: u32,
    back: u32,
}

#[derive(Default)]
enum Body {
    #[default]
    Empty,
    Value(Rc<RefCell<dyn Any>>),
    /// Taken out while it runs.
    Effect(Option<Box<dyn FnMut()>>),
}

#[derive(Default)]
struct Slot {
    generation: u32,
    live: bool,
    queued: bool,
    /// A scope whose effects wait, see `Scope::sleep`.
    sleeps: bool,
    /// The effect run that last read this signal.
    seen: u32,
    /// The effect or scope that frees this one.
    owner: u32,
    /// How many effects and scopes it was made in.
    depth: u32,
    /// The effect that works this memo out, 0 for other signals: number + 1.
    maker: u32,
    /// The state of affairs for which this memo is known to be right.
    checked: u32,
    body: Body,
    /// Of an effect: what applied where it was made, see `ambient`.
    ambient: Option<Id>,
    /// For a signal its readers, for an effect what it read.
    links: Few<Link>,
    owned: Vec<u32>,
    cleanup: Vec<Box<dyn FnOnce()>>,
    site: Site,
}

#[derive(Clone, Copy)]
struct Observer {
    id: Id,
    run: u32,
    /// How many of its links are confirmed in this run.
    confirmed: u32,
}

#[derive(Default)]
struct Runtime {
    slots: Vec<Slot>,
    free: Vec<u32>,
    observer: Option<Observer>,
    owner: Option<Id>,
    ambient: Option<Id>,
    /// Effects that have to run, by depth, and how many there are.
    queue: Vec<VecDeque<Id>>,
    waiting: usize,
    /// Nothing waits further out than this.
    outermost: usize,
    /// Counts whenever an effect starts to wait.
    changes: u32,
    /// The effect that is reading a memo which is being worked out for it.
    reader: Option<Observer>,
    /// By sleeping scope, the effects in it that would have run, and how many that are.
    asleep: FxHashMap<u32, Vec<Id>>,
    parked: usize,
    runs: u32,
    cleanups: usize,
}

thread_local!(static RT: RefCell<Runtime> = RefCell::default());

impl Runtime {
    fn alloc(&mut self, body: Body, site: Site) -> Id {
        let i = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot::default());
            self.slots.len() as u32 - 1
        });
        let owner = self.owner.filter(|o| self.get(*o).is_some()).map_or(NO_ONE, |o| o.0);
        let depth = self.depth();
        let s = &mut self.slots[i as usize];
        (s.live, s.owner, s.depth, s.maker, s.checked, s.body, s.seen, s.site, s.ambient) = (true, owner, depth, 0, 0, body, 0, site, self.ambient);
        let id = (i, s.generation);
        if owner != NO_ONE {
            self.slots[owner as usize].owned.push(i);
        }
        id
    }
    /// Of what is made now.
    fn depth(&self) -> u32 {
        self.owner.map_or(0, |o| self.slots[o.0 as usize].depth + 1)
    }
    fn get(&mut self, id: Id) -> Option<&mut Slot> {
        self.slots.get_mut(id.0 as usize).filter(|s| s.live && s.generation == id.1)
    }
    /// The value of a signal. For a memo that may have to be worked out again there is none, but `late` is set.
    fn read(&mut self, id: Id, track: bool, late: Option<&mut bool>) -> Option<Rc<RefCell<dyn Any>>> {
        let s = &self.slots[id.0 as usize];
        let Body::Value(v) = &s.body else { return None };
        if s.generation != id.1 {
            return None;
        }
        if self.waiting + self.parked > 0 && s.maker != 0 && let Some(late) = late {
            *late = true;
            return None;
        }
        let v = v.clone();
        if track {
            self.track(id.0);
        }
        Some(v)
    }
    /// The running effect read `signal`.
    fn track(&mut self, signal: u32) {
        let Some(o) = self.observer else { return };
        if std::mem::replace(&mut self.slots[signal as usize].seen, o.run) == o.run || self.get(o.id).is_none() {
            return;
        }
        let e = &self.slots[o.id.0 as usize].links;
        if o.confirmed >= e.len || e.get(o.confirmed as usize).slot != signal {
            // From here on it reads something else than last time.
            self.keep_links(o.id.0, o.confirmed);
            let (at, back) = (self.slots[o.id.0 as usize].links.len, self.slots[signal as usize].links.len);
            self.slots[signal as usize].links.push(Link { slot: o.id.0, back: at });
            self.slots[o.id.0 as usize].links.push(Link { slot: signal, back });
        }
        self.observer = Some(Observer { confirmed: o.confirmed + 1, ..o });
    }
    /// Cuts all links of a slot after the first `n`.
    fn keep_links(&mut self, slot: u32, n: u32) {
        while self.slots[slot as usize].links.len > n {
            let l = self.slots[slot as usize].links.pop().unwrap();
            // The last link at the other end takes the place of the one that goes.
            let other = &mut self.slots[l.slot as usize].links;
            let last = other.pop().unwrap();
            if l.back < other.len {
                *other.at(l.back as usize) = last;
                self.slots[last.slot as usize].links.at(last.back as usize).back = l.back;
            }
        }
    }
    fn notify(&mut self, signal: Id) {
        if self.get(signal).is_none() {
            return;
        }
        for i in 0..self.slots[signal.0 as usize].links.len as usize {
            let e = self.slots[signal.0 as usize].links.get(i).slot;
            if self.reader.is_some_and(|r| r.id.0 == e && !self.has_read(r, signal.0)) {
                continue; // it is about to
            }
            let s = &mut self.slots[e as usize];
            if !std::mem::replace(&mut s.queued, true) {
                let id = (e, s.generation);
                self.enqueue(id);
            }
        }
    }
    fn enqueue(&mut self, id: Id) {
        let depth = self.slots[id.0 as usize].depth as usize;
        if self.queue.len() <= depth {
            self.queue.resize_with(depth + 1, VecDeque::new);
        }
        self.queue[depth].push_back(id);
        self.waiting += 1;
        self.outermost = self.outermost.min(depth);
        self.changes = self.changes.wrapping_add(1).max(1);
    }
    /// The sleeping scope an effect is in.
    fn bed(&self, id: Id) -> Option<u32> {
        if self.asleep.is_empty() {
            return None;
        }
        let mut up = self.slots[id.0 as usize].owner;
        while up != NO_ONE && !self.slots[up as usize].sleeps {
            up = self.slots[up as usize].owner;
        }
        (up != NO_ONE).then_some(up)
    }
    /// Whether an effect has read a signal in its current run.
    fn has_read(&self, o: Observer, signal: u32) -> bool {
        let l = &self.slots[o.id.0 as usize].links;
        (0..o.confirmed.min(l.len)).any(|i| l.get(i as usize).slot == signal)
    }
    /// The next effect to run.
    fn next(&mut self) -> Option<Id> {
        while self.waiting > 0 {
            if let Some(id) = self.queue[self.outermost].pop_front() {
                self.waiting -= 1;
                if self.waits(id) {
                    let Some(bed) = self.bed(id) else { return Some(id) };
                    self.asleep.entry(bed).or_default().push(id);
                    self.parked += 1;
                }
            } else {
                self.outermost += 1;
            }
        }
        self.outermost = 0;
        None
    }
    /// It may have run since it was put into the queue, or be gone.
    fn waits(&self, id: Id) -> bool {
        let s = &self.slots[id.0 as usize];
        s.queued && s.generation == id.1
    }
    /// Everything below `id`, itself last.
    fn branch(&self, id: u32, out: &mut Vec<u32>) {
        for &o in &self.slots[id as usize].owned {
            self.branch(o, out);
        }
        out.push(id);
    }
}

fn rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RT.with(|r| f(&mut r.borrow_mut()))
}

/// Frees everything created inside a scope or a previous effect run, and with `all` the scope itself.
fn free(id: Id, all: bool) {
    // These run while what they may want to read still exists. They can ask for more of the same.
    loop {
        let Some(calls) = rt(|r| {
            if r.get(id).is_none_or(|s| !all && s.owned.is_empty() && s.cleanup.is_empty()) {
                return None;
            }
            let mut calls = vec![];
            if r.cleanups > 0 {
                let mut branch = vec![];
                r.branch(id.0, &mut branch);
                for i in branch {
                    calls.append(&mut r.slots[i as usize].cleanup);
                }
                r.cleanups -= calls.len();
            }
            Some(calls)
        }) else {
            return;
        };
        if calls.is_empty() {
            break;
        }
        calls.into_iter().for_each(|c| c());
    }
    // Everything is dropped outside the borrow: its Drop may touch the runtime. Effects go first, for they may own scopes, such as
    // those of the elements of `each`, whose cleanups still want to read what is out here.
    let Some((gone, effects)) = rt(|r| {
        let mut gone = vec![];
        r.get(id)?;
        if !all {
            // Its own slot stays, and with it the memory of these lists.
            let mut owned = std::mem::take(&mut r.slots[id.0 as usize].owned);
            for o in owned.drain(..) {
                r.branch(o, &mut gone);
            }
            r.slots[id.0 as usize].owned = owned;
        } else {
            r.branch(id.0, &mut gone);
        }
        let effects: Vec<_> = gone.iter().filter_map(|i| if let Body::Effect(f) = &mut r.slots[*i as usize].body { f.take() } else { None }).collect();
        Some((gone, effects))
    }) else {
        return;
    };
    drop(effects);
    let _dropped = rt(|r| {
        let mut bodies = Vec::with_capacity(gone.len());
        for i in gone {
            r.keep_links(i, 0);
            let s = &mut r.slots[i as usize];
            (s.live, s.queued) = (false, false);
            if std::mem::take(&mut s.sleeps) {
                r.parked -= r.asleep.remove(&i).map_or(0, |a| a.len());
            }
            s.generation = s.generation.wrapping_add(1);
            s.owned.clear();
            bodies.push(std::mem::take(&mut s.body));
            r.free.push(i);
        }
        bodies
    });
}

/// A piece of state. Copyable handle; cheap to capture in closures.
pub struct Signal<T>(Id, PhantomData<fn() -> T>);
impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}

/// A value that everything reading it follows. It lives as long as the element or scope it was made in.
#[cfg_attr(feature = "dev", track_caller)]
pub fn signal<T: 'static>(value: T) -> Signal<T> {
    let site = dev::site();
    let body = Body::Value(Rc::new(RefCell::new(value)));
    let s = Signal(rt(|r| r.alloc(body, site)), PhantomData);
    dev::keep(s, site);
    s
}

impl<T: 'static> Signal<T> {
    pub(crate) fn alive(self) -> bool {
        rt(|r| r.get(self.0).is_some())
    }
    fn find(self, track: bool) -> Option<Rc<RefCell<dyn Any>>> {
        let mut late = false;
        let v = rt(|r| r.read(self.0, track, Some(&mut late)));
        if !late {
            return v;
        }
        catch_up(self.0.0);
        rt(|r| r.read(self.0, track, None))
    }
    fn cell(self, track: bool) -> Rc<RefCell<dyn Any>> {
        self.find(track).expect("this signal is gone: it went away with the element or scope it was made in")
    }
    /// Reads and subscribes the running effect.
    #[track_caller]
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        f(self.cell(true).borrow().downcast_ref().unwrap())
    }
    /// The value. Whoever reads it runs again when it changes.
    #[track_caller]
    pub fn get(self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }
    /// Reads without subscribing.
    #[track_caller]
    pub fn peek(self) -> T
    where
        T: Clone,
    {
        self.cell(false).borrow().downcast_ref::<T>().unwrap().clone()
    }
    /// Changes the value in place and tells everyone who read it.
    /// Does nothing when the scope of the signal is gone: work that was started for something may well
    /// finish after it was closed.
    #[track_caller]
    pub fn update(self, f: impl FnOnce(&mut T)) {
        let Some(cell) = self.find(false) else { return };
        f(cell.borrow_mut().downcast_mut().unwrap());
        let by = dev::site();
        rt(|r| {
            if let Some(s) = r.get(self.0) {
                dev::changed(s.site, by);
            }
            r.notify(self.0)
        });
    }
    /// Setting an equal value does nothing at all, and neither does setting one whose scope is gone.
    #[track_caller]
    pub fn set(self, mut v: T)
    where
        T: PartialEq,
    {
        let same = self.find(false).is_none_or(|c| *c.borrow().downcast_ref::<T>().unwrap() == v);
        if !same {
            // The old value is dropped at the very end, when its Drop may do what it likes.
            self.update(|x| std::mem::swap(x, &mut v));
        }
    }
}

/// Works out a memo that waits, and before it the ones it is made from. False if that has to wait itself.
fn catch_up(memo: u32) -> bool {
    let Some((maker, sources)) = rt(|r| {
        let s = &mut r.slots[memo as usize];
        if std::mem::replace(&mut s.checked, r.changes) == r.changes {
            return None;
        }
        let maker = s.maker - 1;
        let links = &r.slots[maker as usize].links;
        let sources: Vec<u32> = (0..links.len as usize).map(|i| links.get(i).slot).filter(|s| r.slots[*s as usize].maker != 0).collect();
        Some((maker, sources))
    }) else {
        return true;
    };
    let mut sure = sources.into_iter().fold(true, |sure, s| catch_up(s) & sure);
    let run = rt(|r| {
        let s = &r.slots[maker as usize];
        if !s.queued || !matches!(s.body, Body::Effect(Some(_))) {
            return None;
        }
        // Something around it that waits may be about to remove it.
        let parked = r.asleep.values().flatten().filter(|e| r.slots[e.0 as usize].depth < s.depth);
        if r.queue[..s.depth as usize].iter().flatten().chain(parked).any(|e| r.waits(*e)) {
            sure = false;
            return None;
        }
        let (id, reader) = ((maker, s.generation), r.reader.or(r.observer));
        Some((id, std::mem::replace(&mut r.reader, reader)))
    });
    if let Some((id, before)) = run {
        run_effect(id);
        rt(|r| r.reader = before);
    }
    rt(|r| r.slots[memo as usize].checked = if sure { r.changes } else { 0 });
    sure
}

fn run_effect(id: Id) {
    free(id, false);
    let Some((mut f, prev, site)) = rt(|r| {
        let s = r.get(id)?;
        s.queued = false;
        let Body::Effect(f) = &mut s.body else { return None };
        let f = f.take()?;
        r.runs = r.runs.wrapping_add(1).max(1);
        let o = Observer { id, run: r.runs, confirmed: 0 };
        let (site, ambient) = (r.slots[id.0 as usize].site, r.slots[id.0 as usize].ambient);
        Some((f, (r.observer.replace(o), r.owner.replace(id), std::mem::replace(&mut r.ambient, ambient)), site))
    }) else {
        return;
    };
    let dev = dev::effect(site);
    f();
    _ = dev;
    let _gone = rt(|r| {
        let o = std::mem::replace(&mut r.observer, prev.0);
        (r.owner, r.ambient) = (prev.1, prev.2);
        // It may have freed itself.
        let Some(Slot { body: Body::Effect(slot), .. }) = r.get(id) else { return Some(f) };
        *slot = Some(f);
        r.keep_links(id.0, o.map_or(0, |o| o.confirmed));
        None
    });
}

/// Runs now, and again whenever a signal it read changes.
#[cfg_attr(feature = "dev", track_caller)]
pub fn effect(f: impl FnMut() + 'static) {
    let site = dev::site();
    let body = Body::Effect(Some(Box::new(f)));
    run_effect(rt(|r| r.alloc(body, site)));
}

/// A derived value: recomputed when its inputs change, only notifies if the result differs.
#[cfg_attr(feature = "dev", track_caller)]
pub fn memo<T: PartialEq + Clone + 'static>(mut f: impl FnMut() -> T + 'static) -> Signal<T> {
    let out: Signal<T> = {
        let site = dev::site();
        Signal(rt(|r| r.alloc(Body::Empty, site)), PhantomData)
    };
    let site = dev::site();
    let body = Body::Effect(Some(Box::new(move || {
        let mut v = Some(f());
        rt(|r| match r.get(out.0) {
            Some(s) if matches!(s.body, Body::Empty) => s.body = Body::Value(Rc::new(RefCell::new(v.take().unwrap()))),
            _ => {}
        });
        if let Some(v) = v {
            out.set(v);
        }
    })));
    let id = rt(|r| {
        let id = r.alloc(body, site);
        r.slots[out.0.0 as usize].maker = id.0 + 1;
        id
    });
    run_effect(id);
    out
}

/// Runs `f` without subscribing the current effect to what it reads.
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    let prev = rt(|r| r.observer.take());
    let out = f();
    rt(|r| r.observer = prev);
    out
}

/// Runs `f` before the surrounding scope or effect run is freed, while its signals can still be read.
pub fn on_cleanup(f: impl FnOnce() + 'static) {
    // Without anything around it, it is dropped, but not in here: that can lead back to this place.
    let _nobody = rt(|r| {
        let Some(o) = r.owner.and_then(|o| r.get(o)) else { return Some(f) };
        o.cleanup.push(Box::new(f));
        r.cleanups += 1;
        None
    });
}

/// Owns everything created inside it until dropped.
#[must_use = "everything made in it goes away with it"]
pub struct Scope(Id);
impl Scope {
    /// Effects in here do not run until it wakes up. However often what they read changed meanwhile, that costs
    /// nothing, and afterwards they run once. Returns whether waking up left something for `flush` to do.
    pub(crate) fn sleep(&self, on: bool) -> bool {
        rt(|r| {
            let Some(s) = r.get(self.0) else { return false };
            if std::mem::replace(&mut s.sleeps, on) == on {
                return false;
            }
            if on {
                return r.asleep.insert(self.0.0, vec![]).is_some();
            }
            let mut woken = r.asleep.remove(&self.0.0).unwrap_or_default();
            r.parked -= woken.len();
            woken.retain(|id| r.waits(*id));
            woken.iter().for_each(|id| r.enqueue(*id));
            !woken.is_empty()
        })
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        // At thread exit the runtime may already be gone, and everything it owned with it. What cleans up
        // may also want the tree and the timers, as an open popover does.
        if RT.try_with(|_| ()).is_ok() && crate::ui::alive() && crate::task::alive() {
            free(self.0, true);
        }
    }
}

/// Runs `f` and gives back a handle that owns all signals, effects and `every` timers made in it.
pub fn scope<R>(f: impl FnOnce() -> R) -> (R, Scope) {
    scope_at(depth(), f)
}
/// How deep what is made now is inside of other things.
pub(crate) fn depth() -> u32 {
    rt(|r| r.depth())
}
/// A scope for something that is made later than what it is in.
pub(crate) fn scope_at<R>(depth: u32, f: impl FnOnce() -> R) -> (R, Scope) {
    let (id, prev) = rt(|r| {
        // Not owned by the current owner: the returned handle decides.
        let owner = r.owner.take();
        let id = r.alloc(Body::Empty, Site::default());
        r.slots[id.0 as usize].depth = depth;
        r.owner = Some(id);
        (id, (r.observer.take(), owner))
    });
    let out = f();
    rt(|r| (r.observer, r.owner) = prev);
    (out, Scope(id))
}

/// Something that applies to all that is built inside `under`, such as the theme of part of a window. Effects made in
/// there remember it, handlers do not: they take it along with `carry`.
pub(crate) fn ambient<T>() -> Option<Signal<T>> {
    rt(|r| {
        let id = r.ambient?;
        r.get(id).is_some().then_some(Signal(id, PhantomData))
    })
}
pub(crate) fn under<T, R>(s: Option<Signal<T>>, f: impl FnOnce() -> R) -> R {
    let old = rt(|r| std::mem::replace(&mut r.ambient, s.map(|s| s.0)));
    let out = f();
    rt(|r| r.ambient = old);
    out
}
/// `f` as it would run here, for calling it later from anywhere.
pub(crate) fn carry<A, R>(f: impl Fn(A) -> R + 'static) -> impl Fn(A) -> R + 'static {
    let here = ambient::<()>();
    move |a| if here.is_some() { under(here, || f(a)) } else { f(a) }
}

/// A signal that belongs to nobody and lives as long as the app.
pub(crate) fn global<T: 'static>(v: T) -> Signal<T> {
    let (s, keep) = scope(|| signal(v));
    std::mem::forget(keep);
    s
}

/// Runs waiting effects until nothing changes any more.
pub(crate) fn flush() -> bool {
    for n in 0..10_000_000 {
        let Some(id) = rt(Runtime::next) else { return n > 0 };
        run_effect(id);
    }
    endless()
}
#[cold]
fn endless() -> ! {
    let at = rt(Runtime::next).map_or(String::new(), |id| dev::place(rt(|r| r.slots[id.0 as usize].site)));
    panic!("effects keep triggering each other{at}. One that also changes what it reads can read it in `untrack`.");
}

/// Whether effects wait for the next `flush`.
pub(crate) fn waiting() -> bool {
    rt(|r| r.waiting > 0)
}

/// Puts things right after app code panicked half way through an effect.
#[cfg(feature = "dev")]
pub(crate) fn recover() {
    rt(|r| (r.observer, r.owner, r.reader, r.ambient) = (None, None, None, None));
}
/// Who owns what is created now.
#[cfg(feature = "dev")]
pub(crate) fn owner() -> Option<Id> {
    rt(|r| r.owner)
}
#[cfg(feature = "dev")]
impl<T: 'static> Signal<T> {
    pub(crate) fn peek_with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        f(self.cell(false).borrow().downcast_ref().unwrap())
    }
    /// Changes the value without telling anyone.
    pub(crate) fn poke(self, f: impl FnOnce(&mut T)) {
        f(self.cell(false).borrow_mut().downcast_mut().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_readers_rerun() {
        let (a, b) = (signal(1), signal(10));
        let runs = Rc::new(Cell::new(0));
        let r = runs.clone();
        effect(move || {
            a.get();
            r.set(r.get() + 1)
        });
        b.set(11);
        flush();
        assert_eq!(runs.get(), 1);
        a.set(1); // equal: nothing
        flush();
        assert_eq!(runs.get(), 1);
        a.set(2);
        a.set(3); // batched
        flush();
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn dependencies_follow_branches() {
        let (on, a) = (signal(true), signal(0));
        let runs = Rc::new(Cell::new(0));
        let r = runs.clone();
        effect(move || {
            r.set(r.get() + 1);
            if on.get() {
                a.get();
            }
        });
        on.set(false);
        flush();
        a.set(5);
        flush();
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn scope_frees_effects_and_runs_cleanup() {
        let a = signal(0);
        let runs = Rc::new(Cell::new(0));
        let (r, c) = (runs.clone(), Rc::new(Cell::new(false)));
        let c2 = c.clone();
        let (_, s) = scope(move || {
            effect(move || {
                a.get();
                r.set(r.get() + 1)
            });
            on_cleanup(move || c2.set(true));
        });
        drop(s);
        a.set(1);
        flush();
        assert_eq!((runs.get(), c.get()), (1, true));
    }

    #[test]
    fn memo_stops_equal_results() {
        let a = signal(1);
        let even = memo(move || a.get() % 2 == 0);
        let runs = Rc::new(Cell::new(0));
        let r = runs.clone();
        effect(move || {
            even.get();
            r.set(r.get() + 1)
        });
        a.set(3);
        flush();
        assert_eq!(runs.get(), 1);
        a.set(4);
        flush();
        assert_eq!(runs.get(), 2);
        assert!(even.peek());
    }

    #[test]
    fn links_survive_many_readers_coming_and_going() {
        let s: Vec<_> = (0..7).map(|i| signal(i)).collect();
        let picks: Vec<_> = (0..40).map(|_| signal(0usize)).collect();
        let sums = Rc::new(RefCell::new(vec![0; 40]));
        let mut scopes: Vec<_> = (0..40).map(|e| {
            let (s, p, sums) = (s.clone(), picks[e], sums.clone());
            Some(scope(move || effect(move || {
                let n = p.get();
                sums.borrow_mut()[e] = (0..=n % 5).map(|k| s[(n * 3 + k * (e % 3 + 1)) % 7].get()).sum();
            })).1)
        }).collect();
        let mut x = 1u32;
        for round in 0..400 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let (a, b) = ((x >> 8) as usize, (x >> 16) as usize);
            picks[a % 40].set(b % 50);
            s[b % 7].set(round);
            if round % 37 == 0 {
                scopes[a % 40] = None;
            }
            flush();
            for e in (0..40).filter(|e| scopes[*e].is_some()) {
                let n = picks[e].peek();
                let want: i32 = (0..=n % 5).map(|k| s[(n * 3 + k * (e % 3 + 1)) % 7].peek()).sum();
                assert_eq!(sums.borrow()[e], want, "effect {e} in round {round}");
            }
        }
        scopes.clear();
        rt(|r| assert!(s.iter().all(|s| r.slots[s.0.0 as usize].links.len == 0)));
    }

    #[test]
    fn outer_effects_run_before_the_ones_inside() {
        let v = signal(Some(1));
        let (_, first) = scope(|| effect(move || _ = v.get()));
        let (_, second) = scope(|| effect(move || _ = v.get()));
        effect(move || {
            if v.get().is_some() {
                effect(move || _ = v.get().expect("the outer effect should have removed this one"));
            }
        });
        // Letting go of earlier readers changes the order of the remaining ones.
        drop((first, second));
        v.set(None);
        flush();
    }

    #[test]
    fn cleanup_can_still_read_what_it_belongs_to() {
        let seen = Rc::new(Cell::new(0));
        let s2 = seen.clone();
        let (_, s) = scope(move || {
            let a = signal(5);
            on_cleanup(move || s2.set(a.peek()));
        });
        drop(s);
        assert_eq!(seen.get(), 5);
        // Also from a scope that an effect in there keeps, as `each` does.
        let s2 = seen.clone();
        let (_, s) = scope(move || {
            let (a, mut kept) = (signal(7), vec![]);
            effect(move || {
                let s2 = s2.clone();
                kept.push(scope(move || on_cleanup(move || s2.set(a.peek()))));
            });
        });
        flush();
        drop(s);
        assert_eq!(seen.get(), 7);
    }

    #[test]
    fn a_memo_is_never_behind_what_it_was_made_from() {
        let items = signal(vec![1, 2, 3]);
        let len = memo(move || items.with(|i| i.len()));
        let last = memo(move || len.get() - 1);
        let (seen, s) = (Rc::new(RefCell::new(vec![])), Rc::new(Cell::new(0)));
        let (log, runs) = (seen.clone(), s.clone());
        // Reads the list first, so it is told first.
        effect(move || {
            runs.set(runs.get() + 1);
            log.borrow_mut().push(items.with(|i| i[last.get()]));
        });
        items.set(vec![7]);
        assert_eq!((len.get(), last.get()), (1, 0), "up to date at once, also outside of effects");
        flush();
        items.set(vec![5, 6]);
        flush();
        items.set(vec![5, 8]);
        flush();
        assert_eq!((&seen.borrow()[..], s.get()), (&[3, 7, 6, 8][..], 4), "and nothing runs twice for one change");
    }

    /// Any graph of memos and effects against working everything out by hand.
    #[test]
    fn any_graph_is_right_after_every_change() {
        use crate::testing::{dice, rounds};
        /// Reads one value, and depending on it one of two others.
        #[derive(Clone, Copy)]
        struct Rule([usize; 3]);
        impl Rule {
            fn work(self, mut read: impl FnMut(usize) -> i64) -> i64 {
                let a = read(self.0[0]);
                (a * 3 + read(self.0[1 + a.rem_euclid(2) as usize])) % 11
            }
        }
        #[derive(Default)]
        struct Seen {
            runs: Cell<u32>,
            value: Cell<i64>,
        }
        type Rules = Rc<Vec<Rule>>;
        /// What value `i` has to be: first the plain signals, then the memos.
        fn right(i: usize, plain: &[Signal<i64>], rules: &Rules) -> i64 {
            if i < plain.len() { plain[i].peek() } else { rules[i - plain.len()].work(|i| right(i, plain, rules)) }
        }
        let mut roll = dice();
        for _ in 0..rounds(60) {
            let plain: Rc<Vec<_>> = Rc::new((0..5).map(|i| signal(i)).collect());
            let copy = signal(0);
            let mut views: Vec<(Rules, Vec<Signal<i64>>, Vec<(Rule, Rc<Seen>)>, Rc<Cell<i64>>, Scope)> = vec![];
            for _ in 0..80 {
                match roll(12) {
                    0 | 1 if views.len() < 6 => {
                        let rule = |roll: &mut dyn FnMut(usize) -> usize, n: usize| Rule(std::array::from_fn(|_| roll(n)));
                        let rules: Rules = Rc::new((0..roll(9)).map(|i| rule(&mut roll, 5 + i)).collect());
                        let effects: Vec<_> = (0..1 + roll(6)).map(|_| (rule(&mut roll, 5 + rules.len()), Rc::new(Seen::default()))).collect();
                        let (outer, late, alive) = (roll(5 + rules.len()), roll(3) == 0, Rc::new(Cell::new(0)));
                        let ((all, ()), s) = scope(|| {
                            let mut all = plain.to_vec();
                            for r in rules.iter().copied() {
                                let from = all.clone();
                                all.push(memo(move || r.work(|i| from[i].get())));
                            }
                            for (r, seen) in effects.iter().cloned() {
                                let from = all.clone();
                                effect(move || {
                                    seen.runs.set(seen.runs.get() + 1);
                                    seen.value.set(r.work(|i| from[i].get()));
                                });
                            }
                            // What is made in an effect never sees that this should have been removed.
                            let (o, plain, rules, alive) = (all[outer], plain.clone(), rules.clone(), alive.clone());
                            effect(move || {
                                let was = o.get();
                                if late {
                                    copy.set(was);
                                }
                                for _ in 0..was {
                                    let (plain, rules) = (plain.clone(), rules.clone());
                                    alive.set(alive.get() + 1);
                                    let alive = alive.clone();
                                    on_cleanup(move || alive.set(alive.get() - 1));
                                    effect(move || {
                                        assert_eq!(o.get(), was);
                                        assert_eq!(right(outer, &plain, &rules), was);
                                        copy.get();
                                    });
                                }
                            });
                            (all, ())
                        });
                        flush();
                        views.push((rules, all, effects, alive, s));
                    }
                    2 if !views.is_empty() => _ = views.swap_remove(roll(views.len())),
                    // Read before anything was worked out.
                    3 if !views.is_empty() => {
                        let (rules, all, ..) = &views[roll(views.len())];
                        let i = roll(all.len());
                        assert_eq!(all[i].peek(), right(i, &plain, rules));
                    }
                    4..8 => plain[roll(5)].set(roll(9) as i64),
                    _ => {
                        views.iter().flat_map(|v| &v.2).for_each(|e| e.1.runs.set(0));
                        flush();
                        assert!(!waiting());
                        for (rules, all, effects, ..) in &views {
                            (0..all.len()).for_each(|i| assert_eq!(all[i].peek(), right(i, &plain, rules)));
                            for (r, seen) in effects {
                                assert_eq!(seen.value.get(), r.work(|i| right(i, &plain, rules)));
                                assert!(seen.runs.get() <= 1, "ran {} times for one change", seen.runs.get());
                            }
                        }
                    }
                }
            }
            let left: Vec<_> = views.into_iter().map(|v| v.3).collect();
            assert!(left.iter().all(|a| a.get() == 0), "whatever ran is cleaned up");
        }
        rt(|r| {
            // Only the plain signals are left, and nobody listens to them.
            assert!(r.slots.iter().filter(|s| s.live).all(|s| s.links.len == 0 && matches!(s.body, Body::Value(_))));
        });
    }
    #[test]
    fn what_sleeps_runs_once_on_waking() {
        let (a, runs) = (signal(1), signal(0));
        let ((twice, seen), bed) = scope(|| {
            let (twice, seen) = (memo(move || a.get() * 2), signal(0));
            effect(move || {
                seen.set(twice.get());
                runs.update(|r| *r += 1);
            });
            (twice, seen)
        });
        bed.sleep(true);
        for i in 2..9 {
            a.set(i);
            flush();
        }
        assert_eq!((seen.peek(), runs.peek()), (2, 1));
        // A memo is right even there, if somebody asks.
        assert_eq!(twice.peek(), 16);
        flush();
        assert!(bed.sleep(false));
        flush();
        assert_eq!((seen.peek(), runs.peek()), (16, 2));
        a.set(9);
        flush();
        assert_eq!(seen.peek(), 18);
        bed.sleep(true);
        a.set(10);
        flush();
        drop(bed);
        assert!(!waiting());
    }
}
