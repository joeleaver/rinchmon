//! The Load panel's figures, counted in threads, the units of the load
//! average: how many threads were using a CPU, ready to run beyond the CPUs,
//! and blocked in uninterruptible sleep, against the CPUs online.
//!
//! This is arithmetic only. The inputs come from other readers: the busy
//! share from [`cpu::CpuUsage::busy`](crate::cpu::CpuUsage::busy), the CPUs
//! online from [`cpu_online`](crate::cpu_online), and the runnable and
//! blocked threads from
//! [`KernelStat::procs_running`](crate::cpu::KernelStat::procs_running) and
//! [`KernelStat::procs_blocked`](crate::cpu::KernelStat::procs_blocked).
//!
//! # Why waiting is a count at the sample
//!
//! The run-queue wait the kernel totals in `/proc/schedstat` would give an
//! average over the interval, but it cannot be trusted. With EEVDF's
//! delayed dequeue (Linux 6.12 and later, v7.0 included), a sleeping thread
//! the load balancer migrates is given a fresh `last_queued` stamp that
//! nothing clears, so when it next wakes, its whole sleep is added as run
//! delay: a thread asleep since boot adds the uptime in one interval (one
//! sample read 143,166 threads waiting on a 32-thread machine). Wei Yang's
//! patch ("sched/stats: Fix `run_delay` over-count", LKML, September 2026)
//! stops `sched_info_enqueue()` re-arming the stamp for such a thread; it
//! is not merged as of v7.0. `procs_running` is the kernel's count of
//! threads on the run queues at the moment it is read, which no stale stamp
//! touches.

/// The threads wanting the machine at one sample, against its capacity.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoadFigures {
    /// Threads running, on average since the sample before: the busy share
    /// of the CPUs online times their number. At most `capacity`.
    pub using: f32,
    /// Threads ready to run beyond the CPUs available, at the moment of the
    /// sample ([`ready_beyond`]). Not an average over the interval.
    pub waiting: f32,
    /// Threads blocked in uninterruptible sleep, usually waiting for I/O.
    /// This is a count at the moment of the sample, not an average over the
    /// interval: the kernel keeps no running total of it that can be read
    /// without privilege.
    pub io: f32,
    /// The CPUs online.
    pub capacity: u32,
}

/// Threads ready to run beyond the CPUs available: `runnable`, the threads
/// on the run queues at the moment of the sample, running ones included
/// (`procs_running`), less the `capacity` CPUs online, each of which runs
/// one thread at a time; none when there are fewer.
///
/// This is a lower bound on the threads queued at that moment: a thread
/// queued behind a busy CPU while another CPU idles (an unbalanced
/// scheduler) is not counted, as the kernel gives no per-CPU queue length
/// without privilege. The thread reading the file is itself one of
/// `runnable`.
#[must_use]
pub fn ready_beyond(runnable: u64, capacity: u32) -> u64 {
    runnable.saturating_sub(u64::from(capacity))
}

/// What the Load panel's verdict says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// More threads were using or ready for a CPU than there are CPUs: by
    /// this many threads.
    OverCapacity(f32),
    /// CPUs were left over: this many, the capacity less the threads using
    /// one.
    Free(f32),
}

impl LoadFigures {
    /// The figures from their sources: `busy`, the share of CPU time spent
    /// busy (0 to 1, clamped to that, and read as 0 when it is NaN);
    /// `capacity`, the CPUs online; `runnable`, threads on the run queues at
    /// the sample (`procs_running`); `blocked`, threads in uninterruptible
    /// sleep at the sample (`procs_blocked`).
    #[must_use]
    pub fn new(busy: f32, capacity: u32, runnable: u64, blocked: u64) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "CPU and thread counts are far below f32's 2^24 exact range"
        )]
        Self {
            using: if busy.is_nan() {
                0.0
            } else {
                busy.clamp(0.0, 1.0) * capacity as f32
            },
            waiting: ready_beyond(runnable, capacity) as f32,
            io: blocked as f32,
            capacity,
        }
    }

    /// Every thread wanting the machine: using, ready and blocked together,
    /// which is what the load average smooths.
    #[must_use]
    pub fn total(&self) -> f32 {
        self.using + self.waiting + self.io
    }

    /// Over capacity when the threads using and ready for a CPU are more
    /// than the CPUs online, by how many; otherwise the CPUs left over.
    /// Blocked threads hold no CPU, so they are not counted against it.
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a CPU count is far below f32's 2^24 exact range"
        )]
        let capacity = self.capacity as f32;
        let wanting = self.using + self.waiting;
        if wanting > capacity {
            Verdict::OverCapacity(wanting - capacity)
        } else {
            Verdict::Free(capacity - self.using)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn using_is_the_busy_share_of_the_cpus() {
        let figures = LoadFigures::new(0.5, 32, 0, 0);
        assert!(close(figures.using, 16.0));
        let two = LoadFigures::new(0.75, 2, 0, 0);
        assert!(close(two.using, 1.5));
    }

    #[test]
    fn waiting_is_the_runnable_threads_beyond_the_cpus() {
        // 40 threads on the run queues of 32 CPUs: 8 ready with no CPU.
        assert_eq!(ready_beyond(40, 32), 8);
        assert!(close(LoadFigures::new(1.0, 32, 40, 0).waiting, 8.0));
        // Fewer runnable than CPUs: none waits for want of a CPU.
        assert_eq!(ready_beyond(5, 32), 0);
        assert_eq!(ready_beyond(32, 32), 0);
        assert_eq!(ready_beyond(0, 0), 0);
    }

    #[test]
    fn a_sleepers_stale_run_delay_cannot_reach_the_figure() {
        // The sample that read 143,166 threads waiting on a 32-thread
        // machine: its `/proc/stat` counts what is on the run queues, a
        // handful, whatever any thread's run delay says.
        let figures = LoadFigures::new(0.14, 32, 5, 0);
        assert!(close(figures.waiting, 0.0));
        assert!(figures.total() < 32.0);
    }

    #[test]
    fn the_figures_add_up() {
        let figures = LoadFigures::new(1.0, 32, 35, 2);
        assert!(close(figures.total(), 37.0));
    }

    #[test]
    fn more_threads_than_cpus_is_over_capacity() {
        let Verdict::OverCapacity(over) = LoadFigures::new(1.0, 32, 35, 0).verdict() else {
            panic!("expected over capacity");
        };
        assert!(close(over, 3.0));
        let Verdict::OverCapacity(over) = LoadFigures::new(1.0, 2, 3, 0).verdict() else {
            panic!("expected over capacity");
        };
        assert!(close(over, 1.0));
    }

    #[test]
    fn blocked_threads_do_not_count_against_the_cpus() {
        let figures = LoadFigures::new(0.5, 4, 2, 10);
        assert!(close(figures.total(), 12.0));
        assert_eq!(figures.verdict(), Verdict::Free(2.0));
    }

    #[test]
    fn exactly_at_capacity_is_not_over() {
        assert_eq!(LoadFigures::new(1.0, 2, 2, 0).verdict(), Verdict::Free(0.0));
    }

    #[test]
    fn inputs_out_of_range_are_clamped() {
        let figures = LoadFigures::new(1.2, 4, 0, 0);
        assert!(close(figures.using, 4.0));
        assert!(close(LoadFigures::new(-0.5, 4, 0, 0).using, 0.0));
    }

    #[test]
    fn nan_inputs_read_as_zero() {
        let figures = LoadFigures::new(f32::NAN, 4, 0, 0);
        assert!(close(figures.using, 0.0));
        assert_eq!(figures.verdict(), Verdict::Free(4.0));
    }
}
