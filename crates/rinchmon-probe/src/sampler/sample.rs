//! What one sample holds: every collector's reading at one moment, with the
//! rates since the sample before.

use std::time::Instant;

use crate::cpu::{CoreTimes, CpuUsage, KernelStat};
use crate::disk::{Disk, DiskRates};
use crate::error::Unavailable;
use crate::gpu::{Gpu, ProcessVram};
use crate::load::{LoadAvg, Uptime};
use crate::memory::MemInfo;
use crate::mounts::Mount;
use crate::net::{Interface, NetRates};
use crate::pressure::SystemPressure;
use crate::sensors::HwmonChip;
use crate::swap::SwapDevice;
use crate::thermal::ThermalZone;
use crate::vmstat::{VmRates, VmStat};
use crate::zram::ZramDevice;

use super::processes::Processes;

/// Every collector's reading at one moment.
///
/// It borrows the collectors' own buffers, so taking one allocates nothing
/// once the system is steady; copy out what is to be kept. A collector that
/// could not take its reading is [`Unavailable`], and the others are not
/// affected. A rate is `None` when there is no earlier reading of the same
/// item to take it from: on the first sample, for an item that has just
/// appeared, and on the sample after its collector failed.
#[derive(Debug, Clone, Copy)]
pub struct Sample<'a> {
    /// When the readings were taken.
    pub taken: Instant,
    /// CPU time, from `/proc/stat`.
    pub cpu: Result<Cpu<'a>, Unavailable>,
    /// Memory, from `/proc/meminfo`.
    pub memory: Result<&'a MemInfo, Unavailable>,
    /// Paging and swapping, from `/proc/vmstat`.
    pub paging: Result<Paging<'a>, Unavailable>,
    /// Stalls on CPU, memory and I/O, each resource on its own.
    pub pressure: &'a SystemPressure,
    /// The load averages, from `/proc/loadavg`.
    pub load: Result<&'a LoadAvg, Unavailable>,
    /// How many CPUs are online, from `/sys/devices/system/cpu/online`:
    /// the threads the machine can run at once.
    pub online_cpus: Result<u32, Unavailable>,
    /// The host name; `None` when none is set.
    pub hostname: Result<Option<&'a str>, Unavailable>,
    /// Time since boot, from `/proc/uptime`.
    pub uptime: Result<&'a Uptime, Unavailable>,
    /// The mounted filesystems, one per device, with how full each is.
    pub mounts: Result<&'a [Mount], Unavailable>,
    /// The swap areas in use, from `/proc/swaps`.
    pub swaps: Result<&'a [SwapDevice], Unavailable>,
    /// The zram devices, each with its own stats.
    pub zram: Result<&'a [ZramDevice], Unavailable>,
    /// Every block device, with its transfer rates.
    pub disks: Result<WithRates<'a, Disk, DiskRates>, Unavailable>,
    /// Every network interface, with its traffic rates. An interface's
    /// rates are taken only against an earlier reading of the same index,
    /// so one made again under the same name starts afresh.
    pub interfaces: Result<WithRates<'a, Interface, NetRates>, Unavailable>,
    /// Every GPU.
    pub gpus: Result<&'a [Gpu], Unavailable>,
    /// The VRAM each process holds on each GPU, as
    /// [`GpuReader::process_vram`](crate::gpu::GpuReader::process_vram)
    /// lists it, each entry's GPU by its place in `gpus`. Empty when the
    /// GPUs could not be read.
    pub process_vram: &'a [ProcessVram],
    /// Every hwmon chip's sensors, on the samples that read them: they are
    /// slow to read, so they have a cadence of their own. `None` on the
    /// samples in between.
    pub sensors: Option<Result<&'a [HwmonChip], Unavailable>>,
    /// Every process and the apps they make up, when the collectors were
    /// asked to read them
    /// ([`Collectors::with_processes`](super::Collectors::with_processes)).
    pub processes: Option<Result<Processes<'a>, Unavailable>>,
    /// Every thermal zone's temperature, read with the sensors and `None`
    /// on the same samples. A zone that is also a hwmon chip's
    /// temperature says so ([`ThermalZone::in_hwmon`]).
    pub thermal_zones: Option<Result<&'a [ThermalZone], Unavailable>>,
    /// How many times each list of devices has changed.
    pub generations: Generations,
}

/// How many times each list of devices has changed since its collector was
/// made: a device came or went, or one was found to be another device
/// under the same name. While a number stays the same, each of its devices
/// is at the same place in its list and is the same device it was, so what
/// was found by looking through the list (a saved name's device) need not
/// be looked for again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Generations {
    /// The block devices', [`Sample::disks`].
    pub disks: u64,
    /// The network interfaces', [`Sample::interfaces`].
    pub interfaces: u64,
    /// The GPUs', [`Sample::gpus`].
    pub gpus: u64,
}

/// CPU time: the counters since boot, and how the time since the sample
/// before was spent.
#[derive(Debug, Clone, Copy)]
pub struct Cpu<'a> {
    /// What `/proc/stat` says now.
    pub stat: &'a KernelStat,
    /// How all CPUs together spent the time since the sample before.
    pub usage: Option<CpuUsage>,
    /// Each online core, with how it spent that time.
    pub cores: WithRates<'a, CoreTimes, CpuUsage>,
}

/// The paging counters since boot, and how fast they grew since the sample
/// before.
#[derive(Debug, Clone, Copy)]
pub struct Paging<'a> {
    /// What `/proc/vmstat` says now.
    pub counters: &'a VmStat,
    /// How fast each counter grew since the sample before.
    pub rates: Option<VmRates>,
}

/// Items of a collector, each with its rate since the sample before.
#[derive(Debug)]
pub struct WithRates<'a, T, R> {
    items: &'a [T],
    rates: &'a [Option<R>],
}

// Derived `Clone` and `Copy` would ask the same of `T` and `R`; the fields
// are shared references, which are always both.
impl<T, R> Clone for WithRates<'_, T, R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, R> Copy for WithRates<'_, T, R> {}

impl<'a, T, R: Copy> WithRates<'a, T, R> {
    /// `items`, with `rates[i]` the rate of `items[i]`.
    ///
    /// # Panics
    ///
    /// When the two are not the same length.
    pub(crate) fn new(items: &'a [T], rates: &'a [Option<R>]) -> Self {
        assert_eq!(items.len(), rates.len(), "one rate per item");
        Self { items, rates }
    }

    /// The items, in their collector's order.
    #[must_use]
    pub fn items(&self) -> &'a [T] {
        self.items
    }

    /// The item at `index`, with its rate.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<(&'a T, Option<R>)> {
        Some((self.items.get(index)?, *self.rates.get(index)?))
    }

    /// Each item with its rate.
    pub fn iter(&self) -> impl Iterator<Item = (&'a T, Option<R>)> + use<'a, T, R> {
        self.items.iter().zip(self.rates.iter().copied())
    }

    /// How many items there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}
