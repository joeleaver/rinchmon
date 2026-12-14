//! A process's CPU, as threads' worth: how much it ran, and how long its
//! threads waited for a CPU and for I/O.

use std::time::{Duration, Instant};

use super::run_delay::RunDelays;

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
    /// that interval reads low. Waits the kernel over-counts are bounded
    /// thread by thread when they add up to more than the threads can have
    /// waited ([`run_delay`](super::run_delay), which says what that
    /// check can miss).
    pub waiting: Option<f32>,
    /// Blocked on block I/O, over the same interval as
    /// [`waiting`](Self::waiting). `None` unless the kernel's delay
    /// accounting is on (`kernel.task_delayacct`, off by default; turning
    /// it on needs root).
    pub io: Option<f32>,
}

/// What the rates are taken against.
#[derive(Debug, Clone, Default)]
pub(super) struct Counters {
    /// CPU ticks at the last sample.
    pub(super) cpu: Option<(Instant, u64)>,
    /// When the threads' waits were last read, and their I/O ticks then,
    /// summed, when delay accounting is on.
    pub(super) waits: Option<(Instant, Option<u64>)>,
    /// Each thread's run delay at that read: what the next is taken
    /// against, thread by thread, so what the kernel can over-count is
    /// bounded ([`RunDelays::waited_since`]).
    pub(super) run_delays: RunDelays,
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

    /// Takes the threads' run delays and summed I/O ticks read `at` against
    /// the last read's. The run delays are kept, copied into the buffer the
    /// last read left, so a process read again allocates nothing unless it
    /// has more threads than ever.
    pub(super) fn advance_waits(
        &mut self,
        counters: &mut Counters,
        run_delays: &RunDelays,
        io_ticks: Option<u64>,
        at: Instant,
        ticks_per_second: u64,
    ) {
        if let Some((then, earlier_io)) = counters.waits {
            let interval = at - then;
            let waited = run_delays.waited_since(&counters.run_delays, interval);
            self.waiting = Some(threads(Duration::from_nanos(waited.ns), interval));
            self.io = io_ticks
                .zip(earlier_io)
                .map(|(now, then)| ticks_rate(now, then, interval, ticks_per_second));
        }
        counters.waits = Some((at, io_ticks));
        counters.run_delays.copy_from(run_delays);
    }

    /// Forgets the waits: they could not be read, or were not asked for, so
    /// the next read has nothing to be taken against. The threads' run
    /// delays are let go, not kept: a process off screen holds nothing for
    /// its threads.
    pub(super) fn forget_waits(&mut self, counters: &mut Counters) {
        self.waiting = None;
        self.io = None;
        counters.waits = None;
        counters.run_delays.release();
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

    /// The run delays of one thread, `tid` 7, at `delay_ns`.
    fn one_thread(delay_ns: u64) -> RunDelays {
        let mut delays = RunDelays::default();
        delays.push(7, delay_ns);
        delays
    }

    #[test]
    fn waits_are_taken_between_reads_and_forgotten_on_failure() {
        let mut load = ProcessLoad::default();
        let mut counters = Counters::default();
        let start = Instant::now();
        load.advance_waits(&mut counters, &one_thread(0), None, start, 100);
        assert_eq!((load.waiting, load.io), (None, None));
        let later = start + Duration::from_secs(5);
        load.advance_waits(&mut counters, &one_thread(2_500_000_000), None, later, 100);
        assert_eq!((load.waiting, load.io), (Some(0.5), None));
        load.forget_waits(&mut counters);
        assert_eq!(load.waiting, None);
        assert_eq!(counters.run_delays.threads(), &[]);
        load.advance_waits(&mut counters, &one_thread(0), Some(10), later, 100);
        let last = later + Duration::from_secs(1);
        load.advance_waits(&mut counters, &one_thread(0), Some(60), last, 100);
        assert_eq!((load.waiting, load.io), (Some(0.0), Some(0.5)));
    }

    #[test]
    fn a_sleepers_stale_run_delay_is_bounded_by_the_interval() {
        // The kernel's over-count (see `run_delay`): one thread of a
        // one-thread process reports a day's sleep as run delay in a
        // second. It cannot have waited more than the second.
        let mut load = ProcessLoad::default();
        let mut counters = Counters::default();
        let start = Instant::now();
        load.advance_waits(&mut counters, &one_thread(1_000), None, start, 100);
        let day_ns = 86_400 * 1_000_000_000;
        let later = start + Duration::from_secs(1);
        load.advance_waits(&mut counters, &one_thread(day_ns), None, later, 100);
        assert_eq!(load.waiting, Some(1.0));
    }

    #[test]
    fn counters_that_went_back_and_empty_intervals_read_zero() {
        assert!(ticks_rate(5, 10, Duration::from_secs(1), 100).abs() < f32::EPSILON);
        assert!(threads(Duration::from_secs(1), Duration::ZERO).abs() < f32::EPSILON);
    }
}
