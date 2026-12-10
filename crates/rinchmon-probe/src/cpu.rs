//! CPU time from `/proc/stat`: the whole machine, each online core, and the
//! kernel's scheduling counters.

use std::path::PathBuf;

use crate::error::{ParseError, ProbeError};
use crate::source::Source;

/// Time a CPU (or all of them together) has spent in each state since boot,
/// in clock ticks (`USER_HZ`, almost always 100 a second).
///
/// The kernel counts guest time inside `user` and `nice` as well, so the
/// guest fields are not kept: adding them would count it twice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// Running user code at normal priority.
    pub user: u64,
    /// Running user code at lowered priority (positive nice).
    pub nice: u64,
    /// Running kernel code.
    pub system: u64,
    /// Doing nothing.
    pub idle: u64,
    /// Idle with disk I/O outstanding.
    pub iowait: u64,
    /// Serving hardware interrupts.
    pub irq: u64,
    /// Serving software interrupts.
    pub softirq: u64,
    /// Taken by the hypervisor for other guests.
    pub steal: u64,
}

impl CpuTimes {
    /// Ticks spent doing work: everything but `idle` and `iowait`.
    #[must_use]
    pub fn busy(&self) -> u64 {
        self.user + self.nice + self.system + self.irq + self.softirq + self.steal
    }

    /// Every tick counted, busy or not.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.busy() + self.idle + self.iowait
    }

    /// How the time between `earlier` and `self` was spent.
    ///
    /// A counter that went backwards (a core taken offline and brought back
    /// restarts its counts) is read as no time spent, so a reading is never
    /// negative; with no time between the two, everything is zero.
    #[must_use]
    pub fn usage_since(&self, earlier: &CpuTimes) -> CpuUsage {
        let user = self.user.saturating_sub(earlier.user);
        let nice = self.nice.saturating_sub(earlier.nice);
        let system = self.system.saturating_sub(earlier.system)
            + self.irq.saturating_sub(earlier.irq)
            + self.softirq.saturating_sub(earlier.softirq);
        let idle = self.idle.saturating_sub(earlier.idle);
        let iowait = self.iowait.saturating_sub(earlier.iowait);
        let steal = self.steal.saturating_sub(earlier.steal);
        let total = user + nice + system + idle + iowait + steal;
        if total == 0 {
            return CpuUsage::default();
        }
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "tick deltas are far below f64's 2^53 exact range, and a share \
                      from 0 to 1 needs no more than f32's precision"
        )]
        let share = |ticks: u64| (ticks as f64 / total as f64) as f32;
        CpuUsage {
            user: share(user),
            nice: share(nice),
            system: share(system),
            iowait: share(iowait),
            steal: share(steal),
        }
    }
}

/// The share of an interval a CPU spent in each busy state, each from 0 to 1.
/// What is left of 1 is idle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuUsage {
    /// User code at normal priority.
    pub user: f32,
    /// User code at lowered priority.
    pub nice: f32,
    /// Kernel code, hardware and software interrupts included.
    pub system: f32,
    /// Idle while waiting for disk I/O.
    pub iowait: f32,
    /// Taken by the hypervisor.
    pub steal: f32,
}

impl CpuUsage {
    /// The busy share: everything but idle and I/O wait.
    #[must_use]
    pub fn busy(&self) -> f32 {
        self.user + self.nice + self.system + self.steal
    }
}

/// One online core's times.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreTimes {
    /// The kernel's number for the core (`cpuN`). Offline cores are absent
    /// from `/proc/stat`, so these need not run 0, 1, 2, … without gaps.
    pub id: u32,
    /// Its times.
    pub times: CpuTimes,
}

/// What `/proc/stat` says at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KernelStat {
    /// All CPUs together.
    pub total: CpuTimes,
    /// Each online core, in the order the kernel lists them.
    pub cores: Vec<CoreTimes>,
    /// Context switches since boot.
    pub context_switches: u64,
    /// Processes and threads created since boot.
    pub forks: u64,
    /// Threads runnable now.
    pub procs_running: u64,
    /// Threads blocked on I/O now.
    pub procs_blocked: u64,
}

/// Parses `/proc/stat` into `into`, reusing its core list.
///
/// Lines the probe does not use (`intr`, `softirq`, `btime`, …) are skipped.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the aggregate `cpu` line is absent
/// or a `cpu` line or a counter the probe uses is malformed.
pub fn parse_stat(text: &str, into: &mut KernelStat) -> Result<(), ParseError> {
    into.cores.clear();
    let mut saw_total = false;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let Some(key) = fields.next() else { continue };
        if key == "cpu" {
            into.total = parse_times(fields, number)?;
            saw_total = true;
        } else if let Some(id) = key.strip_prefix("cpu") {
            let id = id
                .parse()
                .map_err(|_| ParseError::new(number, format!("bad core name {key:?}")))?;
            let times = parse_times(fields, number)?;
            into.cores.push(CoreTimes { id, times });
        } else {
            let slot = match key {
                "ctxt" => &mut into.context_switches,
                "processes" => &mut into.forks,
                "procs_running" => &mut into.procs_running,
                "procs_blocked" => &mut into.procs_blocked,
                _ => continue,
            };
            *slot = parse_counter(fields.next(), number, key)?;
        }
    }
    if saw_total {
        Ok(())
    } else {
        Err(ParseError::new(1, "no aggregate `cpu` line"))
    }
}

fn parse_times<'a>(
    mut fields: impl Iterator<Item = &'a str>,
    line: usize,
) -> Result<CpuTimes, ParseError> {
    let mut next = |name| parse_counter(fields.next(), line, name);
    Ok(CpuTimes {
        user: next("user")?,
        nice: next("nice")?,
        system: next("system")?,
        idle: next("idle")?,
        iowait: next("iowait")?,
        irq: next("irq")?,
        softirq: next("softirq")?,
        steal: next("steal")?,
    })
}

fn parse_counter(field: Option<&str>, line: usize, name: &str) -> Result<u64, ParseError> {
    let field = field.ok_or_else(|| ParseError::new(line, format!("`{name}` is missing")))?;
    field
        .parse()
        .map_err(|_| ParseError::new(line, format!("`{name}` is not a count: {field:?}")))
}

/// Reads `/proc/stat` again on each [`sample`](Self::sample), reusing its
/// buffers, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct StatReader {
    path: PathBuf,
    buf: String,
    stat: KernelStat,
}

impl StatReader {
    /// A reader of `source`'s `proc/stat`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            path: source.proc_path("stat"),
            buf: String::new(),
            stat: KernelStat::default(),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&KernelStat, ProbeError> {
        Source::read_into(&self.path, &mut self.buf)?;
        parse_stat(&self.buf, &mut self.stat).map_err(|source| ProbeError::Parse {
            path: self.path.clone(),
            source,
        })?;
        Ok(&self.stat)
    }
}

#[cfg(test)]
#[path = "cpu_tests.rs"]
mod tests;
