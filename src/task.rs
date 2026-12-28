//! Timers, background work and futures, all reporting back on the app thread.

use crate::{app::{AppEvent, post, reports_to}, clock::now};
use std::{
    any::Any,
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    future::Future,
    marker::PhantomData,
    panic::AssertUnwindSafe,
    pin::Pin,
    rc::Rc,
    sync::{Arc, Mutex, mpsc::Sender},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

type Callback = Rc<RefCell<dyn FnMut()>>;
type Done = Box<dyn FnOnce(Box<dyn Any + Send>)>;

#[derive(Default)]
pub(crate) struct Tasks {
    next: u64,
    timers: BTreeMap<(Instant, u64), (Callback, Option<Duration>)>,
    frames: Vec<(u64, Instant, Rc<RefCell<dyn FnMut(f32)>>)>,
    asked: bool,
    waiting: BTreeMap<u64, Done>,
    futures: BTreeMap<u64, Pin<Box<dyn Future<Output = ()>>>>,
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
        let _gone: (Vec<_>, Vec<_>) = tasks(|t| (t.timers.extract_if(.., |k, _| k.1 == self.0).collect(), t.frames.extract_if(.., |f| f.0 == self.0).collect()));
    }
}

/// Runs `f` once on the app thread after `d`.
pub fn after(d: Duration, f: impl FnOnce() + 'static) -> Timer {
    let mut f = Some(f);
    start(d, None, move || {
        if let Some(f) = f.take() {
            f()
        }
    })
}
/// Runs `f` on the app thread every `d`, until stopped or until the surrounding scope ends.
pub fn every(d: Duration, f: impl FnMut() + 'static) -> Timer {
    let t = start(d, Some(d.max(Duration::from_micros(100))), f);
    crate::reactive::on_cleanup(move || t.stop());
    t
}
/// Longer than any app runs, and still something a clock can count.
const AGES: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

fn start(d: Duration, again: Option<Duration>, f: impl FnMut() + 'static) -> Timer {
    let n = id();
    tasks(|t| t.timers.insert((now() + d.min(AGES), n), (Rc::new(RefCell::new(f)), again.map(|d| d.min(AGES)))));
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
            waiting: t.waiting.extract_if(.., |k, _| theirs(*k)).collect(),
            frames: t.frames.extract_if(.., |f| theirs(f.0)).collect(),
            asked: false,
            futures: t.futures.extract_if(.., |k, _| theirs(*k)).collect(),
        }
    })
}

#[cfg(feature = "dev")]
pub(crate) fn put_back(old: Tasks) {
    let _failed = take_app();
    tasks(|t| {
        t.timers.extend(old.timers);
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
    tasks(|t| t.asked = false);
    let now = now();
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
    while let Some((f, n)) = tasks(|t| {
        let ((at, n), _) = t.timers.first_key_value().filter(|e| e.0.0 <= now).map(|(k, v)| (*k, v.1))?;
        let (f, again) = t.timers.remove(&(at, n)).unwrap();
        if let Some(d) = again {
            // Keeps the beat, but skips beats that were missed entirely.
            let next = if at + d > now { at + d } else { now + d };
            t.timers.insert((next, n), (f.clone(), again));
        }
        Some((f, n))
    }) {
        let _dev = crate::dev::task(n);
        (f.borrow_mut())();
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

type Letter = Rc<RefCell<dyn FnMut(Box<dyn Any + Send>)>>;
thread_local!(static BOXES: RefCell<BTreeMap<u64, Letter>> = RefCell::default());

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
    BOXES.with(|b| b.borrow_mut().insert(n, Rc::new(RefCell::new(move |v: Box<dyn Any + Send>| f(*v.downcast::<T>().unwrap())))));
    crate::reactive::on_cleanup(move || drop(BOXES.with(|b| b.borrow_mut().remove(&n))));
    Mailbox { n, home: reports_to(None), _of: PhantomData }
}
/// Where other threads send to. Made with [`mailbox`].
pub struct Mailbox<T> {
    n: u64,
    home: Option<Sender<AppEvent>>,
    _of: PhantomData<fn(T)>,
}
impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Mailbox { n: self.n, home: self.home.clone(), _of: PhantomData }
    }
}
impl<T: Send + 'static> Mailbox<T> {
    /// Returns at once, and nothing happens if the app is gone.
    pub fn send(&self, v: T) {
        let (n, v): (_, Box<dyn Any + Send>) = (self.n, Box::new(v));
        if let Some(h) = &self.home {
            _ = h.send(AppEvent::Run(Box::new(move || if let Some(f) = BOXES.with(|b| b.borrow().get(&n).cloned()) {
                (f.borrow_mut())(v)
            })));
        }
    }
}

struct Notify(u64, Option<Sender<AppEvent>>);
impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        let n = self.0;
        if let Some(s) = &self.1 {
            _ = s.send(AppEvent::Run(Box::new(move || poll(n))));
        }
    }
}

/// Runs a future on the app thread. It may use signals and elements freely between its awaits. It starts at once, and an
/// effect that starts one does not follow what it reads.
pub fn spawn(f: impl Future<Output = ()> + 'static) {
    let n = id();
    tasks(|t| t.futures.insert(n, Box::pin(f)));
    crate::untrack(|| poll(n));
}

fn poll(n: u64) {
    let Some(mut f) = tasks(|t| t.futures.remove(&n)) else { return };
    let w = Waker::from(Arc::new(Notify(n, reports_to(None))));
    if let Poll::Pending = f.as_mut().poll(&mut Context::from_waker(&w)) {
        tasks(|t| t.futures.insert(n, f));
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
}
