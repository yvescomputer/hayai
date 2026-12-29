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
use std::{
    any::TypeId,
    cell::{Cell, UnsafeCell},
    collections::VecDeque,
    marker::PhantomData,
    mem::{MaybeUninit, align_of, needs_drop, size_of},
    ptr::{self, NonNull},
};

type Id = (u32, u32); // slot, generation
const NO_ONE: u32 = u32::MAX;
const INLINE_VAL: usize = 32;
const INLINE_FN: usize = 24;
const VAL_PAGE: usize = 256;

/// A list that needs no memory of its own while it has one entry, as most have here.
#[derive(Default)]
struct Few<T> {
    len: u32,
    first: T,
    rest: Vec<T>,
}
impl<T: Copy> Few<T> {
    #[inline]
    fn get(&self, i: usize) -> T {
        if i == 0 { self.first } else { self.rest[i - 1] }
    }
    #[inline]
    fn at(&mut self, i: usize) -> &mut T {
        if i == 0 { &mut self.first } else { &mut self.rest[i - 1] }
    }
    #[inline]
    fn push(&mut self, v: T) {
        if self.len == 0 { self.first = v } else { self.rest.push(v) }
        self.len += 1;
    }
    #[inline]
    fn pop(&mut self) -> Option<T> {
        self.len = self.len.checked_sub(1)?;
        Some(if self.len == 0 { self.first } else { self.rest.pop().unwrap() })
    }
    #[inline]
    fn clear(&mut self) {
        if self.len > 1 {
            self.rest.clear();
        }
        self.len = 0;
    }
}

/// One end of "effect reads signal": the slot at the other end, and which of its links points back.
#[derive(Clone, Copy, Default)]
struct Link {
    slot: u32,
    back: u32,
}

#[inline]
const fn is_inline_val<T>() -> bool {
    size_of::<T>() <= INLINE_VAL && align_of::<T>() <= align_of::<RawBuf<INLINE_VAL>>()
}
#[inline]
const fn is_inline_fn<F>() -> bool {
    size_of::<F>() <= INLINE_FN && align_of::<F>() <= align_of::<RawBuf<INLINE_FN>>()
}

/// 8-byte aligned raw byte storage that preserves uninitialized bytes and pointer provenance under Miri.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct RawBuf<const N: usize>([MaybeUninit<u8>; N]);

/// One signal's value, stored in fixed-size heap pages so references stay valid while `Runtime` grows
/// or is re-entered from `Signal::with` / `Signal::update`.
///
/// Small values (`<= 32` bytes, align `<= 8`) live inline in `data`; larger or over-aligned values
/// store a `*mut T` from `Box::into_raw`.
struct ValCell {
    type_id: Cell<TypeId>,
    /// Drops the stored value in place (or frees the Box). `None` when empty or inline `!needs_drop`.
    drop: Cell<Option<unsafe fn(*mut u8)>>,
    /// 0 = unborrowed, >0 = shared borrows, -1 = mutably borrowed.
    borrow: Cell<i32>,
    /// Freed while borrowed: the last guard drops the value and returns `val_idx` to `free_vals`.
    dead: Cell<bool>,
    data: UnsafeCell<RawBuf<INLINE_VAL>>,
}

impl ValCell {
    fn empty() -> Self {
        ValCell {
            type_id: Cell::new(TypeId::of::<()>()),
            drop: Cell::new(None),
            borrow: Cell::new(0),
            dead: Cell::new(false),
            data: UnsafeCell::new(RawBuf([MaybeUninit::uninit(); INLINE_VAL])),
        }
    }

    #[inline]
    fn write<T: 'static>(&self, value: T) {
        self.type_id.set(TypeId::of::<T>());
        self.borrow.set(0);
        self.dead.set(false);
        if is_inline_val::<T>() {
            // SAFETY: `self.data` is 8-byte aligned and 32 bytes wide, and `is_inline_val::<T>()` checked fit.
            unsafe { self.data.get().cast::<T>().write(value) };
            self.drop.set(if needs_drop::<T>() { Some(drop_inline::<T>) } else { None });
        } else {
            let p = Box::into_raw(Box::new(value));
            // SAFETY: `self.data` is 8-byte aligned and at least pointer-sized.
            unsafe { self.data.get().cast::<*mut T>().write(p) };
            self.drop.set(Some(drop_boxed::<T>));
        }
    }
}

unsafe fn drop_inline<T>(p: *mut u8) {
    // SAFETY: Caller guarantees `p` points to an initialized `T` aligned for `T`.
    unsafe { ptr::drop_in_place(p.cast::<T>()) };
}
unsafe fn drop_boxed<T>(p: *mut u8) {
    // SAFETY: Caller guarantees `p` holds a `*mut T` produced by `Box::into_raw`.
    unsafe { drop(Box::from_raw(*p.cast::<*mut T>())) };
}

/// A value moved out of a `ValCell` so its `Drop` runs outside the `RT` borrow.
struct DeferredDrop {
    raw: RawBuf<INLINE_VAL>,
    drop: unsafe fn(*mut u8),
}
impl Drop for DeferredDrop {
    fn drop(&mut self) {
        // SAFETY: `self.raw` holds the bitwise-moved value (inline or boxed pointer) matching `self.drop`.
        unsafe { (self.drop)(self.raw.0.as_mut_ptr().cast()) };
    }
}

