//! The Load panel's figures, counted in threads, the units of the load
//! average: how many threads were using a CPU, waiting for one, and blocked
//! in uninterruptible sleep, against the CPUs online.
//!
//! This is arithmetic only. The inputs come from other readers: the busy
//! share from [`cpu::CpuUsage::busy`](crate::cpu::CpuUsage::busy), the CPUs
//! online from [`cpu_online`](crate::cpu_online), the run-queue wait from
//! [`SchedStat::waiting_since`](crate::schedstat::SchedStat::waiting_since),
//! and the blocked threads from
//! [`KernelStat::procs_blocked`](crate::cpu::KernelStat::procs_blocked).

/// The threads wanting the machine over one interval, against its capacity.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoadFigures {
    /// Threads running, on average: the busy share of the CPUs online times
    /// their number. At most `capacity`.
    pub using: f32,
    /// Threads runnable but waiting for a CPU, on average. It can be above
    /// zero with CPUs idle, when the scheduler is unbalanced. `None` when
    /// this kernel does not provide it: the total and the verdict then
    /// leave it out, rather than count it as none.
    pub waiting: Option<f32>,
    /// Threads blocked in uninterruptible sleep, usually waiting for I/O.
    /// This is a count at the moment of the sample, not an average over the
    /// interval: the kernel keeps no running total of it that can be read
    /// without privilege.
    pub io: f32,
    /// The CPUs online.
    pub capacity: u32,
}

/// What the Load panel's verdict says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// More threads were using or waiting for a CPU than there are CPUs:
    /// by this many threads.
    OverCapacity(f32),
    /// CPUs were left over: this many, the capacity less the threads using
    /// one.
    Free(f32),
}

impl LoadFigures {
    /// The figures from their sources: `busy`, the share of CPU time spent
    /// busy (0 to 1, clamped to that, and
    /// read as 0 when it is NaN); `capacity`, the CPUs online;
    /// `waiting`, threads waiting for a CPU on average, or `None` where the
    /// kernel does not provide it; `blocked`, threads in uninterruptible
    /// sleep at the sample.
    #[must_use]
    pub fn new(busy: f32, capacity: u32, waiting: Option<f32>, blocked: u64) -> Self {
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
            waiting: waiting.map(|waiting| waiting.max(0.0)),
            io: blocked as f32,
            capacity,
        }
    }

    /// Every thread wanting the machine: using, waiting and blocked
    /// together, which is what the load average smooths; without waiting
    /// when the kernel does not provide it.
    #[must_use]
    pub fn total(&self) -> f32 {
        self.using + self.waiting.unwrap_or(0.0) + self.io
    }

    /// Over capacity when the threads using and waiting for a CPU are more
    /// than the CPUs online, by how many; otherwise the CPUs left over.
    /// Blocked threads hold no CPU, so they are not counted against it.
    /// Without waiting, using alone is weighed against the CPUs.
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a CPU count is far below f32's 2^24 exact range"
        )]
        let capacity = self.capacity as f32;
        let wanting = self.using + self.waiting.unwrap_or(0.0);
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
        let figures = LoadFigures::new(0.5, 32, Some(0.0), 0);
        assert!(close(figures.using, 16.0));
        let two = LoadFigures::new(0.75, 2, Some(0.0), 0);
        assert!(close(two.using, 1.5));
    }

    #[test]
    fn the_figures_add_up() {
        let figures = LoadFigures::new(1.0, 32, Some(3.3), 2);
        assert!(close(figures.total(), 37.3));
    }

    #[test]
    fn more_threads_than_cpus_is_over_capacity() {
        // The mockup's case: 32 CPUs all busy, 3.3 threads queued.
        let Verdict::OverCapacity(over) = LoadFigures::new(1.0, 32, Some(3.3), 0).verdict() else {
            panic!("expected over capacity");
        };
        assert!(close(over, 3.3));
        let Verdict::OverCapacity(over) = LoadFigures::new(1.0, 2, Some(0.5), 0).verdict() else {
            panic!("expected over capacity");
        };
        assert!(close(over, 0.5));
    }

    #[test]
    fn blocked_threads_do_not_count_against_the_cpus() {
        let figures = LoadFigures::new(0.5, 4, Some(0.0), 10);
        assert!(close(figures.total(), 12.0));
        assert_eq!(figures.verdict(), Verdict::Free(2.0));
    }

    #[test]
    fn waiting_with_idle_cpus_is_free_capacity() {
        // An unbalanced scheduler: half the CPUs idle, yet threads queued.
        let figures = LoadFigures::new(0.5, 32, Some(1.7), 0);
        assert!(close(figures.waiting.unwrap(), 1.7));
        let Verdict::Free(free) = figures.verdict() else {
            panic!("expected free capacity");
        };
        assert!(close(free, 16.0));
    }

    #[test]
    fn exactly_at_capacity_is_not_over() {
        assert_eq!(
            LoadFigures::new(1.0, 2, Some(0.0), 0).verdict(),
            Verdict::Free(0.0)
        );
        // Using and waiting together exactly fill the CPUs.
        let Verdict::Free(free) = LoadFigures::new(0.5, 2, Some(1.0), 0).verdict() else {
            panic!("expected free capacity");
        };
        assert!(close(free, 1.0));
    }

    #[test]
    fn inputs_out_of_range_are_clamped() {
        let figures = LoadFigures::new(1.2, 4, Some(-0.1), 0);
        assert!(close(figures.using, 4.0));
        assert!(close(figures.waiting.unwrap(), 0.0));
        assert!(close(LoadFigures::new(-0.5, 4, Some(0.0), 0).using, 0.0));
    }

    #[test]
    fn nan_inputs_read_as_zero() {
        let figures = LoadFigures::new(f32::NAN, 4, Some(f32::NAN), 0);
        assert!(close(figures.using, 0.0));
        assert!(close(figures.waiting.unwrap(), 0.0));
        assert_eq!(figures.verdict(), Verdict::Free(4.0));
    }

    #[test]
    fn without_waiting_using_alone_is_weighed() {
        // A kernel without schedstats: the figures leave waiting out.
        let figures = LoadFigures::new(0.75, 4, None, 2);
        assert_eq!(figures.waiting, None);
        assert!(close(figures.total(), 5.0));
        assert_eq!(figures.verdict(), Verdict::Free(1.0));
        assert_eq!(
            LoadFigures::new(1.0, 4, None, 0).verdict(),
            Verdict::Free(0.0),
            "using alone cannot be over"
        );
    }
}
