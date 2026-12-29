//! Timers, background work and futures, all reporting back on the app thread.

use crate::{app::{AppEvent, post, reports_to}, clock::now};
use rustc_hash::FxHashMap;
use std::{
    any::Any,
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    future::Future,
    marker::PhantomData,
    panic::AssertUnwindSafe,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

enum Callback {
    Once(Box<dyn FnOnce()>),
    Every(Rc<RefCell<dyn FnMut()>>, Duration),
}
type Done = Box<dyn FnOnce(Box<dyn Any + Send>)>;
type TaskFuture = (Pin<Box<dyn Future<Output = ()>>>, Arc<Notify>, Waker);

#[derive(Default)]
pub(crate) struct Tasks {
    next: u64,
    timers: BTreeMap<(Instant, u64), Callback>,
    /// Where each scheduled timer sits in `timers`, so `Timer::stop` is O(log n) instead of scanning all timers.
    timer_at: FxHashMap<u64, Instant>,
    frames: Vec<(u64, Instant, Rc<RefCell<dyn FnMut(f32)>>)>,
    asked: bool,
    waiting: FxHashMap<u64, Done>,
    futures: FxHashMap<u64, TaskFuture>,
}
thread_local!(static TASKS: RefCell<Tasks> = RefCell::default());

/// False while the thread ends and its timers are gone.
pub(crate) fn alive() -> bool {
    TASKS.try_with(|_| ()).is_ok()
}
fn tasks<R>(f: impl FnOnce(&mut Tasks) -> R) -> R {
    TASKS.with(|t| f(&mut t.borrow_mut()))
}
fn id() -> u64 {
    tasks(|t| {
        t.next += 1;
        crate::dev::task_id(t.next)
    })
}

/// Handle to a running timer. It keeps running when this is dropped; call `stop` to end it.
#[derive(Clone, Copy, Debug)]
pub struct Timer(u64);
impl Timer {
    /// It will not run again. Harmless when it is over anyway.
    pub fn stop(self) {
        // What an app owns may stop timers when it is dropped, even at the very end of the thread.
        if !alive() {
            return;
        }
        // Dropped outside the borrow: what a timer owns may use timers itself.
        let _gone: (Option<Callback>, Option<Rc<RefCell<dyn FnMut(f32)>>>) = tasks(|t| {
            if let Some(at) = t.timer_at.remove(&self.0) {
                return (t.timers.remove(&(at, self.0)), None);
            }
            if let Some(i) = t.frames.iter().position(|f| f.0 == self.0) {
                return (None, Some(t.frames.remove(i).2));
            }
            (None, None)
        });
    }
}

/// Runs `f` once on the app thread after `d`.
pub fn after(d: Duration, f: impl FnOnce() + 'static) -> Timer {
    start(d, Callback::Once(Box::new(f)))
}
/// Runs `f` on the app thread every `d`, until stopped or until the surrounding scope ends.
pub fn every(d: Duration, f: impl FnMut() + 'static) -> Timer {
    let t = start(d, Callback::Every(Rc::new(RefCell::new(f)), d.max(Duration::from_micros(100)).min(AGES)));
    crate::reactive::on_cleanup(move || t.stop());
    t
}
/// Longer than any app runs, and still something a clock can count.
const AGES: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

fn start(d: Duration, cb: Callback) -> Timer {
    let n = id();
    let at = now() + d.min(AGES);
    tasks(|t| {
        t.timers.insert((at, n), cb);
        t.timer_at.insert(n, at);
    });
    Timer(n)
}

/// Background work whose result has not arrived yet.
pub(crate) fn unfinished() -> usize {
    tasks(|t| t.waiting.len())
}
/// Forgets everything that is planned or running.
pub(crate) fn forget_all() {
    let _gone = TASKS.with(|t| std::mem::take(&mut *t.borrow_mut()));
}

/// Takes out everything the app (not the development tools) has planned or running.
#[cfg(feature = "dev")]
pub(crate) fn take_app() -> Tasks {
    tasks(|t| {
        let theirs = |n: u64| n >> 63 == 0;
        Tasks {
            next: 0,
            timers: t.timers.extract_if(.., |k, _| theirs(k.1)).collect(),
            timer_at: t.timer_at.extract_if(|k, _| theirs(*k)).collect(),
            waiting: t.waiting.extract_if(|k, _| theirs(*k)).collect(),
            frames: t.frames.extract_if(.., |f| theirs(f.0)).collect(),
            asked: false,
            futures: t.futures.extract_if(|k, _| theirs(*k)).collect(),
        }
    })
}

#[cfg(feature = "dev")]
pub(crate) fn put_back(old: Tasks) {
    let _failed = take_app();
    tasks(|t| {
        t.timers.extend(old.timers);
        t.timer_at.extend(old.timer_at);
        t.waiting.extend(old.waiting);
        t.frames.extend(old.frames);
        t.futures.extend(old.futures);
    });
}

/// Runs `f` on the app thread once for every frame the screen shows, with the seconds since the last
/// time, until stopped or until the surrounding scope ends. For content that is computed anew all the
/// time; to move, fade or scroll things use springs and loops, which need no app code at all.
pub fn on_frame(f: impl FnMut(f32) + 'static) -> Timer {
    let n = id();
    tasks(|t| t.frames.push((n, now(), Rc::new(RefCell::new(f)))));
    crate::reactive::on_cleanup(move || Timer(n).stop());
    Timer(n)
}
/// Whether the render thread has to be asked for the next refresh. It then answers once.
pub(crate) fn wants_frames() -> bool {
    tasks(|t| !t.frames.is_empty() && !std::mem::replace(&mut t.asked, true))
}
pub(crate) fn run_frames() {
    let now = now();
    // Common case (0 or 1 callback): avoids allocating an id list every frame.
    let single = tasks(|t| {
        t.asked = false;
        match t.frames.as_mut_slice() {
            [] => Some(None),
            [f] => Some(Some((f.2.clone(), now.duration_since(std::mem::replace(&mut f.1, now)).as_secs_f32()))),
            _ => None,
        }
    });
    if let Some(one) = single {
        if let Some((f, dt)) = one {
            (f.borrow_mut())(dt);
        }
        return;
    }
    // Each of them may end others or start new ones, whose turn comes with the next frame.
    for id in tasks(|t| t.frames.iter().map(|f| f.0).collect::<Vec<_>>()) {
        if let Some((f, dt)) = tasks(|t| {
            let f = t.frames.iter_mut().find(|f| f.0 == id)?;
            Some((f.2.clone(), now.duration_since(std::mem::replace(&mut f.1, now)).as_secs_f32()))
        }) {
            (f.borrow_mut())(dt);
        }
    }
}

/// When the next timer is due.
pub(crate) fn next_timer() -> Option<Instant> {
    tasks(|t| t.timers.first_key_value().map(|e| e.0.0))
}

pub(crate) fn run_timers() {
    let now = now();
    while let Some((cb, n)) = tasks(|t| {
        if t.timers.first_key_value().is_none_or(|e| e.0.0 > now) {
            return None;
        }
        let ((at, n), cb) = t.timers.pop_first().unwrap();
        match cb {
            Callback::Once(f) => {
                t.timer_at.remove(&n);
                Some((Callback::Once(f), n))
            }
            Callback::Every(f, d) => {
                // Keeps the beat, but skips beats that were missed entirely.
                let next = if at + d > now { at + d } else { now + d };
                t.timers.insert((next, n), Callback::Every(f.clone(), d));
                if let Some(slot) = t.timer_at.get_mut(&n) {
                    *slot = next;
                }
                Some((Callback::Every(f, d), n))
            }
        }
    }) {
        let _dev = crate::dev::task(n);
        match cb {
            Callback::Once(f) => f(),
            Callback::Every(f, _) => (f.borrow_mut())(),
        }
    }
}

/// Work that no thread has taken yet, and how many threads there are for it.
static WORK: Mutex<(usize, VecDeque<Box<dyn FnOnce() + Send>>)> = Mutex::new((0, VecDeque::new()));

/// Runs `work` on another thread, then `done` with its result back on the app thread. It may take as long as it likes, but
/// no more than 200 run at once: the others wait for their turn.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let t = ticket(done);
    let mut all = WORK.lock().unwrap();
    all.1.push_back(Box::new(move || {
        reports_to(t.home.clone());
        t.send(work())
    }));
    if all.0 < 200 {
        let threads = std::thread::Builder::new().name("work".into()).spawn(|| {
            let next = || {
                let mut all = WORK.lock().unwrap();
                let work = all.1.pop_front();
                all.0 -= work.is_none() as usize;
                work
            };
            while let Some(work) = next() {
                // The panic was reported already. Others still wait.
                _ = std::panic::catch_unwind(AssertUnwindSafe(work));
            }
        });
        match threads {
            Ok(_) => all.0 += 1,
            Err(e) => assert!(all.0 > 0, "could not start a thread: {e}"),
        }
    }
}

