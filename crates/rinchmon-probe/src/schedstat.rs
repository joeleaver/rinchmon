//! Time threads spent running and waiting on each CPU's run queue, from
//! `/proc/schedstat`, and from two samples, how many threads waited for a
//! CPU on average.
//!
//! The file exists on kernels built with `CONFIG_SCHEDSTATS`, as
//! distribution kernels are. The two counters read here come from the
//! scheduler's `sched_info`, which that option pulls in, and they count
//! whether or not `kernel.sched_schedstats` is on; the line's other fields
//! need that switch, read zero while it is off, and are not used. Reading
//! the file needs no privilege.

use std::time::Duration;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::file::ParsedFile;
use crate::parse;
use crate::rate::per_second;
use crate::source::Source;

/// The format versions whose `cpu` lines this parser knows: the field
/// order is documented for each (`Documentation/scheduler/sched-stats.rst`),
/// and is the same in all three. Versions 16 and 17 changed only the
/// `domain` lines, which are not read. Any other version is refused rather
/// than guessed at.
const KNOWN_VERSIONS: std::ops::RangeInclusive<u64> = 15..=17;

/// The line the format's version is on: a file whose first line is not a
/// known version is in a format this does not know.
const VERSION_LINE: usize = 1;

/// Why `/proc/schedstat` gave no reading, as [`Unavailable`] says it.
///
/// [`Unavailable::NotProvided`] when this kernel never will: it has no such
/// file (it was built without `CONFIG_SCHEDSTATS`), or writes a version
/// this does not know. Anything else, an unreadable file or a malformed
/// `cpu` line, may pass, and is the failure itself.
#[must_use]
pub fn unavailable(error: &ProbeError) -> Unavailable {
    match error {
        ProbeError::Read { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            Unavailable::NotProvided
        }
        ProbeError::Parse { source, .. } if source.line == VERSION_LINE => Unavailable::NotProvided,
        _ => Unavailable::from(error),
    }
}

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
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SchedStat {
    /// The format's version, from the file's first line: one of those
    /// whose fields are known, or the file is refused.
    pub version: u64,
    /// Each online CPU's counters.
    pub cpus: Vec<CpuSched>,
}

// By hand rather than derived, for `clone_from`: a derived one replaces the
// Vec instead of reusing it. A new field must be copied in both.
impl Clone for SchedStat {
    fn clone(&self) -> Self {
        Self {
            version: self.version,
            cpus: self.cpus.clone(),
        }
    }

    /// Copies into the buffer `self` already has: a steady sample keeps
    /// the one before without allocating.
    fn clone_from(&mut self, source: &Self) {
        self.version = source.version;
        self.cpus.clone_from(&source.cpus);
    }
}

impl SchedStat {
    /// Threads runnable but waiting for a CPU, on average, between `earlier`
    /// and `self`, taken `interval` apart: a thread that sat on a run queue
    /// for the whole interval is 1.0, and there is no upper bound.
    ///
    /// The kernel adds a thread's wait when it reaches a CPU, not while it
    /// waits, so one interval can show a wait that began in the one before;
    /// over a few intervals the figure is exact.
    ///
    /// Only CPUs in both samples count, so a CPU taken offline or brought
    /// online in between adds nothing for that interval rather than a jump.
    /// A counter that went backwards adds nothing, and with no time between
    /// the two the figure is zero.
    #[must_use]
    pub fn waiting_since(&self, earlier: &SchedStat, interval: Duration) -> f32 {
        let mut waiting = 0.0;
        let mut before = earlier.cpus.iter().peekable();
        for now in &self.cpus {
            while before.next_if(|then| then.cpu < now.cpu).is_some() {}
            if let Some(then) = before.next_if(|then| then.cpu == now.cpu) {
                waiting += per_second(now.waiting_ns, then.waiting_ns, interval);
            }
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a count of threads needs no more than f32's precision"
        )]
        let threads = (waiting / NANOS_PER_SECOND) as f32;
        threads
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
/// `version` this parser knows, a `cpu` line has fewer than nine fields or
/// a field is not a count, or the CPUs are not in ascending order.
pub fn parse_schedstat(text: &str, into: &mut SchedStat) -> Result<(), ParseError> {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let version = first
        .strip_prefix("version ")
        .ok_or_else(|| ParseError::new(VERSION_LINE, format!("expected `version N`: {first:?}")))?;
    let version = parse::counter(Some(version), VERSION_LINE, "version")?;
    if !KNOWN_VERSIONS.contains(&version) {
        return Err(ParseError::new(
            VERSION_LINE,
            format!("version {version} is not one whose fields this knows (15 to 17)"),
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
    /// Whether [`sample_item`](Self::sample_item) found that this kernel
    /// does not provide the file: it is not read again.
    not_provided: bool,
}

impl SchedStatReader {
    /// A reader of `source`'s `proc/schedstat`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("schedstat")),
            not_provided: false,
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

    /// Reads and parses the file now, for a sampler: the failure is an
    /// [`Unavailable`], as [`unavailable`] says it, and building it
    /// allocates nothing. Once the kernel is found not to provide the file
    /// ([`Unavailable::NotProvided`]), it is not read again: it will not
    /// appear while the system runs.
    ///
    /// # Errors
    ///
    /// [`Unavailable::NotProvided`] when this kernel has no such file or
    /// writes a version this does not know; otherwise why it could not be
    /// read, or the line it is malformed at.
    pub fn sample_item(&mut self) -> Result<&SchedStat, Unavailable> {
        if self.not_provided {
            return Err(Unavailable::NotProvided);
        }
        let read = self
            .file
            .sample_item(parse_schedstat)
            .map_err(|why| match why {
                Unavailable::Unreadable(std::io::ErrorKind::NotFound)
                | Unavailable::Malformed { line: VERSION_LINE } => Unavailable::NotProvided,
                other => other,
            });
        self.not_provided = read.as_ref().err() == Some(&Unavailable::NotProvided);
        read
    }
}

#[cfg(test)]
#[path = "schedstat_tests.rs"]
mod tests;
