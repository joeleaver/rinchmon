//! A process's run delay, thread by thread: how long its threads waited,
//! runnable, for a CPU between two reads, with what the kernel can
//! over-count bounded.
//!
//! # The kernel's over-count
//!
//! Each thread's `/proc/<pid>/task/<tid>/schedstat` gives its run delay:
//! the time it has spent on a run queue waiting for a CPU. The kernel adds
//! a wait when the thread reaches a CPU (`sched_info_arrive()`), measured
//! from a `last_queued` stamp set when it was queued. With EEVDF's delayed
//! dequeue (Linux 6.12 and later, v7.0 included), a thread going to sleep
//! can stay on its run queue for a while (`sched_delayed`). If the load
//! balancer migrates it then, `sched_info_enqueue()` stamps it as queued on
//! the new CPU, and the delayed dequeue that follows does not go through
//! `sched_info_dequeue()`, so the stamp stays while the thread sleeps. When
//! it next wakes, however much later, its whole sleep is added as run
//! delay: a thread asleep since boot adds about the uptime at once. Wei
//! Yang's patch ("sched/stats: Fix `run_delay` over-count", LKML, September
//! 2026) stops `sched_info_enqueue()` re-arming the stamp for a
//! `sched_delayed` thread; it is not merged as of v7.0.
//!
//! # The check
//!
//! Between two reads an `interval` apart, a thread that was not waiting at
//! the first read can have waited at most the interval. So a process whose
//! threads together report more than threads × interval
//! ([`Waited::bounded`]) cannot all be telling the truth: each of its
//! threads is then counted for at most the interval. Otherwise the run
//! delays are taken as the kernel gives them.
//!
//! What the check can still miss:
//!
//! - **An over-count under the process's bound.** A process whose stale
//!   waits add up to less than its threads × interval, as when one sleeper
//!   of a many-threaded process wakes, passes as it is. Over-counts spread
//!   across many processes, each under its own bound, all pass.
//! - **Whether a thread was waiting at the first read.** A thread that was
//!   on a run queue then can truly report more than the interval (its wait
//!   began before the read). Its state at that read is not read (that would
//!   be a second file per thread on every read), so in a process the check
//!   bounds, such a thread is cut to the interval too: that interval reads
//!   low.
//! - **A thread that could not be read last time.** It is left out of the
//!   baseline, so at the next read its whole run delay counts as new, and
//!   can push its process over the bound. `schedstat` is readable by
//!   anyone, so this needs a thread whose file fails to read while it runs.
//! - **When each process is read.** The interval is the time between two
//!   samples, not between two reads of this process's files, which differ
//!   by however long the reads before it took. In a process the check
//!   bounds, a thread that waited the whole interval can be cut by that
//!   difference.

use std::time::Duration;

/// One thread's run delay at a read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThreadDelay {
    /// The thread's id.
    pub tid: u32,
    /// Nanoseconds it has waited, runnable, for a CPU since it started
    /// (`schedstat`'s second field).
    pub delay_ns: u64,
}

/// Every thread of one process's run delay at a read, in order of tid.
///
/// Kept from one read to the next and filled in place, so a steady process
/// read again allocates nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunDelays {
    threads: Vec<ThreadDelay>,
}

/// How long a process's threads waited for a CPU between two reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Waited {
    /// The nanoseconds waited, every thread together: as the kernel reports
    /// them, or bounded thread by thread when that cannot be true.
    pub ns: u64,
    /// Whether the threads reported more than threads × interval, so each
    /// was counted for at most the interval.
    pub bounded: bool,
}

impl RunDelays {
    /// Forgets the threads, keeping the buffer for the next read.
    pub fn clear(&mut self) {
        self.threads.clear();
    }

    /// Forgets the threads and gives the buffer back: for a process no
    /// longer read, whose threads would otherwise stay held.
    pub fn release(&mut self) {
        self.threads.clear();
        self.threads.shrink_to_fit();
    }

    /// Adds thread `tid`, which has waited `delay_ns`.
    pub fn push(&mut self, tid: u32, delay_ns: u64) {
        self.threads.push(ThreadDelay { tid, delay_ns });
    }

    /// Puts the threads in order of tid, as [`waited_since`](Self::waited_since)
    /// needs them; the kernel lists them so already, and then this costs a
    /// pass.
    pub fn sort(&mut self) {
        if !self.threads.is_sorted_by_key(|thread| thread.tid) {
            self.threads.sort_unstable_by_key(|thread| thread.tid);
        }
    }

    /// The threads, in order of tid once [`sort`](Self::sort)ed.
    #[must_use]
    pub fn threads(&self) -> &[ThreadDelay] {
        &self.threads
    }

    /// Copies `source` into the buffer `self` already has.
    pub fn copy_from(&mut self, source: &Self) {
        self.threads.clone_from(&source.threads);
    }

    /// How long these threads waited since `earlier`, read `interval`
    /// before, both [`sort`](Self::sort)ed.
    ///
    /// A thread's wait is its run delay's growth since `earlier`. A thread
    /// not in `earlier`, or whose run delay is lower than `earlier`'s (its
    /// tid reused by a new thread), started since, and its whole run delay
    /// is its wait. A thread in `earlier` that has ended takes its wait
    /// with it. When the waits add up to more than the threads × `interval`,
    /// each thread counts for at most `interval` (see the module's notes).
    #[must_use]
    pub fn waited_since(&self, earlier: &Self, interval: Duration) -> Waited {
        let limit = u64::try_from(interval.as_nanos()).unwrap_or(u64::MAX);
        let mut before = earlier.threads.iter().peekable();
        let mut reported = 0u64;
        let mut bounded = 0u64;
        for now in &self.threads {
            while before.next_if(|then| then.tid < now.tid).is_some() {}
            let wait = match before.next_if(|then| then.tid == now.tid) {
                Some(then) if then.delay_ns <= now.delay_ns => now.delay_ns - then.delay_ns,
                _ => now.delay_ns,
            };
            reported = reported.saturating_add(wait);
            bounded = bounded.saturating_add(wait.min(limit));
        }
        let threads = u64::try_from(self.threads.len()).unwrap_or(u64::MAX);
        if reported > limit.saturating_mul(threads) {
            Waited {
                ns: bounded,
                bounded: true,
            }
        } else {
            Waited {
                ns: reported,
                bounded: false,
            }
        }
    }
}

#[cfg(test)]
#[path = "run_delay_tests.rs"]
mod tests;
