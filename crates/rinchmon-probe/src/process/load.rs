//! A process's CPU, as threads' worth: how much it ran, and how long its
//! threads waited for a CPU and for I/O.

use std::time::{Duration, Instant};

/// A process's CPU over the last interval, each as an average number of
/// threads: 1.0 is one thread's worth for the whole interval, so a figure
/// can exceed 1 for a process with many threads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProcessLoad {
    /// Running, its own code and the kernel's on its behalf, over the
    /// interval since the sample before. `None` on the first sample a
    /// process is seen in.
    pub using: Option<f32>,
    /// Runnable but waiting for a CPU (the run-queue delay), over the
    /// interval between the last two reads of its threads
    /// ([`Reads::waiting_of`](super::Reads::waiting_of)). `None` until two reads.
    /// A thread that ends between the reads takes its waiting with it, so
    /// that interval reads low.
    pub waiting: Option<f32>,
    /// Blocked on block I/O, over the same interval as
    /// [`waiting`](Self::waiting). `None` unless the kernel's delay
    /// accounting is on (`kernel.task_delayacct`, off by default; turning
    /// it on needs root).
    pub io: Option<f32>,
}

/// What the rates are taken against.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Counters {
    /// CPU ticks at the last sample.
    pub(super) cpu: Option<(Instant, u64)>,
    /// The threads' summed waits at their last read.
    pub(super) waits: Option<(Instant, Waits)>,
}

/// A process's threads' waits, summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Waits {
    /// Nanoseconds runnable but waiting for a CPU.
    pub(super) cpu_ns: u64,
    /// Clock ticks blocked on block I/O, when delay accounting is on.
    pub(super) io_ticks: Option<u64>,
}

impl ProcessLoad {
    /// Takes the CPU ticks read `at` against the last sample's.
    pub(super) fn advance_cpu(
        &mut self,
        counters: &mut Counters,
        ticks: u64,
        at: Instant,
        ticks_per_second: u64,
    ) {
        self.using = counters
            .cpu
            .map(|(then, earlier)| ticks_rate(ticks, earlier, at - then, ticks_per_second));
        counters.cpu = Some((at, ticks));
    }

    /// Takes the waits read `at` against the last read's.
    pub(super) fn advance_waits(
        &mut self,
        counters: &mut Counters,
        waits: Waits,
        at: Instant,
        ticks_per_second: u64,
    ) {
        if let Some((then, earlier)) = counters.waits {
            let interval = at - then;
            self.waiting = Some(threads(
                Duration::from_nanos(waits.cpu_ns.saturating_sub(earlier.cpu_ns)),
                interval,
            ));
            self.io = waits
                .io_ticks
                .zip(earlier.io_ticks)
                .map(|(now, then)| ticks_rate(now, then, interval, ticks_per_second));
        }
        counters.waits = Some((at, waits));
    }

    /// Forgets the waits: they could not be read, or were not asked for, so
    /// the next read has nothing to be taken against.
    pub(super) fn forget_waits(&mut self, counters: &mut Counters) {
        self.waiting = None;
        self.io = None;
        counters.waits = None;
    }
}

/// Clock ticks counted between two readings, as threads' worth of
/// `interval`.
fn ticks_rate(now: u64, earlier: u64, interval: Duration, ticks_per_second: u64) -> f32 {
    let ticks = now.saturating_sub(earlier);
    let per_second = ticks_per_second.max(1);
    let busy = Duration::from_secs(ticks / per_second)
        + Duration::from_nanos((ticks % per_second) * 1_000_000_000 / per_second);
    threads(busy, interval)
}

/// `busy` as threads' worth of `interval`; 0 with no interval.
fn threads(busy: Duration, interval: Duration) -> f32 {
    if interval.is_zero() {
        return 0.0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a number of threads needs no more than f32's precision"
    )]
    let threads = (busy.as_secs_f64() / interval.as_secs_f64()) as f32;
    threads
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn using_is_threads_worth_since_the_last_sample() {
        let mut load = ProcessLoad::default();
        let mut counters = Counters::default();
        let start = Instant::now();
        load.advance_cpu(&mut counters, 1_000, start, 100);
        assert_eq!(load.using, None);
        load.advance_cpu(&mut counters, 1_250, start + Duration::from_secs(2), 100);
        assert_eq!(load.using, Some(1.25));
    }

    #[test]
    fn waits_are_taken_between_reads_and_forgotten_on_failure() {
        let mut load = ProcessLoad::default();
        let mut counters = Counters::default();
        let start = Instant::now();
        let waits = |cpu_ns, io_ticks| Waits { cpu_ns, io_ticks };
        load.advance_waits(&mut counters, waits(0, None), start, 100);
        assert_eq!((load.waiting, load.io), (None, None));
        let later = start + Duration::from_secs(5);
        load.advance_waits(&mut counters, waits(2_500_000_000, None), later, 100);
        assert_eq!((load.waiting, load.io), (Some(0.5), None));
        load.forget_waits(&mut counters);
        assert_eq!(load.waiting, None);
        load.advance_waits(&mut counters, waits(0, Some(10)), later, 100);
        let last = later + Duration::from_secs(1);
        load.advance_waits(&mut counters, waits(0, Some(60)), last, 100);
        assert_eq!((load.waiting, load.io), (Some(0.0), Some(0.5)));
    }

    #[test]
    fn counters_that_went_back_and_empty_intervals_read_zero() {
        assert!(ticks_rate(5, 10, Duration::from_secs(1), 100).abs() < f32::EPSILON);
        assert!(threads(Duration::from_secs(1), Duration::ZERO).abs() < f32::EPSILON);
    }
}
