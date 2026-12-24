//! Threads that share many small jobs. To start new threads for each job would cost more time than
//! the job itself, so they wait in a loop while a question is being answered.
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};

type Job = dyn Fn(usize) + Sync;

struct Shared {
    /// Goes up with each job. `END` ends the helpers.
    round: AtomicU32,
    /// The job, and how many parts it has.
    job: UnsafeCell<(*const Job, usize)>,
    next: AtomicUsize,
    /// Helpers that are not ready with this job yet.
    busy: AtomicUsize,
    broken: AtomicU32,
}

const END: u32 = u32::MAX;

// SAFETY: only `Team::each` writes `job`, and only while no helper works. The helpers read it after
// they saw the new `round`, and `each` does not return before all of them are ready.
unsafe impl Sync for Shared {}

pub struct Team<'a> {
    shared: &'a Shared,
    helpers: usize,
}

/// Runs `work` with a team of so many threads. They end with it.
pub fn with<T>(threads: usize, work: impl FnOnce(&mut Team) -> T) -> T {
    let helpers = threads.max(1) - 1;
    let nothing: *const Job = &|_| ();
    let shared = Shared {
        round: AtomicU32::new(0),
        job: UnsafeCell::new((nothing, 0)),
        next: AtomicUsize::new(0),
        busy: AtomicUsize::new(0),
        broken: AtomicU32::new(0),
    };
    /// Also when the work panics. Otherwise the helpers would wait for ever.
    struct Leave<'a>(&'a Shared);
    impl Drop for Leave<'_> {
        fn drop(&mut self) {
            self.0.round.store(END, Release);
        }
    }
    std::thread::scope(|s| {
        let leave = Leave(&shared);
        for _ in 0..helpers {
            s.spawn(|| leave.0.help());
        }
        work(&mut Team { shared: leave.0, helpers })
    })
}

impl Shared {
    fn help(&self) {
        let mut seen = 0;
        loop {
            let mut turns = 0u32;
            let round = loop {
                let now = self.round.load(Acquire);
                if now != seen {
                    break now;
                }
                turns += 1;
                // Another program may need this processor.
                if turns.is_multiple_of(4096) { std::thread::yield_now() } else { std::hint::spin_loop() }
            };
            if round == END {
                return;
            }
            seen = round;
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.work())).is_err() {
                self.broken.store(1, Release);
            }
            self.busy.fetch_sub(1, AcqRel);
        }
    }

    fn work(&self) {
        // SAFETY: see above. The job lives until `each` returns.
        let (job, parts) = unsafe { *self.job.get() };
        let job = unsafe { &*job };
        loop {
            let part = self.next.fetch_add(1, Relaxed);
            if part >= parts {
                return;
            }
            job(part);
        }
    }
}

impl Team<'_> {
    /// Does all parts, in any order. A quick thread takes more of them than a slow one.
    pub fn each(&mut self, parts: usize, job: &(dyn Fn(usize) + Sync)) {
        if parts <= 1 || self.helpers == 0 {
            return (0..parts).for_each(job);
        }
        let s = self.shared;
        /// Nobody may leave while a helper still uses the job, also after a panic.
        struct Wait<'a>(&'a Shared);
        impl Drop for Wait<'_> {
            fn drop(&mut self) {
                let mut turns = 0u32;
                while self.0.busy.load(Acquire) > 0 {
                    turns += 1;
                    if turns.is_multiple_of(4096) { std::thread::yield_now() } else { std::hint::spin_loop() }
                }
            }
        }
        // SAFETY: the job is forgotten before this function returns, so its true life is long enough.
        let job: *const Job = unsafe { std::mem::transmute::<*const (dyn Fn(usize) + Sync + '_), *const Job>(job) };
        // SAFETY: no helper works now, see `Wait`.
        unsafe { *s.job.get() = (job, parts) };
        s.next.store(0, Relaxed);
        s.busy.store(self.helpers, Relaxed);
        let round = s.round.load(Relaxed);
        s.round.store(if round + 1 == END { 1 } else { round + 1 }, Release);
        {
            let _wait = Wait(s);
            s.work();
        }
        assert!(s.broken.load(Acquire) == 0, "a helper broke");
    }

    /// Cuts `all` into pieces of this size and gives each one to a thread.
    pub fn pieces<T: Send>(&mut self, all: &mut [T], size: usize, job: impl Fn(usize, &mut [T]) + Sync) {
        let open = Open(all.as_mut_ptr(), all.len());
        self.each(all.len().div_ceil(size.max(1)), &|n| {
            // SAFETY: each number comes only once, so nobody else has this piece.
            job(n, unsafe { open.piece(n * size, size) });
        });
    }
}

/// A list into which many threads write, each in its own places.
pub struct Open<T>(*mut T, usize);

// SAFETY: who calls `piece` promises that nobody else has these places.
unsafe impl<T: Send> Sync for Open<T> {}

impl<T> Open<T> {
    pub fn new(all: &mut [T]) -> Open<T> {
        Open(all.as_mut_ptr(), all.len())
    }

    /// # Safety
    /// No two pieces that live at the same time may have a place in common, and the list must live longer.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn piece(&self, from: usize, size: usize) -> &mut [T] {
        assert!(from <= self.1);
        // SAFETY: it is inside the list, and the caller promised the rest.
        unsafe { std::slice::from_raw_parts_mut(self.0.add(from), size.min(self.1 - from)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_is_done_once() {
        for threads in [1, 2, 5] {
            with(threads, |team| {
                for parts in [0, 1, 2, 100, 1001] {
                    let mut all = vec![0; parts * 3];
                    team.pieces(&mut all, 3, |n, piece| piece.iter_mut().for_each(|x| *x += n + 1));
                    assert!(all.iter().enumerate().all(|(k, x)| *x == k / 3 + 1), "{threads} threads, {parts} parts");
                }
            });
        }
    }

    #[test]
    fn a_broken_job_ends_and_does_not_hang() {
        let broke = std::panic::catch_unwind(|| with(3, |team| team.each(50, &|n| assert!(n != 40, "broken on purpose"))));
        assert!(broke.is_err());
    }
}
