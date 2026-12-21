// Mirrors ProteoWizard pwiz/data/msdata/SpectrumWorkerThreads.cpp at ed8dc8a (Apache-2.0):
// worker threads fetch spectra ahead of a writer that consumes them strictly in index order.
// See NOTICE.

//! Ordered parallel read-ahead (pwiz `SpectrumWorkerThreads`).
//!
//! [`ordered`] runs `work(i)` for `i` in `0..size` on worker threads, at most `window` items
//! ahead of the consumer, and hands results to a single consumer in the order it asks for them.
//! The consumer sees exactly what a sequential loop would see, so output is unchanged; only
//! wall time differs. With one thread nothing is spawned and `work` runs on the caller's thread.
//!
//! Like pwiz, the read-ahead window is `threads * 4` items; unlike pwiz the thread count is not
//! capped at 16 and is set by the caller (`--threads`, an extra not in pwiz).

use crate::model::{Result, SpectrumList, SpectrumPtr};
use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;

/// Worker threads to use when none are requested: `$AJS_CPU` if set to a positive integer,
/// else the available parallelism.
pub fn default_thread_count() -> usize {
    std::env::var("AJS_CPU")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| thread::available_parallelism().map_or(1, |n| n.get()))
}

/// Items in flight or buffered per worker thread (pwiz `maxProcessedTaskCount_ = numThreads_ * 4`).
pub const WINDOW_PER_THREAD: usize = 4;

struct State<T> {
    /// Next index a worker will claim.
    next: usize,
    /// Index the consumer will take next; workers stay below `want + window`.
    want: usize,
    done: HashMap<usize, thread::Result<T>>,
    stop: bool,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    work_cv: Condvar,
    done_cv: Condvar,
    size: usize,
    window: usize,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Stops the workers when the consumer returns or unwinds.
struct StopGuard<'a, T>(&'a Shared<T>);

impl<T> Drop for StopGuard<'_, T> {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.work_cv.notify_all();
    }
}

fn worker<T>(shared: &Shared<T>, work: &(dyn Fn(usize) -> T + Sync)) {
    loop {
        let i = {
            let mut st = shared.lock();
            loop {
                if st.stop {
                    return;
                }
                if st.next < shared.size && st.next < st.want + shared.window {
                    let i = st.next;
                    st.next += 1;
                    break i;
                }
                st = shared.work_cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        };
        let r = panic::catch_unwind(AssertUnwindSafe(|| work(i)));
        shared.lock().done.insert(i, r);
        shared.done_cv.notify_all();
    }
}

fn fetch<T>(shared: &Shared<T>, work: &(dyn Fn(usize) -> T + Sync), i: usize) -> T {
    let mut st = shared.lock();
    if i < st.want {
        // asked again for an index already handed out: compute it here
        drop(st);
        return work(i);
    }
    st.want = i;
    if st.next < i {
        st.next = i;
    }
    st.done.retain(|&k, _| k >= i);
    shared.work_cv.notify_all();
    loop {
        if let Some(r) = st.done.remove(&i) {
            st.want = i + 1;
            drop(st);
            shared.work_cv.notify_all();
            return r.unwrap_or_else(|p| panic::resume_unwind(p));
        }
        st = shared.done_cv.wait(st).unwrap_or_else(|e| e.into_inner());
    }
}

/// Runs `body` with a getter that returns `work(i)`. With `threads > 1`, `work` runs ahead on
/// `threads` scoped worker threads, at most `threads * 4` items past the last index taken.
/// The getter is meant to be called with increasing indices; any other index is computed on
/// the caller's thread. A panic in `work` resumes in the getter. Workers stop when `body`
/// returns, after finishing the item each is on.
pub fn ordered<T, R>(
    size: usize,
    threads: usize,
    work: impl Fn(usize) -> T + Sync,
    body: impl FnOnce(&mut dyn FnMut(usize) -> T) -> R,
) -> R
where
    T: Send,
{
    let threads = threads.min(size);
    if threads <= 1 {
        return body(&mut |i| work(i));
    }
    let shared = Shared {
        state: Mutex::new(State {
            next: 0,
            want: 0,
            done: HashMap::new(),
            stop: false,
        }),
        work_cv: Condvar::new(),
        done_cv: Condvar::new(),
        size,
        window: threads * WINDOW_PER_THREAD,
    };
    let work: &(dyn Fn(usize) -> T + Sync) = &work;
    thread::scope(|s| {
        let guard = StopGuard(&shared);
        for _ in 0..threads {
            s.spawn(|| worker(&shared, work));
        }
        let r = body(&mut |i| fetch(&shared, work, i));
        drop(guard);
        r
    })
}

/// [`ordered`] over `list.spectrum(i, true)` followed by `post` (run on the worker thread too).
pub fn with_spectra<T, R>(
    list: &dyn SpectrumList,
    threads: usize,
    post: impl Fn(SpectrumPtr) -> T + Sync,
    body: impl FnOnce(&mut dyn FnMut(usize) -> Result<T>) -> R,
) -> R
where
    T: Send,
{
    ordered(
        list.size(),
        threads,
        |i| list.spectrum(i, true).map(&post),
        body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_matches_sequential() {
        for threads in [1, 2, 3, 8] {
            let got = ordered(
                1000,
                threads,
                |i| i * i,
                |get| (0..1000).map(get).collect::<Vec<_>>(),
            );
            assert_eq!(got, (0..1000).map(|i| i * i).collect::<Vec<_>>());
        }
    }

    #[test]
    fn ordered_early_exit_and_skips() {
        let got = ordered(100, 4, |i| i, |get| vec![get(0), get(5), get(3), get(99)]);
        assert_eq!(got, vec![0, 5, 3, 99]);
        let got = ordered(1_000_000, 8, |i| i, |get| get(0));
        assert_eq!(got, 0);
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn ordered_propagates_panics() {
        ordered(
            50,
            4,
            |i| {
                assert!(i != 7, "boom");
                i
            },
            |get| (0..50).map(get).sum::<usize>(),
        );
    }
}
