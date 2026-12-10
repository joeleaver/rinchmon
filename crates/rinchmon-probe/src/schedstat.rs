//! Time threads spent running and waiting on each CPU's run queue, from
//! `/proc/schedstat`, and from two samples, how many threads ran and how
//! many waited for a CPU on average.
//!
//! The file exists on kernels built with `CONFIG_SCHEDSTATS`, as
//! distribution kernels are. The two counters read here come from the
//! scheduler's `sched_info`, which that option pulls in, and they count
//! whether or not `kernel.sched_schedstats` is on; the line's other fields
//! need that switch, read zero while it is off, and are not used. Reading
//! the file needs no privilege.
//!
//! The kernel adds a thread's time to these counters when it leaves the CPU
//! (running) or reaches it (waiting), not as it passes, so a rate over one
//! short interval can lead or lag the moment by a time slice or so.

use std::time::Duration;

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::parse;
use crate::rate::per_second;
use crate::source::Source;

/// The oldest format whose `cpu` lines this parser reads (Linux 4.x on).
/// Versions after it changed only the `domain` lines, which are not read,
/// so later versions are read the same way.
const OLDEST_VERSION: u64 = 15;

/// One CPU's line of `/proc/schedstat`: counters since boot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuSched {
    /// The CPU's number, as in `cpu7`.
    pub cpu: u32,
    /// Nanoseconds threads have run on this CPU, added over every thread.
    pub running_ns: u64,
    /// Nanoseconds threads have spent runnable on this CPU's run queue,
    /// waiting for it, added over every thread: two threads waiting for one
    /// second add two seconds.
    pub waiting_ns: u64,
    /// Time slices run on this CPU.
    pub timeslices: u64,
}

/// What `/proc/schedstat` says at one moment: a line per online CPU, in the
/// kernel's order (ascending CPU number).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchedStat {
    /// The format's version, from the file's first line.
    pub version: u64,
    /// Each online CPU's counters.
    pub cpus: Vec<CpuSched>,
}

/// How busy the run queues were over an interval, counted in threads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RunQueueRates {
    /// Threads running on a CPU, on average: a thread that ran for the
    /// whole interval is 1.0. At most the number of CPUs.
    pub running: f32,
    /// Threads runnable but waiting for a CPU, on average: a thread that
    /// sat on a run queue for the whole interval is 1.0. It has no upper
    /// bound.
    pub waiting: f32,
}

impl SchedStat {
    /// How busy the run queues were between `earlier` and `self`, taken
    /// `interval` apart.
    ///
    /// Only CPUs in both samples count, so a CPU taken offline or brought
    /// online in between adds nothing for that interval rather than a jump.
    /// A counter that went backwards adds nothing, and with no time between
    /// the two everything is zero.
    #[must_use]
    pub fn rates_since(&self, earlier: &SchedStat, interval: Duration) -> RunQueueRates {
        let mut running = 0.0;
        let mut waiting = 0.0;
        let mut before = earlier.cpus.iter().peekable();
        for now in &self.cpus {
            while before.next_if(|then| then.cpu < now.cpu).is_some() {}
            if let Some(then) = before.next_if(|then| then.cpu == now.cpu) {
                running += per_second(now.running_ns, then.running_ns, interval);
                waiting += per_second(now.waiting_ns, then.waiting_ns, interval);
            }
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a count of threads needs no more than f32's precision"
        )]
        RunQueueRates {
            running: (running / NANOS_PER_SECOND) as f32,
            waiting: (waiting / NANOS_PER_SECOND) as f32,
        }
    }
}

const NANOS_PER_SECOND: f64 = 1e9;

/// Parses `/proc/schedstat` into `into`, reusing its list of CPUs.
///
/// Only the `version` line and the `cpu` lines are read; the `timestamp`
/// and `domain` lines are skipped.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the first line is not a
/// `version` this parser reads, a `cpu` line has fewer than nine fields or
/// a field is not a count, or the CPUs are not in ascending order.
pub fn parse_schedstat(text: &str, into: &mut SchedStat) -> Result<(), ParseError> {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let version = first
        .strip_prefix("version ")
        .ok_or_else(|| ParseError::new(1, format!("expected `version N`: {first:?}")))?;
    let version = parse::counter(Some(version), 1, "version")?;
    if version < OLDEST_VERSION {
        return Err(ParseError::new(
            1,
            format!("version {version} is older than {OLDEST_VERSION}, the oldest this reads"),
        ));
    }
    into.version = version;
    let mut count = 0;
    for (index, line) in lines.enumerate() {
        let number = index + 2;
        let mut fields = line.split_ascii_whitespace();
        let Some(cpu) = fields.next().and_then(|name| name.strip_prefix("cpu")) else {
            continue;
        };
        let cpu = parse::counter(Some(cpu), number, "cpu")?;
        let cpu = u32::try_from(cpu)
            .map_err(|_| ParseError::new(number, "the CPU number is too large"))?;
        if count > 0 && into.cpus[count - 1].cpu >= cpu {
            return Err(ParseError::new(number, format!("cpu{cpu} is out of order")));
        }
        let mut next = |name| parse::counter(fields.next(), number, name);
        for name in [
            "yld_count",
            "legacy",
            "schedule",
            "sched_goidle",
            "ttwu_count",
            "ttwu_local",
        ] {
            next(name)?;
        }
        let entry = CpuSched {
            cpu,
            running_ns: next("run time")?,
            waiting_ns: next("run delay")?,
            timeslices: next("timeslices")?,
        };
        if let Some(slot) = into.cpus.get_mut(count) {
            *slot = entry;
        } else {
            into.cpus.push(entry);
        }
        count += 1;
    }
    into.cpus.truncate(count);
    Ok(())
}

/// Reads `/proc/schedstat` again on each [`sample`](Self::sample), reusing
/// its buffers, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct SchedStatReader {
    file: ParsedFile<SchedStat>,
}

impl SchedStatReader {
    /// A reader of `source`'s `proc/schedstat`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("schedstat")),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read (a kernel built
    /// without `CONFIG_SCHEDSTATS` has none), and [`ProbeError::Parse`]
    /// when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&SchedStat, ProbeError> {
        self.file.sample(parse_schedstat)
    }
}

#[cfg(test)]
#[path = "schedstat_tests.rs"]
mod tests;
