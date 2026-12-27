/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Threads that take turns with the main one many thousands of times a second.
//!
//! Between two parallel sections lies one matrix solution, often only some tens
//! of microseconds. Waking a sleeping thread takes about as long, so workers
//! keep looking for work for a while before they go to sleep.
//!
//! On a busy machine a worker may not get a core for milliseconds. So a section does not
//! wait for workers that have not come by the time the work is given out: they
//! find it closed. One that loses its core while it holds a piece of the work does have
//! to be waited for. After that the main thread works alone for some time, so that such waits
//! cost no more than a tenth of the run. Which threads take part changes nothing in the results, as the pieces of
//! work and the order in which their results are added are always the same.

use std::cell::UnsafeCell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::Arc;
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

/// How long a worker looks for work before it sleeps.
const PATIENCE: Duration = Duration::from_micros(100);

/// How often the main thread looks whether the others have finished before it lets another
/// thread have its core.
const PATIENT_SPINS: u32 = 1024;

/// A wait this long, at the end of a section, is for a worker without a core. The pieces of
/// work take some microseconds, a turn of another program milliseconds.
const LOST: Duration = Duration::from_micros(200);
/// The main thread then works alone for this many times as long as it has waited.
const ALONE: u32 = 10;

type Job = &'static (dyn Fn() + Sync);

/// The state of a pool: how many workers are busy with the present job, whether others may
/// join them, and the number of the job.
const ONE_WORKER: u64 = 1;
const BUSY: u64 = 0xffff;
const OPEN: u64 = 0x1_0000;
const NEXT_JOB: u64 = 0x2_0000;

struct Shared {
    state: AtomicU64,
    /// Written only by the main thread while the state is closed and no worker is busy.
    job: UnsafeCell<Option<Job>>,
    failed: AtomicBool,
    quit: AtomicBool,
}
// SAFETY: `job` is written before the state is opened and released. It is read only by
// workers that have joined, which needs an open state, and not written again until the state
// is closed and all of these have left.
unsafe impl Sync for Shared {}

pub(crate) struct Pool {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    handles: Vec<Thread>,
    /// No others are asked before this time.
    alone_until: Option<Instant>,
}

impl Pool {
    /// A pool in which `threads` threads work, the calling one included.
    pub fn new(threads: usize) -> Pool {
        let shared = Arc::new(Shared {
            state: AtomicU64::new(0),
            job: UnsafeCell::new(None),
            failed: AtomicBool::new(false),
            quit: AtomicBool::new(false),
        });
        let workers: Vec<_> = (1..threads)
            .map(|k| {
                let s = shared.clone();
                thread::Builder::new().name(format!("sumac-{k}")).spawn(move || work(&s)).expect("cannot start a thread")
            })
            .collect();
        let handles = workers.iter().map(|w| w.thread().clone()).collect();
        Pool { shared, workers, handles, alone_until: None }
    }

    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// Hands out `0..n` to the threads of this pool, for one call of [`Pool::run`].
    #[inline(always)]
    pub fn counter(&self, n: usize) -> Counter {
        Counter { next: AtomicUsize::new(0), n, alone: self.workers.is_empty() }
    }