/// For work done elsewhere: whoever does it sends the result, and `done` gets it on the app thread.
pub(crate) fn ticket<T: Send + 'static>(done: impl FnOnce(T) + 'static) -> Ticket<T> {
    let n = id();
    tasks(|t| t.waiting.insert(n, Box::new(move |v| done(*v.downcast::<T>().unwrap()))));
    Ticket { n: Some(n), home: reports_to(None), _of: PhantomData }
}
pub(crate) struct Ticket<T> {
    /// None once it was sent.
    n: Option<u64>,
    home: Option<Sender<AppEvent>>,
    _of: PhantomData<fn(T)>,
}
impl<T: Send + 'static> Ticket<T> {
    pub fn send(mut self, v: T) {
        let (n, v): (_, Box<dyn Any + Send>) = (self.n.take(), Box::new(v));
        reports_to(self.home.take());
        post(move || {
            if let Some(done) = n.and_then(|n| tasks(|t| t.waiting.remove(&n))) {
                done(v)
            }
        });
    }
}
impl<T> Drop for Ticket<T> {
    /// The work failed or was given up: nobody has to wait for it any more.
    fn drop(&mut self) {
        if let Some(n) = self.n {
            reports_to(self.home.take());
            post(move || drop(tasks(|t| t.waiting.remove(&n))));
        }
    }
}

