//! Time spent in each step of an extraction, to find out what is worth making faster.
// shortcut: one set of counters for the whole process, because only one extraction runs at a time;
// move them into `Job` if that changes.
use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Reading the input files.
pub(crate) static READ: AtomicU64 = AtomicU64::new(0);
/// Getting the data ready: reading, decrypting and decompressing.
pub(crate) static SOURCE: AtomicU64 = AtomicU64::new(0);
pub(crate) static WRITE: AtomicU64 = AtomicU64::new(0);
/// Creating and closing files and folders.
pub(crate) static CREATE: AtomicU64 = AtomicU64::new(0);

/// Reading and writing happen at the same time, so the sum may be more than the total.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Times {
    /// Before extracting: opening, decompressing solid files, checking hashes.
    pub prepare: Duration,
    pub read: Duration,
    /// Decrypting and decompressing.
    pub decode: Duration,
    pub write: Duration,
    pub create: Duration,
}

thread_local! {
    static HELPER: Cell<bool> = const { Cell::new(false) };
}

/// Call in a thread that works at the same time as another one that is already counted.
pub(crate) fn do_not_count_this_thread() {
    HELPER.set(true);
}

pub(crate) fn timed<T>(step: &AtomicU64, f: impl FnOnce() -> T) -> T {
    if HELPER.get() {
        return f();
    }
    let start = Instant::now();
    let r = f();
    step.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    r
}

pub(crate) fn reset() {
    [&READ, &SOURCE, &WRITE, &CREATE].into_iter().for_each(|c| c.store(0, Relaxed));
}

pub(crate) fn times() -> Times {
    let get = |c: &AtomicU64| Duration::from_nanos(c.load(Relaxed));
    let prepare = Duration::ZERO; // only the caller knows
    Times { prepare, read: get(&READ), decode: get(&SOURCE).saturating_sub(get(&READ)), write: get(&WRITE), create: get(&CREATE) }
}