    /// Run `f` on this thread and on all others that come before it is done here, and
    /// return when all of them have finished. The threads must divide the work among
    /// themselves.
    #[inline(always)]
    pub fn run(&mut self, f: &(dyn Fn() + Sync)) {
        if self.workers.is_empty() {
            return f();
        }
        self.share(f)
    }
    #[cold]
    fn share(&mut self, f: &(dyn Fn() + Sync)) {
        if let Some(until) = self.alone_until {
            if Instant::now() < until {
                return f();
            }
            self.alone_until = None;
        }
        // SAFETY: the reference is used only by workers that have joined. After closing the
        // state, this function waits for all of them even if `f` panics.
        let job = unsafe { std::mem::transmute::<&(dyn Fn() + Sync), Job>(f) };
        let state = &self.shared.state;
        // SAFETY: the state is closed and no worker is busy, so nobody reads `job` now.
        unsafe { *self.shared.job.get() = Some(job) };
        state.fetch_add(NEXT_JOB | OPEN, SeqCst);
        for h in &self.handles {
            h.unpark();
        }
        let mine = catch_unwind(AssertUnwindSafe(f));
        state.fetch_and(!OPEN, SeqCst);
        let mut spins = 0u32;
        let mut waiting = None;
        while state.load(Acquire) & BUSY != 0 {
            spins += 1;
            // One of them may be waiting for this very core.
            if spins % PATIENT_SPINS == 0 {
                waiting.get_or_insert_with(Instant::now);
                thread::yield_now();
            } else {
                std::hint::spin_loop();
            }
        }
        if let Some(waited) = waiting.map(|w| w.elapsed()).filter(|&w| w > LOST) {
            self.alone_until = Some(Instant::now() + ALONE * waited);
        }
        if let Err(p) = mine {
            resume_unwind(p);
        }
        if self.shared.failed.swap(false, Relaxed) {
            panic!("a worker thread panicked");
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        self.shared.state.fetch_add(NEXT_JOB, SeqCst);
        for w in self.workers.drain(..) {
            w.thread().unpark();
            let _ = w.join();
        }
    }
}

fn work(s: &Shared) {
    // The last job seen, whether taken part in or not.
    let mut seen = 0;
    loop {
        let start = Instant::now();
        let mut spins = 0u32;
        let mut state = s.state.load(Acquire);
        while state / NEXT_JOB == seen {
            spins += 1;
            // Reading the clock is slow; look at it now and then.
            if spins % 256 == 0 && start.elapsed() > PATIENCE {
                // A wake-up between the check and this call is not lost: it
                // makes the call return at once.
                thread::park();
            } else {
                std::hint::spin_loop();
            }
            state = s.state.load(Acquire);
        }
        // Join, unless the job is over or another has begun meanwhile.
        while state & OPEN != 0 {
            match s.state.compare_exchange_weak(state, state + ONE_WORKER, AcqRel, Acquire) {
                Ok(_) => {
                    // SAFETY: this worker has joined, so `job` stays until it leaves.
                    let job = unsafe { (*s.job.get()).expect("a job was announced") };
                    if catch_unwind(AssertUnwindSafe(job)).is_err() {
                        s.failed.store(true, Relaxed);
                    }
                    s.state.fetch_sub(ONE_WORKER, Release);
                    break;
                }
                Err(now) => state = now,
            }
        }
        seen = state / NEXT_JOB;
        // Asked here, after the last look at the state: a worker that came too late to join
        // may have seen the number with which the pool ends, and no other follows that one.
        if s.quit.load(SeqCst) {
            return;
        }
    }
}

/// Hands out `0..n` in pieces to whoever asks first.
pub(crate) struct Counter {
    next: AtomicUsize,
    n: usize,
    /// One thread needs no atomic addition. In a circuit of ten devices, where a piece is a single
    /// device, those took more time than some of the pieces.
    alone: bool,
}
impl Counter {
    #[inline(always)]
    pub fn take(&self) -> Option<usize> {
        let k = if self.alone {
            let k = self.next.load(Relaxed);
            self.next.store(k + 1, Relaxed);
            k
        } else {
            self.next.fetch_add(1, Relaxed)
        };
        (k < self.n).then_some(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_work_is_done_once_and_no_thread_comes_twice() {
        let mut pool = Pool::new(4);
        for pause in [0, 0, 300] {
            for round in 0..500 {
                let (calls, sum) = (AtomicUsize::new(0), AtomicUsize::new(0));
                let work = pool.counter(100);
                pool.run(&|| {
                    calls.fetch_add(1, Relaxed);
                    while let Some(k) = work.take() {
                        sum.fetch_add(k, Relaxed);
                    }
                });
                let calls = calls.into_inner();
                assert!((1..=4).contains(&calls), "round {round}: {calls} threads");
                assert_eq!(sum.into_inner(), 4950, "round {round}");
                if pause > 0 && round % 50 == 0 {
                    // Long enough for the workers to fall asleep.
                    thread::sleep(Duration::from_micros(pause));
                }
            }
        }
    }

    #[test]
    fn a_panic_is_passed_on_and_the_pool_survives() {
        let mut pool = Pool::new(3);
        for _ in 0..3 {
            let first = AtomicBool::new(true);
            let r = catch_unwind(AssertUnwindSafe(|| {
                pool.run(&|| {
                    if first.swap(false, SeqCst) {
                        panic!("on purpose");
                    }
                })
            }));
            assert!(r.is_err());
        }
        let n = AtomicUsize::new(0);
        pool.run(&|| {
            n.fetch_add(1, SeqCst);
        });
        assert!((1..=3).contains(&n.into_inner()));
    }

    /// A worker on its way to a section must not miss that the pool has ended meanwhile.
    #[test]
    fn a_pool_ends_while_its_workers_are_still_coming() {
        let (done, wait) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for _ in 0..1000 {
                let mut pool = Pool::new(4);
                pool.run(&|| {});
                drop(pool);
            }
            let _ = done.send(());
        });
        assert!(wait.recv_timeout(Duration::from_secs(60)).is_ok(), "a pool waits for a worker that sleeps for good");
    }

    /// Workers do take part, and one that comes late does not hold up the others.
    #[test]
    fn a_section_ends_without_those_who_have_not_come() {
        let mut pool = Pool::new(2);
        let main = thread::current().id();
        let deadline = Instant::now() + Duration::from_secs(20);
        // A piece that waits for the other thread shows that it comes.
        let came = AtomicBool::new(false);
        pool.run(&|| {
            if thread::current().id() != main {
                came.store(true, SeqCst);
            }
            while !came.load(SeqCst) && Instant::now() < deadline {
                std::hint::spin_loop();
            }
        });
        assert!(came.into_inner(), "the worker never came");
        // A stand-in for a worker without a core: its handle leads nowhere, and it sleeps.
        thread::sleep(Duration::from_millis(5));
        pool.handles.clear();
        let calls = AtomicUsize::new(0);
        pool.run(&|| {
            calls.fetch_add(1, SeqCst);
        });
        assert_eq!(calls.into_inner(), 1);
    }

    /// After a long wait for one that had joined, the main thread works alone for a time.
    #[test]
    fn a_worker_that_lost_its_core_is_not_asked_at_once() {
        let mut pool = Pool::new(2);
        let main = thread::current().id();
        let deadline = Instant::now() + Duration::from_secs(20);
        let came = AtomicBool::new(false);
        pool.run(&|| {
            if thread::current().id() != main {
                came.store(true, SeqCst);
                // Still busy when the main thread has long finished.
                thread::sleep(Duration::from_millis(100));
            }
            while !came.load(SeqCst) && Instant::now() < deadline {
                std::hint::spin_loop();
            }
        });
        let until = pool.alone_until.expect("the wait was noticed");
        while Instant::now() + Duration::from_millis(500) < until {
            let calls = AtomicUsize::new(0);
            pool.run(&|| {
                calls.fetch_add(1, SeqCst);
                thread::sleep(Duration::from_millis(1));
            });
            assert_eq!(calls.into_inner(), 1);
        }
        // And later it is asked again.
        thread::sleep(until.saturating_duration_since(Instant::now()));
        pool.run(&|| {});
        assert!(pool.alone_until != Some(until));
    }
}