type Drain = Rc<RefCell<dyn FnMut()>>;
thread_local!(static BOXES: RefCell<FxHashMap<u64, Drain>> = RefCell::default());

struct MailboxState<T> {
    queue: Mutex<Vec<T>>,
    alive: AtomicBool,
}

trait Close {
    fn close(&self);
}
impl<T> Close for MailboxState<T> {
    fn close(&self) {
        self.alive.store(false, Ordering::Relaxed);
        // A message's destructor may itself send mail.
        let pending = std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()));
        drop(pending);
    }
}

/// If the app exits with an event still in the channel, nobody will drain this batch.
pub(crate) struct Delivery {
    n: u64,
    pending: Option<Arc<dyn Close + Send + Sync>>,
}
impl Delivery {
    pub(crate) fn drain(mut self) {
        if let Some(f) = BOXES.with(|b| b.borrow().get(&self.n).cloned()) {
            self.pending = None;
            (f.borrow_mut())();
        }
    }
}
impl Drop for Delivery {
    fn drop(&mut self) {
        if let Some(s) = &self.pending {
            s.close();
        }
    }
}

/// For threads that report again and again: what they `send`, from anywhere, `f` gets on the app thread. It ends with the
/// element it was made in; what arrives later is dropped.
///
/// ```no_run
/// # use hayai::*;
/// let done = signal(0);
/// let to = mailbox(move |n: usize| done.set(n));
/// std::thread::spawn(move || (1..=100).for_each(|n| to.send(n)));
/// ```
pub fn mailbox<T: Send + 'static>(mut f: impl FnMut(T) + 'static) -> Mailbox<T> {
    let n = id();
    let state = Arc::new(MailboxState {
        queue: Mutex::new(Vec::new()),
        alive: AtomicBool::new(true),
    });
    let s = state.clone();
    let mut buf = Vec::new();
    BOXES.with(|b| {
        b.borrow_mut().insert(n, Rc::new(RefCell::new(move || {
            {
                let mut q = s.queue.lock().unwrap_or_else(|e| e.into_inner());
                if q.is_empty() {
                    return;
                }
                std::mem::swap(&mut *q, &mut buf);
            }
            for v in buf.drain(..) {
                if !s.alive.load(Ordering::Relaxed) {
                    break;
                }
                f(v);
            }
            if buf.capacity() > 1024 {
                buf.shrink_to(256);
            }
        })));
    });
    let cleanup_state = state.clone();
    crate::reactive::on_cleanup(move || {
        cleanup_state.close();
        drop(BOXES.with(|b| b.borrow_mut().remove(&n)));
    });
    Mailbox { n, home: reports_to(None), state }
}
/// Where other threads send to. Made with [`mailbox`].
pub struct Mailbox<T> {
    n: u64,
    home: Option<Sender<AppEvent>>,
    state: Arc<MailboxState<T>>,
}
impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Mailbox { n: self.n, home: self.home.clone(), state: self.state.clone() }
    }
}
impl<T: Send + 'static> Mailbox<T> {
    /// Returns at once, and nothing happens if the app is gone.
    pub fn send(&self, v: T) {
        let Some(home) = &self.home else { return };
        if !self.state.alive.load(Ordering::Relaxed) {
            return;
        }
        let first = {
            let mut q = self.state.queue.lock().unwrap_or_else(|e| e.into_inner());
            if !self.state.alive.load(Ordering::Relaxed) {
                return;
            }
            let first = q.is_empty();
            q.push(v);
            first
        };
        if first {
            _ = home.send(AppEvent::Mailbox(Delivery { n: self.n, pending: Some(self.state.clone()) }));
        }
    }
}

