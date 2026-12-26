//! A few threads that share out loops. They sleep between frames.

use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

type Job = *const (dyn Fn(usize) + Sync);

struct State {
    job: Option<(Job, usize)>,
    end: bool,
}
unsafe impl Send for State {}

struct Shared {
    state: Mutex<State>,
    go: Condvar,
    /// Counts jobs, so threads can watch for the next one for a moment without the lock.
    round: AtomicU32,
    next: AtomicUsize,
    /// Threads that may still be looking at the job.
    inside: AtomicUsize,
    /// A part panicked on one of the threads.
    failed: AtomicBool,
}

pub struct Pool(Arc<Shared>);

impl Pool {
    pub fn new(threads: usize) -> Pool {
        let s = Arc::new(Shared {
            state: Mutex::new(State { job: None, end: false }), go: Condvar::new(), round: AtomicU32::new(0), next: AtomicUsize::new(0), inside: AtomicUsize::new(0), failed: AtomicBool::new(false),
        });
        spawn(s.clone(), threads.saturating_sub(1));
        Pool(s)
    }

    /// Calls `f` with every number below `n`, on several threads, and returns when all are done.
    pub fn run(&self, n: usize, f: &(dyn Fn(usize) + Sync)) {
        let s = &*self.0;
        if n < 2 {
            return (0..n).for_each(f);
        }
        s.next.store(0, Relaxed);
        // The lifetime ends when this returns, and by then no thread has it any more.
        let job: Job = unsafe { std::mem::transmute(f as *const (dyn Fn(usize) + Sync)) };
        {
            let mut g = s.state.lock().unwrap();
            g.job = Some((job, n));
            s.round.fetch_add(1, Release);
        }
        s.go.notify_all();
        // Whatever happens, the others have to be done with `f` before this returns.
        let own = catch_unwind(AssertUnwindSafe(|| share(s, f, n)));
        s.state.lock().unwrap().job = None;
        while s.inside.load(Acquire) > 0 {
            std::hint::spin_loop();
        }
        let failed = s.failed.swap(false, Relaxed);
        if let Err(e) = own {
            resume_unwind(e);
        }
        assert!(!failed, "drawing failed on another thread");
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let mut g = self.0.state.lock().unwrap();
        g.end = true;
        self.0.round.fetch_add(1, Release);
        drop(g);
        self.0.go.notify_all();
    }
}

fn share(s: &Shared, f: &(dyn Fn(usize) + Sync), n: usize) {
    loop {
        let i = s.next.fetch_add(1, Relaxed);
        if i >= n {
            return;
        }
        f(i);
    }
}

/// Each thread starts the next two, so starting them holds nobody up.
fn spawn(s: Arc<Shared>, left: usize) {
    if left == 0 {
        return;
    }
    let (a, b) = ((left - 1).div_ceil(2), (left - 1) / 2);
    _ = std::thread::Builder::new().name("paint".into()).spawn(move || {
        spawn(s.clone(), a);
        spawn(s.clone(), b);
        let mut seen = u32::MAX;
        loop {
            // The next loop of the same frame usually follows within microseconds.
            for _ in 0..2000 {
                if s.round.load(Acquire) != seen {
                    break;
                }
                std::hint::spin_loop();
            }
            let mut g = s.state.lock().unwrap();
            while s.round.load(Acquire) == seen && !g.end {
                g = s.go.wait(g).unwrap();
            }
            if g.end {
                return;
            }
            seen = s.round.load(Acquire);
            let Some((job, n)) = g.job else { continue };
            s.inside.fetch_add(1, AcqRel);
            drop(g);
            if catch_unwind(AssertUnwindSafe(|| share(&s, unsafe { &*job }, n))).is_err() {
                s.failed.store(true, Relaxed);
            }
            s.inside.fetch_sub(1, Release);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_part_runs_once() {
        let p = Pool::new(5);
        for n in [0, 1, 2, 50, 300] {
            for _ in 0..200 {
                let hits: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
                p.run(n, &|i| _ = hits[i].fetch_add(1, Relaxed));
                assert!(hits.iter().all(|h| h.load(Relaxed) == 1));
            }
        }
    }

    #[test]
    fn a_panic_in_any_part_comes_out() {
        let p = Pool::new(5);
        for bad in 0..60 {
            let r = catch_unwind(AssertUnwindSafe(|| p.run(60, &|i| if i == bad { resume_unwind(Box::new(i)) })));
            assert!(r.is_err());
            p.run(60, &|_| ());
        }
    }
}