/// Shared borrow guard for a `ValCell`, keeping `RT` unborrowed while user code reads `&T`.
struct ReadGuard {
    val_idx: u32,
    cell: NonNull<ValCell>,
}
impl ReadGuard {
    #[inline]
    unsafe fn new<T: 'static>(val_idx: u32, cell: NonNull<ValCell>) -> Self {
        // SAFETY: `cell` points into a stable heap `ValPage` kept alive while borrowed.
        let c = unsafe { cell.as_ref() };
        assert!(c.type_id.get() == TypeId::of::<T>(), "signal type mismatch");
        let b = c.borrow.get();
        assert!(b >= 0, "signal is already mutably borrowed");
        c.borrow.set(b.checked_add(1).expect("too many signal borrows"));
        ReadGuard { val_idx, cell }
    }
    #[inline]
    unsafe fn get<T: 'static>(&self) -> &T {
        // SAFETY: `ReadGuard::new` verified `TypeId` and incremented the shared borrow count.
        let c = unsafe { self.cell.as_ref() };
        unsafe {
            if is_inline_val::<T>() {
                &*c.data.get().cast::<T>()
            } else {
                &**c.data.get().cast::<*mut T>()
            }
        }
    }
}
impl Drop for ReadGuard {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: `cell` stays alive until `borrow` reaches 0.
        let c = unsafe { self.cell.as_ref() };
        let b = c.borrow.get() - 1;
        c.borrow.set(b);
        if b == 0 && c.dead.get() {
            finish_dead_val(self.val_idx, self.cell);
        }
    }
}

/// Mutable borrow guard for a `ValCell`, keeping `RT` unborrowed while user code mutates `&mut T`.
struct WriteGuard {
    val_idx: u32,
    cell: NonNull<ValCell>,
}
impl WriteGuard {
    #[inline]
    unsafe fn new<T: 'static>(val_idx: u32, cell: NonNull<ValCell>) -> Self {
        // SAFETY: `cell` points into a stable heap `ValPage` kept alive while borrowed.
        let c = unsafe { cell.as_ref() };
        assert!(c.type_id.get() == TypeId::of::<T>(), "signal type mismatch");
        assert!(c.borrow.get() == 0, "signal is already borrowed");
        c.borrow.set(-1);
        WriteGuard { val_idx, cell }
    }
    #[inline]
    unsafe fn get_mut<T: 'static>(&mut self) -> &mut T {
        // SAFETY: `WriteGuard::new` verified `TypeId` and acquired exclusive `-1` borrow.
        let c = unsafe { self.cell.as_ref() };
        unsafe {
            if is_inline_val::<T>() {
                &mut *c.data.get().cast::<T>()
            } else {
                &mut **c.data.get().cast::<*mut T>()
            }
        }
    }
}
impl Drop for WriteGuard {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: `cell` stays alive until `borrow` returns to 0.
        let c = unsafe { self.cell.as_ref() };
        c.borrow.set(0);
        if c.dead.get() {
            finish_dead_val(self.val_idx, self.cell);
        }
    }
}

#[cold]
#[inline(never)]
fn finish_dead_val(val_idx: u32, cell: NonNull<ValCell>) {
    // SAFETY: The last borrow just ended, so we have exclusive access to `cell`.
    let c = unsafe { cell.as_ref() };
    c.dead.set(false);
    let drop_later = c.drop.replace(None).map(|drop| DeferredDrop {
        // SAFETY: `c.data` holds an initialized value matching `drop`, and we just cleared `c.drop`.
        raw: unsafe { *c.data.get() },
        drop,
    });
    let p = RT_PTR.get();
    if !p.is_null() {
        rt(|r| r.free_vals.push(val_idx));
    }
    drop(drop_later);
}

struct FnVtable {
    call: unsafe fn(*mut u8),
    /// `None` when stored inline and `!needs_drop::<F>()`.
    drop: Option<unsafe fn(*mut u8)>,
}

/// Effect closure stored inline up to 24 bytes (align <= 8), boxed otherwise.
struct InlineFn {
    vtable: &'static FnVtable,
    data: RawBuf<INLINE_FN>,
}

unsafe fn call_inline_fn<F: FnMut()>(p: *mut u8) {
    // SAFETY: `p` points to a live inline `F`.
    unsafe { (&mut *p.cast::<F>())() };
}
unsafe fn call_boxed_fn<F: FnMut()>(p: *mut u8) {
    // SAFETY: `p` holds a `*mut F` from `Box::into_raw`.
    unsafe { (&mut **p.cast::<*mut F>())() };
}

impl InlineFn {
    #[inline]
    fn new<F: FnMut() + 'static>(f: F) -> Self {
        let mut data = RawBuf([MaybeUninit::uninit(); INLINE_FN]);
        if is_inline_fn::<F>() {
            let vtable = const {
                &FnVtable {
                    call: call_inline_fn::<F>,
                    drop: if needs_drop::<F>() { Some(drop_inline::<F>) } else { None },
                }
            };
            // SAFETY: `data` is 8-byte aligned and 24 bytes wide, and `is_inline_fn::<F>()` checked fit.
            unsafe { data.0.as_mut_ptr().cast::<F>().write(f) };
            InlineFn { vtable, data }
        } else {
            let vtable = const { &FnVtable { call: call_boxed_fn::<F>, drop: Some(drop_boxed::<F>) } };
            // SAFETY: `data` is 8-byte aligned and at least pointer-sized.
            unsafe { data.0.as_mut_ptr().cast::<*mut F>().write(Box::into_raw(Box::new(f))) };
            InlineFn { vtable, data }
        }
    }
    #[inline]
    fn call(&mut self) {
        // SAFETY: `self.data` holds a live value matching `self.vtable`.
        unsafe { (self.vtable.call)(self.data.0.as_mut_ptr().cast()) };
    }
    #[inline]
    fn needs_drop(&self) -> bool {
        self.vtable.drop.is_some()
    }
}
impl Drop for InlineFn {
    #[inline]
    fn drop(&mut self) {
        if let Some(drop_fn) = self.vtable.drop {
            // SAFETY: `self.data` holds a live value matching `self.vtable`.
            unsafe { drop_fn(self.data.0.as_mut_ptr().cast()) };
        }
    }
}