struct Notify {
    id: u64,
    home: Option<Sender<AppEvent>>,
    queued: AtomicBool,
}
impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        if !self.queued.swap(true, Ordering::SeqCst) {
            if let Some(s) = &self.home {
                _ = s.send(AppEvent::Wake(self.id));
            }
        }
    }
}

/// Runs a future on the app thread. It may use signals and elements freely between its awaits. It starts at once, and an
/// effect that starts one does not follow what it reads.
pub fn spawn(f: impl Future<Output = ()> + 'static) {
    let n = id();
    let notify = Arc::new(Notify { id: n, home: reports_to(None), queued: AtomicBool::new(false) });
    let waker = Waker::from(notify.clone());
    tasks(|t| t.futures.insert(n, (Box::pin(f), notify, waker)));
    crate::untrack(|| poll(n));
}

pub(crate) fn poll(n: u64) {
    let Some((mut f, notify, waker)) = tasks(|t| t.futures.remove(&n)) else { return };
    notify.queued.swap(false, Ordering::SeqCst);
    if let Poll::Pending = f.as_mut().poll(&mut Context::from_waker(&waker)) {
        tasks(|t| t.futures.insert(n, (f, notify, waker)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A panic there would end the whole process.
    #[test]
    fn what_a_timer_owns_can_stop_others_while_the_thread_ends() {
        struct Stops(Timer);
        impl Drop for Stops {
            fn drop(&mut self) {
                self.0.stop();
            }
        }
        std::thread::spawn(|| {
            let owned = Stops(after(Duration::from_secs(60), || {}));
            after(Duration::from_secs(60), move || drop(owned));
        }).join().unwrap();
    }
    #[test]
    fn timers_run_in_order_and_stop() {
        let log = Rc::new(RefCell::new(vec![]));
        let (a, b, c) = (log.clone(), log.clone(), log.clone());
        after(Duration::from_millis(4), move || a.borrow_mut().push("late"));
        after(Duration::ZERO, move || b.borrow_mut().push("soon"));
        after(Duration::ZERO, move || c.borrow_mut().push("never")).stop();
        run_timers();
        assert_eq!(*log.borrow(), ["soon"]);
        std::thread::sleep(Duration::from_millis(5));
        run_timers();
        assert_eq!(*log.borrow(), ["soon", "late"]);
        assert!(next_timer().is_none());
    }

    #[test]
    fn a_beat_ends_with_its_scope() {
        let ((), s) = crate::scope(|| {
            let n = crate::signal(0);
            every(Duration::from_millis(1), move || n.update(|n| *n += 1));
        });
        assert!(next_timer().is_some());
        drop(s);
        assert!(next_timer().is_none());
    }

    #[test]
    fn frames_come_while_they_are_wanted() {
        use crate::*;
        let n = signal(0);
        let mut a = testing::TestApp::new(100.0, 100.0, || col());
        let t = on_frame(move |_| n.update(|n| *n += 1));
        a.advance_ms(100);
        let seen = n.peek();
        assert!((10..=14).contains(&seen), "{seen}");
        t.stop();
        a.advance_ms(100);
        assert!(n.peek() <= seen + 1);
    }

    #[test]
    fn mailbox_batches_and_stops_when_scope_ends() {
        use crate::*;
        let mut a = testing::TestApp::new(100.0, 100.0, col);
        let seen = Rc::new(RefCell::new(vec![]));
        let s = seen.clone();
        let (mb, sc) = scope(move || mailbox(move |v: usize| s.borrow_mut().push(v)));
        let mb2 = mb.clone();
        for i in 0..5 {
            mb.send(i);
        }
        mb2.send(99);
        a.update();
        assert_eq!(*seen.borrow(), [0, 1, 2, 3, 4, 99]);
        // Closing mid-batch drops remaining messages.
        let got = Rc::new(RefCell::new(vec![]));
        let g = got.clone();
        let hold: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
        let h = hold.clone();
        let (mb, sc2) = scope(move || {
            mailbox(move |v: usize| {
                g.borrow_mut().push(v);
                if v == 1 {
                    drop(h.borrow_mut().take());
                }
            })
        });
        *hold.borrow_mut() = Some(sc2);
        mb.send(0);
        mb.send(1);
        mb.send(2);
        a.update();
        assert_eq!(*got.borrow(), [0, 1]);
        mb.send(3);
        a.update();
        assert_eq!(*got.borrow(), [0, 1]);
        drop(sc);
    }

    #[test]
    fn mailbox_drops_messages_when_the_app_is_gone() {
        let payload = Arc::new(());
        for pending in [false, true] {
            let (mut mb, _scope) = crate::scope(|| mailbox(|_: Arc<()>| unreachable!()));
            mb.home = None;
            mb.send(payload.clone());
            assert_eq!(Arc::strong_count(&payload), 1);
            let (tx, rx) = std::sync::mpsc::channel();
            mb.home = Some(tx);
            if pending {
                mb.send(payload.clone());
                assert_eq!(Arc::strong_count(&payload), 2);
            }
            drop(rx);
            mb.send(payload.clone());
            assert_eq!(Arc::strong_count(&payload), 1);
        }
    }

    #[test]
    fn mailbox_cleanup_drops_messages_outside_the_queue_lock() {
        struct Probe(std::sync::Weak<MailboxState<Probe>>);
        impl Drop for Probe {
            fn drop(&mut self) {
                assert!(self.0.upgrade().unwrap().queue.try_lock().is_ok());
            }
        }
        let (mut mb, scope) = crate::scope(|| mailbox(|_: Probe| unreachable!()));
        let (tx, _rx) = std::sync::mpsc::channel();
        mb.home = Some(tx);
        mb.send(Probe(Arc::downgrade(&mb.state)));
        drop(scope);
        assert!(mb.state.queue.lock().unwrap().is_empty());
    }

    #[test]
    fn future_waker_coalesces_and_re_wakes_during_poll() {
        use crate::*;
        struct TwoStep {
            polls: Rc<RefCell<usize>>,
            waker: Rc<RefCell<Option<Waker>>>,
        }
        impl Future for TwoStep {
            type Output = ();
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                let mut p = self.polls.borrow_mut();
                *p += 1;
                if *p == 1 {
                    *self.waker.borrow_mut() = Some(cx.waker().clone());
                    Poll::Pending
                } else if *p == 2 {
                    // Self-wake during poll must not be lost.
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            }
        }
        let mut a = testing::TestApp::new(100.0, 100.0, col);
        let polls = Rc::new(RefCell::new(0));
        let waker = Rc::new(RefCell::new(None));
        spawn(TwoStep { polls: polls.clone(), waker: waker.clone() });
        assert_eq!(*polls.borrow(), 1);
        // Multiple wakes before poll coalesce.
        let w = waker.borrow_mut().take().unwrap();
        w.wake_by_ref();
        w.wake_by_ref();
        w.wake();
        a.update();
        assert_eq!(*polls.borrow(), 3);
    }
}
