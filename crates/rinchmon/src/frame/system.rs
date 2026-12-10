//! The system's own facts in a [`Frame`](super::Frame): the host, how long
//! it has been up, its mounted filesystems, and Load's figures.

use std::time::Duration;

use rinchmon_probe::Unavailable;
use rinchmon_probe::load_figures::LoadFigures;
use rinchmon_probe::mounts::{Mount, MountUsage};
use rinchmon_probe::sampler::Sample;

use super::{Frame, Items, Reading, set, set_str};

/// The host at one sample.
#[derive(Debug, PartialEq, Eq)]
pub struct HostNow {
    /// Its name; empty when none is set, or when it could not be read.
    pub name: String,
    /// Why its name could not be read; `None` when it could.
    pub name_why: Option<Unavailable>,
    /// Time since boot; `Err(None)` before the first sample.
    pub uptime: Result<Duration, Option<Unavailable>>,
}

impl Clone for HostNow {
    fn clone(&self) -> Self {
        let mut host = Self::default();
        host.clone_from(self);
        host
    }

    /// Copies into the string `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.name.clone_from(&source.name);
        self.name_why = source.name_why;
        self.uptime = source.uptime;
    }
}

impl Default for HostNow {
    fn default() -> Self {
        Self {
            name: String::new(),
            name_why: None,
            uptime: Err(None),
        }
    }
}

/// A mounted filesystem at one sample. Its head's key is the mount point,
/// its label the source, and its extra the filesystem type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MountValues {
    /// How full it is; `Err(None)` when it was not read.
    pub usage: Result<MountUsage, Option<Unavailable>>,
}

impl Default for MountValues {
    fn default() -> Self {
        Self { usage: Err(None) }
    }
}

/// The host's name and uptime.
pub(super) fn host(into: &mut HostNow, sample: &Sample<'_>) {
    match sample.hostname {
        Ok(name) => {
            set_str(&mut into.name, name.unwrap_or(""));
            into.name_why = None;
        }
        Err(why) => {
            into.name.clear();
            into.name_why = Some(why);
        }
    }
    into.uptime = sample.uptime.map(|uptime| uptime.since_boot).map_err(Some);
}

/// The mounted filesystems, one per device, sorted by mount point.
pub(super) fn mounts(into: &mut Items<MountValues>, sample: &Sample<'_>) {
    into.fill(sample.mounts.map(<[Mount]>::iter), |mount: &Mount, item| {
        item.values = MountValues {
            usage: mount.usage.map_err(Some),
        };
        let mut changed = set_str(&mut item.head.key, &mount.mount_point);
        changed |= set_str(&mut item.head.label, &mount.source);
        changed |= set_str(&mut item.head.extra, &mount.fs_type);
        changed | set(&mut item.head.unknown, None)
    });
}

/// Load's figures at one sample, each on its own, so one that cannot be
/// read leaves the others.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoadNow {
    /// Threads using a CPU: the busy share times the CPUs online.
    pub using: Reading,
    /// Threads waiting for a CPU, on average since the sample before.
    pub waiting: Reading,
    /// Threads blocked on I/O at this sample: a snapshot, not an average.
    pub io: Reading,
    /// The CPUs online: the threads the machine can run at once.
    pub capacity: Result<u32, Option<Unavailable>>,
    /// All of them together, and so the total and the verdict; the first
    /// reason one is missing when any is.
    pub figures: Result<LoadFigures, Option<Unavailable>>,
}

impl Frame {
    /// Whether this kernel counts threads waiting for a CPU: `false` only
    /// when the probe says it never will, not when one reading failed.
    #[must_use]
    pub fn has_waiting(&self) -> bool {
        !matches!(self.waiting, Err(Some(why)) if why.is_permanent())
    }

    /// Load's figures at this sample. Where the kernel does not count
    /// threads waiting, the figures leave waiting out.
    #[must_use]
    pub fn load(&self) -> LoadNow {
        let cpu = self.cpu.as_ref().map_err(|why| Some(*why));
        let busy = cpu.and_then(|cpu| cpu.busy.ok_or(None));
        let blocked = cpu.map(|cpu| cpu.blocked);
        let capacity = self.online;
        let using = busy.and_then(|busy| capacity.map(|cpus| busy / 100.0 * f64::from(cpus)));
        let figures = busy.and_then(|busy| {
            let capacity = capacity?;
            let waiting = match self.waiting {
                Ok(waiting) => Some(waiting),
                Err(Some(why)) if why.is_permanent() => None,
                Err(why) => return Err(why),
            };
            let blocked = blocked?;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a share and a thread count; f32 holds them to well past the digit shown"
            )]
            Ok(LoadFigures::new(
                (busy / 100.0) as f32,
                capacity,
                waiting.map(|waiting| waiting as f32),
                blocked,
            ))
        });
        LoadNow {
            using,
            waiting: self.waiting,
            io: blocked.map(count),
            capacity,
            figures,
        }
    }
}

/// A count of threads as a value to draw or write.
#[expect(
    clippy::cast_precision_loss,
    reason = "thread counts are far below f64's 2^53 exact range"
)]
fn count(threads: u64) -> f64 {
    threads as f64
}

/// The online CPUs.
pub(super) fn online(sample: &Sample<'_>) -> Result<u32, Option<Unavailable>> {
    sample.online_cpus.map_err(Some)
}

/// Threads waiting for a CPU; `Err(None)` on the first sample, which has
/// no rate yet.
pub(super) fn waiting(sample: &Sample<'_>) -> Reading {
    match sample.waiting {
        Ok(Some(waiting)) => Ok(f64::from(waiting)),
        Ok(None) => Err(None),
        Err(why) => Err(Some(why)),
    }
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