struct Slot {
    // Hot read fields kept together at the start of the struct (one cache line).
    generation: u32,
    /// Index into `Runtime::vals`, or `NO_ONE` if this slot does not hold a value.
    val_idx: u32,
    /// The effect that works this memo out, 0 for other signals: number + 1.
    maker: u32,
    /// The state of affairs for which this memo is known to be right.
    checked: u32,
    /// The effect run that last read this signal.
    seen: u32,
    live: bool,
    queued: bool,
    /// A scope whose effects wait, see `Scope::sleep`.
    sleeps: bool,
    has_cleanup: bool,
    /// The effect or scope that frees this one.
    owner: u32,
    /// How many effects and scopes it was made in.
    depth: u32,
    /// Intrusive singly-linked list of owned children, preserving creation order without allocations.
    first_child: u32,
    last_child: u32,
    next_sibling: u32,
    /// Of an effect: what applied where it was made, see `ambient`. `ambient_slot == NO_ONE` means None.
    ambient_slot: u32,
    ambient_gen: u32,
    /// Effect closure (taken out while it runs), or `None` for scopes/values.
    effect: Option<InlineFn>,
    /// For a signal its readers, for an effect what it read.
    links: Few<Link>,
    site: Site,
}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            generation: 0,
            val_idx: NO_ONE,
            maker: 0,
            checked: 0,
            seen: 0,
            live: false,
            queued: false,
            sleeps: false,
            has_cleanup: false,
            owner: NO_ONE,
            depth: 0,
            first_child: NO_ONE,
            last_child: NO_ONE,
            next_sibling: NO_ONE,
            ambient_slot: NO_ONE,
            ambient_gen: 0,
            effect: None,
            links: Few::default(),
            site: Site::default(),
        }
    }
}

impl Slot {
    #[inline]
    fn ambient(&self) -> Option<Id> {
        (self.ambient_slot != NO_ONE).then_some((self.ambient_slot, self.ambient_gen))
    }
    #[inline]
    fn set_ambient(&mut self, a: Option<Id>) {
        match a {
            Some((s, g)) => (self.ambient_slot, self.ambient_gen) = (s, g),
            None => self.ambient_slot = NO_ONE,
        }
    }
}

#[derive(Clone, Copy)]
struct Observer {
    id: Id,
    run: u32,
    /// How many of its links are confirmed in this run.
    confirmed: u32,
}

struct Runtime {
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// Fixed-size pages of `VAL_PAGE` `ValCell`s, kept at stable heap addresses.
    vals: Vec<NonNull<ValCell>>,
    val_len: u32,
    free_vals: Vec<u32>,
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
    asleep: Option<Box<FxHashMap<u32, Vec<Id>>>>,
    parked: usize,
    runs: u32,
    cleanup_map: Option<Box<FxHashMap<u32, Vec<Box<dyn FnOnce()>>>>>,
    cleanups: usize,
}

impl Runtime {
    const fn new() -> Self {
        Runtime {
            slots: Vec::new(),
            free: Vec::new(),
            vals: Vec::new(),
            val_len: 0,
            free_vals: Vec::new(),
            observer: None,
            owner: None,
            ambient: None,
            queue: Vec::new(),
            waiting: 0,
            outermost: 0,
            changes: 0,
            reader: None,
            asleep: None,
            parked: 0,
            runs: 0,
            cleanup_map: None,
            cleanups: 0,
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let mut pages = std::mem::take(&mut self.vals);
        for page in pages.drain(..) {
            // SAFETY: Each page was allocated as `Box<[ValCell; VAL_PAGE]>` via `into_boxed_slice`.
            let slice = unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(page.as_ptr(), VAL_PAGE)) };
            for c in slice.iter() {
                if let Some(drop_fn) = c.drop.replace(None) {
                    // SAFETY: `c.data` holds a live value matching `drop_fn`.
                    unsafe { drop_fn(c.data.get().cast()) };
                }
            }
        }
    }
}

/// Keeps the borrow flag outside `UnsafeCell<Runtime>` so `&mut Runtime` never aliases `borrowed`.
struct RtCell {
    borrowed: Cell<bool>,
    inner: UnsafeCell<Runtime>,
}

struct RtCleanup;
impl Drop for RtCleanup {
    fn drop(&mut self) {
        let p = RT_PTR.replace(ptr::null_mut());
        if !p.is_null() {
            // SAFETY: `p` was created via `Box::into_raw` in `rt_init` for this thread only.
            unsafe { drop(Box::from_raw(p)) };
        }
    }
}

// `!needs_drop` const TLS pointer avoids Rust's TLS destructor-state function call on every access.
// `RT_CLEANUP` drops the boxed `RtCell` once when the thread exits.
thread_local! {
    static RT_PTR: Cell<*mut RtCell> = const { Cell::new(ptr::null_mut()) };
    static RT_CLEANUP: Cell<Option<RtCleanup>> = const { Cell::new(None) };
}

#[cold]
#[inline(never)]
fn rt_init() -> *mut RtCell {
    let p = Box::into_raw(Box::new(RtCell {
        borrowed: Cell::new(false),
        inner: UnsafeCell::new(Runtime::new()),
    }));
    RT_PTR.set(p);
    _ = RT_CLEANUP.try_with(|c| c.set(Some(RtCleanup)));
    p
}

#[inline(always)]
fn rt_ptr() -> *mut RtCell {
    let p = RT_PTR.get();
    if p.is_null() { rt_init() } else { p }
}

impl Runtime {
    #[inline]
    fn val_ptr(&self, val_idx: u32) -> NonNull<ValCell> {
        let page = self.vals[(val_idx as usize) / VAL_PAGE];
        // SAFETY: `val_idx` was produced by `alloc_val`, so its page exists and offset < VAL_PAGE.
        unsafe { NonNull::new_unchecked(page.as_ptr().add((val_idx as usize) % VAL_PAGE)) }
    }

