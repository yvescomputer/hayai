//! The time, as everything in Hayai sees it. Tests can hold it still and move it by hand.

use std::{cell::Cell, sync::OnceLock, time::Instant};

thread_local!(static HELD: Cell<Option<Instant>> = const { Cell::new(None) });

pub(crate) fn now() -> Instant {
    HELD.get().unwrap_or_else(Instant::now)
}
/// Holds the clock of this thread at `t`, or lets it run again.
pub(crate) fn hold(t: Option<Instant>) {
    HELD.set(t)
}

/// With HAYAI_TRACE set: when the app started.
static TRACED: OnceLock<Option<Instant>> = OnceLock::new();

pub(crate) fn trace_from(start: Instant) {
    _ = TRACED.set(std::env::var_os("HAYAI_TRACE").map(|_| start));
}
/// With HAYAI_TRACE set, prints how long after the start something happened.
pub(crate) fn mark(what: &str) {
    if let Some(Some(t)) = TRACED.get() {
        eprintln!("{:7.2} ms  {what}", t.elapsed().as_secs_f64() * 1e3);
    }
}