    #[inline]
    fn alloc_val<T: 'static>(&mut self, value: T) -> u32 {
        let idx = match self.free_vals.pop() {
            Some(i) => i,
            None => {
                let i = self.val_len;
                let page_idx = (i as usize) / VAL_PAGE;
                if page_idx >= self.vals.len() {
                    self.grow_vals();
                }
                self.val_len = i.checked_add(1).expect("too many signal values");
                i
            }
        };
        // SAFETY: `idx` is freshly allocated and exclusively owned by `Runtime`.
        unsafe { self.val_ptr(idx).as_ref() }.write(value);
        idx
    }

    #[cold]
    #[inline(never)]
    fn grow_vals(&mut self) {
        let mut v = Vec::with_capacity(VAL_PAGE);
        v.resize_with(VAL_PAGE, ValCell::empty);
        let ptr = Box::into_raw(v.into_boxed_slice()) as *mut ValCell;
        // SAFETY: `Box::into_raw` is non-null.
        self.vals.push(unsafe { NonNull::new_unchecked(ptr) });
    }

    #[inline]
    fn alloc(&mut self, val_idx: u32, site: Site) -> Id {
        let i = self.free.pop().unwrap_or_else(|| {
            assert!(self.slots.len() < NO_ONE as usize, "too many reactive slots");
            self.slots.push(Slot::default());
            self.slots.len() as u32 - 1
        });
        let (owner, depth) = match self.owner {
            Some(o) => {
                let os = &self.slots[o.0 as usize];
                if os.live && os.generation == o.1 { (o.0, os.depth + 1) } else { (NO_ONE, os.depth + 1) }
            }
            None => (NO_ONE, 0),
        };
        let s = &mut self.slots[i as usize];
        s.live = true;
        s.val_idx = val_idx;
        s.effect = None;
        s.owner = owner;
        s.depth = depth;
        s.maker = 0;
        s.checked = 0;
        s.seen = 0;
        s.site = site;
        s.set_ambient(self.ambient);
        s.first_child = NO_ONE;
        s.last_child = NO_ONE;
        s.next_sibling = NO_ONE;
        let id = (i, s.generation);
        if owner != NO_ONE {
            let last = self.slots[owner as usize].last_child;
            if last == NO_ONE {
                self.slots[owner as usize].first_child = i;
            } else {
                self.slots[last as usize].next_sibling = i;
            }
            self.slots[owner as usize].last_child = i;
        }
        id
    }
    /// Of what is made now.
    fn depth(&self) -> u32 {
        self.owner.map_or(0, |o| self.slots[o.0 as usize].depth + 1)
    }
    #[inline]
    fn get(&mut self, id: Id) -> Option<&mut Slot> {
        self.slots.get_mut(id.0 as usize).filter(|s| s.live && s.generation == id.1)
    }
    /// Untracked value lookup (used by `peek`, `set`, `update`).
    #[inline]
    fn read_untracked(&self, id: Id, late: Option<&mut bool>) -> Option<(u32, NonNull<ValCell>)> {
        let s = self.slots.get(id.0 as usize)?;
        let val_idx = s.val_idx;
        if val_idx == NO_ONE || s.generation != id.1 {
            return None;
        }
        if s.maker != 0 && self.waiting + self.parked > 0 && s.checked != self.changes && let Some(late) = late {
            *late = true;
            return None;
        }
        Some((val_idx, self.val_ptr(val_idx)))
    }
    /// The value of a signal. For a memo that may have to be worked out again there is none, but `late` is set.
    #[inline]
    fn read(&mut self, id: Id, track: bool, late: Option<&mut bool>) -> Option<(u32, NonNull<ValCell>)> {
        let s = self.slots.get(id.0 as usize)?;
        let val_idx = s.val_idx;
        if val_idx == NO_ONE || s.generation != id.1 {
            return None;
        }
        if s.maker != 0 && self.waiting + self.parked > 0 && s.checked != self.changes && let Some(late) = late {
            *late = true;
            return None;
        }
        let ptr = self.val_ptr(val_idx);
        if track {
            self.track(id.0);
        }
        Some((val_idx, ptr))
    }
    /// The running effect read `signal`.
    #[inline]
    fn track(&mut self, signal: u32) {
        let Some(o) = self.observer else { return };
        let sig = &mut self.slots[signal as usize];
        if sig.seen == o.run {
            return;
        }
        sig.seen = o.run;
        let e = &self.slots[o.id.0 as usize];
        if !e.live || e.generation != o.id.1 {
            return;
        }
        if o.confirmed < e.links.len && e.links.get(o.confirmed as usize).slot == signal {
            self.observer = Some(Observer { confirmed: o.confirmed + 1, ..o });
            return;
        }
        self.track_new(o, signal);
    }
    #[inline]
    fn track_new(&mut self, o: Observer, signal: u32) {
        // From here on it reads something else than last time.
        if self.slots[o.id.0 as usize].links.len > o.confirmed {
            self.keep_links(o.id.0, o.confirmed);
        }
        let (at, back) = (self.slots[o.id.0 as usize].links.len, self.slots[signal as usize].links.len);
        self.slots[signal as usize].links.push(Link { slot: o.id.0, back: at });
        self.slots[o.id.0 as usize].links.push(Link { slot: signal, back });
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
        let len = self.slots[signal.0 as usize].links.len as usize;
        if len == 0 {
            return;
        }
        let reader = self.reader;
        let mut enqueued = false;
        for i in 0..len {
            let e = self.slots[signal.0 as usize].links.get(i).slot;
            if let Some(r) = reader && r.id.0 == e && !self.has_read(r, signal.0) {
                continue; // it is about to
            }
            let s = &mut self.slots[e as usize];
            if !s.queued {
                s.queued = true;
                let id = (e, s.generation);
                let depth = s.depth as usize;
                if self.queue.len() <= depth {
                    self.queue.resize_with(depth + 1, VecDeque::new);
                }
                self.queue[depth].push_back(id);
                self.waiting += 1;
                if depth < self.outermost {
                    self.outermost = depth;
                }
                enqueued = true;
            }
        }
        if enqueued {
            self.changes = self.changes.wrapping_add(1).max(1);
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
    #[inline]
    fn bed(&self, id: Id) -> Option<u32> {
        let asleep = self.asleep.as_ref()?;
        if asleep.is_empty() {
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
                    self.asleep.get_or_insert_default().entry(bed).or_default().push(id);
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
    #[inline]
    fn waits(&self, id: Id) -> bool {
        let s = &self.slots[id.0 as usize];
        s.queued && s.generation == id.1
    }
    /// Everything below `id`, itself last.
    fn branch(&self, id: u32, out: &mut Vec<u32>) {
        let mut c = self.slots[id as usize].first_child;
        while c != NO_ONE {
            if self.slots[c as usize].first_child != NO_ONE {
                self.branch(c, out);
            } else {
                out.push(c);
            }
            c = self.slots[c as usize].next_sibling;
        }
        out.push(id);
    }
    /// Frees everything in `gone` after any `needs_drop` effect bodies have already been dropped.
    /// Returns any values whose `Drop` must run outside the `RT` borrow.
    fn teardown(&mut self, gone: &[u32]) -> Vec<DeferredDrop> {
        let mut bodies = Vec::new();
        for &i in gone {
            let s = &mut self.slots[i as usize];
            s.live = false;
            s.queued = false;
            s.generation = s.generation.wrapping_add(1);
            s.first_child = NO_ONE;
            s.last_child = NO_ONE;
            if std::mem::take(&mut s.sleeps) {
                if let Some(asleep) = &mut self.asleep {
                    self.parked -= asleep.remove(&i).map_or(0, |a| a.len());
                }
            }
            let val_idx = std::mem::replace(&mut s.val_idx, NO_ONE);
            if val_idx != NO_ONE {
                // SAFETY: `val_idx` belongs to this live slot.
                let c = unsafe { self.val_ptr(val_idx).as_ref() };
                if c.borrow.get() == 0 {
                    if let Some(drop) = c.drop.replace(None) {
                        // SAFETY: `c.data` holds an initialized value matching `drop`.
                        bodies.push(DeferredDrop { raw: unsafe { *c.data.get() }, drop });
                    }
                    self.free_vals.push(val_idx);
                } else {
                    c.dead.set(true);
                }
            } else {
                // Any `needs_drop` effect was already extracted and dropped before `teardown`.
                s.effect = None;
            }
        }
        // Unlink in reverse creation order so bulk-dropped readers of a live signal pop from its tail.
        for &i in gone.iter().rev() {
            let len = self.slots[i as usize].links.len as usize;
            for k in 0..len {
                let l = self.slots[i as usize].links.get(k);
                if !self.slots[l.slot as usize].live {
                    continue;
                }
                let other = &mut self.slots[l.slot as usize].links;
                let last = other.pop().unwrap();
                if l.back < other.len {
                    *other.at(l.back as usize) = last;
                    self.slots[last.slot as usize].links.at(last.back as usize).back = l.back;
                }
            }
            self.slots[i as usize].links.clear();
            self.free.push(i);
        }
        bodies
    }
}

struct RtBorrow<'a>(&'a Cell<bool>);
impl Drop for RtBorrow<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[inline(always)]
fn rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    let p = rt_ptr();
    // SAFETY: `p` belongs exclusively to this thread and stays alive until thread exit.
    let cell = unsafe { &*p };
    assert!(!cell.borrowed.replace(true), "re-entrant reactive runtime borrow");
    let _guard = RtBorrow(&cell.borrowed);
    // SAFETY: `borrowed` guarantees exclusive access to `cell.inner`, disjoint from `cell.borrowed`.
    f(unsafe { &mut *cell.inner.get() })
}

#[inline(always)]
fn rt_ref<R>(f: impl FnOnce(&Runtime) -> R) -> R {
    let p = rt_ptr();
    // SAFETY: `p` belongs exclusively to this thread and stays alive until thread exit.
    let cell = unsafe { &*p };
    assert!(!cell.borrowed.get(), "re-entrant reactive runtime borrow");
    // SAFETY: No `&mut Runtime` is active while `!cell.borrowed.get()`.
    f(unsafe { &*cell.inner.get() })
}

/// Frees everything created inside a scope or a previous effect run, and with `all` the scope itself.
fn free(id: Id, all: bool) {
    // These run while what they may want to read still exists. They can ask for more of the same.
    loop {
        let Some(calls) = rt(|r| {
            if r.get(id).is_none_or(|s| !all && s.first_child == NO_ONE && !s.has_cleanup) {
                return None;
            }
            let mut calls = vec![];
            if r.cleanups > 0 {
                let mut branch = vec![];
                r.branch(id.0, &mut branch);
                if let Some(map) = &mut r.cleanup_map {
                    for i in branch {
                        if std::mem::take(&mut r.slots[i as usize].has_cleanup) {
                            if let Some(mut cs) = map.remove(&i) {
                                calls.append(&mut cs);
                            }
                        }
                    }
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
    enum Phase {
        Done(Vec<DeferredDrop>),
        DropEffects(Vec<u32>, Vec<InlineFn>),
    }
    let Some(phase) = rt(|r| {
        let mut gone = vec![];
        r.get(id)?;
        if !all {
            let mut c = std::mem::replace(&mut r.slots[id.0 as usize].first_child, NO_ONE);
            r.slots[id.0 as usize].last_child = NO_ONE;
            while c != NO_ONE {
                let next = r.slots[c as usize].next_sibling;
                if r.slots[c as usize].first_child != NO_ONE {
                    r.branch(c, &mut gone);
                } else {
                    gone.push(c);
                }
                c = next;
            }
            if gone.is_empty() {
                return Some(Phase::Done(Vec::new()));
            }
        } else {
            r.branch(id.0, &mut gone);
        }
        let mut effects = Vec::new();
        for &i in &gone {
            let slot = &mut r.slots[i as usize].effect;
            if slot.as_ref().is_some_and(InlineFn::needs_drop) {
                effects.push(slot.take().unwrap());
            } else {
                *slot = None;
            }
        }
        if effects.is_empty() {
            Some(Phase::Done(r.teardown(&gone)))
        } else {
            Some(Phase::DropEffects(gone, effects))
        }
    }) else {
        return;
    };
    let _dropped = match phase {
        Phase::Done(bodies) => bodies,
        Phase::DropEffects(gone, effects) => {
            drop(effects);
            rt(|r| r.teardown(&gone))
        }
    };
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
    let s = Signal(
        rt(|r| {
            let val_idx = r.alloc_val(value);
            r.alloc(val_idx, site)
        }),
        PhantomData,
    );
    dev::keep(s, site);
    s
}

impl<T: 'static> Signal<T> {
    pub(crate) fn alive(self) -> bool {
        rt(|r| r.get(self.0).is_some())
    }
    #[inline]
    fn find(self, track: bool) -> Option<(u32, NonNull<ValCell>)> {
        let mut late = false;
        let v = if track {
            rt(|r| r.read(self.0, true, Some(&mut late)))
        } else {
            rt_ref(|r| r.read_untracked(self.0, Some(&mut late)))
        };
        if !late {
            return v;
        }
        self.find_late(track)
    }
    #[cold]
    #[inline(never)]
    fn find_late(self, track: bool) -> Option<(u32, NonNull<ValCell>)> {
        catch_up(self.0.0);
        rt(|r| r.read(self.0, track, None))
    }
    #[inline]
    #[track_caller]
    fn cell(self, track: bool) -> (u32, NonNull<ValCell>) {
        self.find(track).expect("this signal is gone: it went away with the element or scope it was made in")
    }
    /// Reads and subscribes the running effect.
    #[inline]
    #[track_caller]
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        let (val_idx, cell) = self.cell(true);
        // SAFETY: `cell` is a live `ValCell` from `self.cell`, and `ReadGuard::new` checks `TypeId`.
        let g = unsafe { ReadGuard::new::<T>(val_idx, cell) };
        f(unsafe { g.get::<T>() })
    }
    /// The value. Whoever reads it runs again when it changes.
    #[inline]
    #[track_caller]
    pub fn get(self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }
    /// Reads without subscribing.
    #[inline]
    #[track_caller]
    pub fn peek(self) -> T
    where
        T: Clone,
    {
        let (val_idx, cell) = self.cell(false);
        // SAFETY: `cell` is a live `ValCell` from `self.cell`, and `ReadGuard::new` checks `TypeId`.
        let g = unsafe { ReadGuard::new::<T>(val_idx, cell) };
        unsafe { g.get::<T>() }.clone()
    }
    /// Changes the value in place and tells everyone who read it.
    /// Does nothing when the scope of the signal is gone: work that was started for something may well
    /// finish after it was closed.
    #[inline]
    #[track_caller]
    pub fn update(self, f: impl FnOnce(&mut T)) {
        let Some((val_idx, cell)) = self.find(false) else { return };
        {
            // SAFETY: `cell` is a live `ValCell` from `self.find`, and `WriteGuard::new` checks `TypeId`.
            let mut g = unsafe { WriteGuard::new::<T>(val_idx, cell) };
            f(unsafe { g.get_mut::<T>() });
        }
        let by = dev::site();
        rt(|r| {
            if let Some(s) = r.get(self.0) {
                dev::changed(s.site, by);
            }
            r.notify(self.0)
        });
    }
    /// Setting an equal value does nothing at all, and neither does setting one whose scope is gone.
    #[inline]
    #[track_caller]
    pub fn set(self, mut v: T)
    where
        T: PartialEq,
    {
        let Some((val_idx, cell)) = self.find(false) else { return };
        let same = {
            // SAFETY: `cell` is a live `ValCell` from `self.find`, and `ReadGuard::new` checks `TypeId`.
            let g = unsafe { ReadGuard::new::<T>(val_idx, cell) };
            *unsafe { g.get::<T>() } == v
        };
        if same {
            return;
        }
        // Check it was not freed during `PartialEq`, then swap in place.
        let Some((val_idx, cell)) = rt_ref(|r| r.read_untracked(self.0, None)) else {
            return;
        };
        {
            // SAFETY: `self.0` is live and `cell` matches `T`.
            let mut g = unsafe { WriteGuard::new::<T>(val_idx, cell) };
            std::mem::swap(unsafe { g.get_mut::<T>() }, &mut v);
        }
        let by = dev::site();
        rt(|r| {
            if let Some(s) = r.get(self.0) {
                dev::changed(s.site, by);
            }
            r.notify(self.0)
        });
        // The old value `v` is dropped at the very end, when its Drop may do what it likes.
    }
}

/// Works out a memo that waits, and before it the ones it is made from. False if that has to wait itself.
fn catch_up(memo: u32) -> bool {
    let mut sources: Few<u32> = Few::default();
    let Some(maker) = rt(|r| {
        let s = &mut r.slots[memo as usize];
        if std::mem::replace(&mut s.checked, r.changes) == r.changes {
            return None;
        }
        let maker = s.maker - 1;
        let links = &r.slots[maker as usize].links;
        for i in 0..links.len as usize {
            let src = links.get(i).slot;
            if r.slots[src as usize].maker != 0 {
                sources.push(src);
            }
        }
        Some(maker)
    }) else {
        return true;
    };
    let mut sure = true;
    for i in 0..sources.len as usize {
        sure &= catch_up(sources.get(i));
    }
    let run = rt(|r| {
        let s = &r.slots[maker as usize];
        if !s.queued || s.effect.is_none() {
            return None;
        }
        // Something around it that waits may be about to remove it.
        let depth = s.depth as usize;
        let outer_waiting = r.outermost < depth && r.queue[r.outermost..depth.min(r.queue.len())].iter().flatten().any(|e| r.waits(*e));
        let outer_parked = !outer_waiting
            && r.parked > 0
            && r.asleep.as_ref().is_some_and(|a| a.values().flatten().any(|e| (r.slots[e.0 as usize].depth as usize) < depth && r.waits(*e)));
        if outer_waiting || outer_parked {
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
    let needs_free = rt(|r| r.get(id).is_some_and(|s| s.first_child != NO_ONE || s.has_cleanup));
    if needs_free {
        free(id, false);
    }
    let Some((mut f, prev, site)) = rt(|r| {
        let s = r.get(id)?;
        s.queued = false;
        let f = s.effect.take()?;
        let (site, ambient) = (s.site, s.ambient());
        r.runs = r.runs.wrapping_add(1).max(1);
        let o = Observer { id, run: r.runs, confirmed: 0 };
        Some((f, (r.observer.replace(o), r.owner.replace(id), std::mem::replace(&mut r.ambient, ambient)), site))
    }) else {
        return;
    };
    let dev = dev::effect(site);
    f.call();
    _ = dev;
    let _gone = rt(|r| {
        let o = std::mem::replace(&mut r.observer, prev.0);
        (r.owner, r.ambient) = (prev.1, prev.2);
        // It may have freed itself.
        let Some(s) = r.get(id) else { return Some(f) };
        s.effect = Some(f);
        let confirmed = o.map_or(0, |o| o.confirmed);
        if s.links.len > confirmed {
            r.keep_links(id.0, confirmed);
        }
        None
    });
}

/// Runs now, and again whenever a signal it read changes.
#[cfg_attr(feature = "dev", track_caller)]
pub fn effect(mut f: impl FnMut() + 'static) {
    let site = dev::site();
    let (id, prev) = rt(|r| {
        let id = r.alloc(NO_ONE, site);
        r.runs = r.runs.wrapping_add(1).max(1);
        let o = Observer { id, run: r.runs, confirmed: 0 };
        let prev = (r.observer.replace(o), r.owner.replace(id), r.ambient);
        (id, prev)
    });
    let dev = dev::effect(site);
    f();
    _ = dev;
    let _gone = rt(|r| {
        (r.observer, r.owner, r.ambient) = prev;
        let Some(s) = r.get(id) else { return Some(f) };
        s.effect = Some(InlineFn::new(f));
        None
    });
}

/// A derived value: recomputed when its inputs change, only notifies if the result differs.
#[cfg_attr(feature = "dev", track_caller)]
pub fn memo<T: PartialEq + Clone + 'static>(mut f: impl FnMut() -> T + 'static) -> Signal<T> {
    let site = dev::site();
    let (out, id, prev) = rt(|r| {
        let out_id = r.alloc(NO_ONE, site);
        let id = r.alloc(NO_ONE, site);
        r.slots[out_id.0 as usize].maker = id.0 + 1;
        r.runs = r.runs.wrapping_add(1).max(1);
        let o = Observer { id, run: r.runs, confirmed: 0 };
        let prev = (r.observer.replace(o), r.owner.replace(id), r.ambient);
        (Signal(out_id, PhantomData), id, prev)
    });
    let dev = dev::effect(site);
    let mut initial = Some(f());
    _ = dev;
    let mut body_fn = Some(move || out.set(f()));
    rt(|r| {
        (r.observer, r.owner, r.ambient) = prev;
        if r.get(out.0).is_some() {
            let val_idx = r.alloc_val(initial.take().unwrap());
            r.slots[out.0.0 as usize].val_idx = val_idx;
        }
        if let Some(s) = r.get(id) {
            s.effect = Some(InlineFn::new(body_fn.take().unwrap()));
        }
    });
    // Drop outside `rt` in case `f` freed this memo's scope and `initial`/`f`'s Drop touches signals.
    drop((initial, body_fn));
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
        let Some(o) = r.owner.filter(|o| r.get(*o).is_some()) else { return Some(f) };
        r.slots[o.0 as usize].has_cleanup = true;
        r.cleanup_map.get_or_insert_default().entry(o.0).or_default().push(Box::new(f));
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
                return r.asleep.get_or_insert_default().insert(self.0.0, vec![]).is_some();
            }
            let mut woken = r.asleep.as_mut().and_then(|a| a.remove(&self.0.0)).unwrap_or_default();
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
        if !RT_PTR.get().is_null() && crate::ui::alive() && crate::task::alive() {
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
        let id = r.alloc(NO_ONE, Site::default());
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
    enum Step {
        Done,
        NeedsFree(Id),
        Run(Id, InlineFn, (Option<Observer>, Option<Id>, Option<Id>), Site),
    }
    for n in 0..10_000_000 {
        let step = rt(|r| {
            let Some(id) = r.next() else { return Step::Done };
            let s = &mut r.slots[id.0 as usize];
            if s.first_child != NO_ONE || s.has_cleanup {
                return Step::NeedsFree(id);
            }
            s.queued = false;
            let Some(f) = s.effect.take() else { return Step::NeedsFree(id) };
            let (site, ambient) = (s.site, s.ambient());
            r.runs = r.runs.wrapping_add(1).max(1);
            let o = Observer { id, run: r.runs, confirmed: 0 };
            let prev = (r.observer.replace(o), r.owner.replace(id), std::mem::replace(&mut r.ambient, ambient));
            Step::Run(id, f, prev, site)
        });
        match step {
            Step::Done => return n > 0,
            Step::NeedsFree(id) => run_effect(id),
            Step::Run(id, mut f, prev, site) => {
                let dev = dev::effect(site);
                f.call();
                _ = dev;
                let _gone = rt(|r| {
                    let o = std::mem::replace(&mut r.observer, prev.0);
                    (r.owner, r.ambient) = (prev.1, prev.2);
                    let Some(s) = r.get(id) else { return Some(f) };
                    s.effect = Some(f);
                    let confirmed = o.map_or(0, |o| o.confirmed);
                    if s.links.len > confirmed {
                        r.keep_links(id.0, confirmed);
                    }
                    None
                });
            }
        }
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
    let p = RT_PTR.get();
    if p.is_null() {
        return false;
    }
    // SAFETY: `p` belongs exclusively to this thread; `borrowed` ensures no `&mut Runtime` is active.
    let cell = unsafe { &*p };
    assert!(!cell.borrowed.get(), "re-entrant reactive runtime borrow");
    // SAFETY: No `&mut Runtime` is active.
    unsafe { (*cell.inner.get()).waiting > 0 }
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
        let (val_idx, cell) = self.cell(false);
        // SAFETY: `cell` is a live `ValCell` from `self.cell`, and `ReadGuard::new` checks `TypeId`.
        let g = unsafe { ReadGuard::new::<T>(val_idx, cell) };
        f(unsafe { g.get::<T>() })
    }
    /// Changes the value without telling anyone.
    pub(crate) fn poke(self, f: impl FnOnce(&mut T)) {
        let (val_idx, cell) = self.cell(false);
        // SAFETY: `cell` is a live `ValCell` from `self.cell`, and `WriteGuard::new` checks `TypeId`.
        let mut g = unsafe { WriteGuard::new::<T>(val_idx, cell) };
        f(unsafe { g.get_mut::<T>() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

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
            assert!(r.slots.iter().filter(|s| s.live).all(|s| s.links.len == 0 && s.val_idx != NO_ONE));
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

    #[test]
    fn inline_and_boxed_values_and_effects_drop_cleanly() {
        #[repr(align(32))]
        #[derive(Clone, PartialEq)]
        struct Aligned(u64, Rc<Cell<u32>>);
        impl Drop for Aligned {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        struct DropCount(Rc<Cell<u32>>);
        impl Drop for DropCount {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        let d = drops.clone();
        let (_, s) = scope(move || {
            // Large (>32 bytes) and over-aligned (>8 bytes) values take the boxed path.
            let big = signal([1u64; 8]);
            let aligned = signal(Aligned(7, d.clone()));
            let inline_drop = signal(DropCount(d.clone()));
            let pad = [0u64; 6];
            let keep = DropCount(d.clone());
            effect(move || {
                assert_eq!(big.get()[0], 1);
                assert_eq!(aligned.with(|a| a.0), 7);
                inline_drop.with(|_| ());
                let _ = (&pad, &keep);
            });
            big.update(|a| a[1] = 2);
            assert_eq!(big.peek()[1], 2);
        });
        assert_eq!(drops.get(), 0);
        drop(s);
        // Aligned + inline_drop + keep (inside boxed effect closure) all dropped once.
        assert_eq!(drops.get(), 3);
    }

    #[test]
    fn freeing_a_signal_while_borrowed_defers_its_drop() {
        struct Mark(Rc<Cell<u32>>, String);
        impl Drop for Mark {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let dropped = Rc::new(Cell::new(0));
        let (sig, sc) = scope(|| signal(Mark(dropped.clone(), "hello".into())));
        let mut sc = Some(sc);
        // Nested shared borrow + runtime growth + dropping the owning scope mid-read.
        let got = sig.with(|a| {
            let extra: Vec<_> = (0..600).map(signal).collect();
            let inner = sig.with(|b| {
                drop(sc.take());
                assert_eq!(dropped.get(), 0, "still borrowed");
                format!("{}:{}", a.1, b.1)
            });
            assert_eq!(dropped.get(), 0, "outer borrow still active");
            assert_eq!(extra[599].peek(), 599);
            inner
        });
        assert_eq!(got, "hello:hello");
        assert_eq!(dropped.get(), 1, "dropped once all borrows ended");
        assert!(!sig.alive());
    }

    #[test]
    fn memo_whose_scope_ends_in_initial_drops_value_outside_runtime() {
        #[derive(Clone)]
        struct OnDrop {
            sig: Signal<i32>,
            seen: Rc<Cell<i32>>,
        }
        impl PartialEq for OnDrop {
            fn eq(&self, other: &Self) -> bool {
                self.sig.0 == other.sig.0
            }
        }
        impl Drop for OnDrop {
            fn drop(&mut self) {
                self.seen.set(self.sig.peek());
                let _ = signal(99);
            }
        }
        let outer = signal(42);
        let trigger = signal(false);
        let seen_val = Rc::new(Cell::new(0));
        let seen_fn = Rc::new(Cell::new(0));
        let hold: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
        let (h, sv, sf) = (hold.clone(), seen_val.clone(), seen_fn.clone());
        let ((), sc) = scope(move || {
            effect(move || {
                if trigger.get() {
                    let (h, sv) = (h.clone(), sv.clone());
                    let captured = OnDrop { sig: outer, seen: sf.clone() };
                    let _ = memo(move || {
                        let _keep = &captured;
                        // Free the scope owning this memo before `memo` stores `initial`.
                        drop(h.borrow_mut().take());
                        OnDrop { sig: outer, seen: sv.clone() }
                    });
                }
            });
        });
        *hold.borrow_mut() = Some(sc);
        trigger.set(true);
        flush();
        assert_eq!((seen_val.get(), seen_fn.get()), (42, 42));
    }

    #[test]
    fn reentrant_runtime_access_panics_cleanly_and_recovers() {
        let s = signal(7);
        rt(|_| {
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt(|_| ()))).is_err());
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt_ref(|_| ()))).is_err());
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(waiting)).is_err());
        });
        assert_eq!(s.peek(), 7);
    }
}
