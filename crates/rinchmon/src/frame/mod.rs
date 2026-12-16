//! What one sample shows, as plain owned values the window can read.
//!
//! The sampler lends each [`Sample`] to its
//! callback on its own thread. The callback copies what the window shows
//! into one [`Frame`], in place ([`Frame::fill`]), and tells the window a new
//! one is there. The frame keeps its buffers from one sample to the next,
//! and an item's names are copied only when they change, so a steady sample
//! allocates nothing. The mapping is pure and decides which values the window
//! gets, in which units, and which disks, interfaces and sensor chips it
//! shows at all.

mod device;
mod fill;
mod items;
mod system;
#[cfg(test)]
mod tests;
mod totals;
mod vram_users;

use rinchmon_probe::Unavailable;

use crate::apptable::{AppTable, VramSample};
use crate::custom::Readings;
use crate::opened::Opened;
use rinchmon_probe::sampler::Sample;

pub use device::{DRIVERS, Device, ZONE_TYPES};
pub use fill::bytes;
pub use items::{Head, Item, Items, Labelled, Reading, fill_vec, set, set_joined, set_str};
pub use system::{HostNow, LoadNow, MountValues};
pub use totals::MemorySplit;
pub use vram_users::{SHOWN, VramUser, VramUsers};

/// The CPUs at one sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuNow {
    /// How busy all CPUs together were since the sample before, in percent;
    /// `None` on the first sample, which has no rate yet.
    pub busy: Option<f64>,
    /// How many CPUs (hardware threads) are online.
    pub cores: u32,
    /// Tasks runnable now, the running ones included (`procs_running`).
    pub runnable: u64,
    /// Tasks blocked on I/O now (`procs_blocked`).
    pub blocked: u64,
}

/// Memory at one sample, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryNow {
    /// The RAM there is.
    pub total: u64,
    /// RAM nothing uses.
    pub free: u64,
    /// What could be handed out without swapping.
    pub available: u64,
    /// Buffers, the page cache and reclaimable slab: what `free` calls
    /// buff/cache.
    pub cache: u64,
}

/// One swap area at one sample, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwapValues {
    /// Its size.
    pub size: u64,
    /// How much of it is in use.
    pub used: u64,
    /// Whether it is a zram device, whose pages stay in RAM compressed.
    pub zram: bool,
}

/// What every zram device together holds, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZramNow {
    /// The data stored, before compression.
    pub data: u64,
    /// The RAM it takes, compressed.
    pub ram: u64,
    /// How many zram devices there are.
    pub devices: usize,
}

/// A disk's transfer rates since the sample before.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskRatesNow {
    /// Bytes read a second.
    pub read: f64,
    /// Bytes written a second.
    pub write: f64,
    /// The share of the time it was busy, in percent.
    pub busy: f64,
}

/// A disk at one sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskValues {
    /// Its rates; `None` when there is no earlier reading to take them from.
    pub rates: Option<DiskRatesNow>,
}

/// A network interface at one sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NetValues {
    /// Bytes received and sent a second; `None` when there is no earlier
    /// reading to take them from.
    pub rates: Option<(f64, f64)>,
    /// Whether its link is up.
    pub up: bool,
    /// Its link speed in megabits a second, or why it could not be read;
    /// `None` when its driver reports none: wireless and virtual links, a
    /// link that is down or unknown.
    pub speed: Option<Result<u32, Unavailable>>,
}

/// A GPU at one sample.
#[derive(Debug, PartialEq)]
pub struct GpuValues {
    /// How busy it is, in percent.
    pub busy: Reading,
    /// Whether `busy` was taken from this user's processes' GPU time
    /// ([`BusySource::Clients`](rinchmon_probe::gpu::BusySource::Clients)),
    /// which leaves out other users' work.
    pub busy_of_clients: bool,
    /// Its core clock, in hertz.
    pub clock: Reading,
    /// Its VRAM in use and its size, in bytes.
    pub vram: Result<(u64, u64), Option<Unavailable>>,
    /// The power it draws, in watts.
    pub power: Reading,
    /// The power it is held to, in watts: its board power cap, or its
    /// sustained limit. `Err(None)` when its driver reports none.
    pub power_limit: Reading,
    /// Its temperatures, in degrees Celsius.
    pub temperatures: Vec<Labelled>,
    /// Why its sensors could not be listed; `None` when they could.
    pub sensors_why: Option<Unavailable>,
    /// Whether it was runtime suspended, and so not read.
    pub asleep: bool,
    /// How often, in seconds, its values other than `busy` are read while
    /// it is awake, when not every sample: reading them more often would
    /// keep it from runtime suspending.
    pub read_every: Option<u32>,
    /// How often, in seconds, `busy` is read while it is awake, when not
    /// every sample.
    pub busy_read_every: Option<u32>,
    /// How long ago, in whole seconds, its values were read, when they are
    /// held from an earlier sample.
    pub age: Option<u32>,
    /// Whether its values are held because another GPU, which reading it
    /// would wake, is asleep.
    pub waiting: bool,
    /// What holds its VRAM.
    pub users: VramUsers,
}

impl Clone for GpuValues {
    fn clone(&self) -> Self {
        let mut values = Self::default();
        values.clone_from(self);
        values
    }

    /// Copies into the buffers `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.busy = source.busy;
        self.busy_of_clients = source.busy_of_clients;
        self.clock = source.clock;
        self.vram = source.vram;
        self.power = source.power;
        self.power_limit = source.power_limit;
        self.temperatures.clone_from(&source.temperatures);
        self.sensors_why = source.sensors_why;
        self.asleep = source.asleep;
        self.read_every = source.read_every;
        self.busy_read_every = source.busy_read_every;
        self.age = source.age;
        self.waiting = source.waiting;
        self.users.clone_from(&source.users);
    }
}

impl Default for GpuValues {
    fn default() -> Self {
        Self {
            busy: Err(None),
            busy_of_clients: false,
            clock: Err(None),
            vram: Err(None),
            power: Err(None),
            power_limit: Err(None),
            temperatures: Vec::new(),
            sensors_why: None,
            asleep: false,
            read_every: None,
            busy_read_every: None,
            age: None,
            waiting: false,
            users: VramUsers::default(),
        }
    }
}

/// A sensor chip's temperatures at one sample.
#[derive(Debug, Default, PartialEq)]
pub struct ChipValues {
    /// What kind of device it measures.
    pub device: Device,
    /// Its temperatures, in degrees Celsius.
    pub temperatures: Vec<Labelled>,
    /// Why its sensors could not be listed; `None` when they could.
    pub sensors_why: Option<Unavailable>,
}

impl Clone for ChipValues {
    fn clone(&self) -> Self {
        let mut values = Self::default();
        values.clone_from(self);
        values
    }

    /// Copies into the buffers `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.device = source.device;
        self.temperatures.clone_from(&source.temperatures);
        self.sensors_why = source.sensors_why;
    }
}

/// Everything the window shows of one sample.
#[derive(Debug, PartialEq)]
pub struct Frame {
    /// The CPUs.
    pub cpu: Result<CpuNow, Unavailable>,
    /// Memory.
    pub memory: Result<MemoryNow, Unavailable>,
    /// Each swap area, keyed by its path.
    pub swaps: Items<SwapValues>,
    /// What zram holds.
    pub zram: Result<ZramNow, Unavailable>,
    /// The share of the last ten seconds some task stalled on CPU, memory
    /// and I/O, in percent.
    pub pressure: [Reading; 3],
    /// The whole disks, and the block devices whose type is unknown.
    pub disks: Items<DiskValues>,
    /// The physical interfaces, and those whose type is unknown.
    pub interfaces: Items<NetValues>,
    /// The GPUs.
    pub gpus: Items<GpuValues>,
    /// The sensor chips with temperatures, but the GPUs' own.
    pub chips: Items<ChipValues>,
    /// Whether this sample read the sensor chips: they have a slower
    /// cadence of their own, and `chips` is from the last read.
    pub chips_read: bool,
    /// How many CPUs are online: the threads the machine can run at once.
    pub online: Result<u32, Option<Unavailable>>,
    /// The host's name and uptime.
    pub host: HostNow,
    /// The mounted filesystems, one per device, by mount point.
    pub mounts: Items<MountValues>,
    /// Every app and process, when the sampler reads them.
    pub apps: AppTable,
    /// The history of the process whose detail view is open.
    pub opened: Opened,
    /// The sensors the custom cards' widgets want, at this sample.
    pub custom: Readings,
    /// How many samples make the ten minutes an app's memory change is
    /// taken over: the store's history.
    pub change_over: usize,
}

impl Clone for Frame {
    fn clone(&self) -> Self {
        let mut frame = Self::default();
        frame.clone_from(self);
        frame
    }

    /// Copies into the buffers `self` already has: a steady copy allocates
    /// nothing.
    fn clone_from(&mut self, source: &Self) {
        self.cpu = source.cpu;
        self.memory = source.memory;
        self.swaps.clone_from(&source.swaps);
        self.zram = source.zram;
        self.pressure = source.pressure;
        self.disks.clone_from(&source.disks);
        self.interfaces.clone_from(&source.interfaces);
        self.gpus.clone_from(&source.gpus);
        self.chips.clone_from(&source.chips);
        self.chips_read = source.chips_read;
        self.online = source.online;
        self.host.clone_from(&source.host);
        self.mounts.clone_from(&source.mounts);
        self.apps.clone_from(&source.apps);
        self.opened.clone_from(&source.opened);
        self.custom.clone_from(&source.custom);
        self.change_over = source.change_over;
    }
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            cpu: Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)),
            memory: Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)),
            swaps: Items::default(),
            zram: Ok(ZramNow::default()),
            pressure: [Err(None); 3],
            disks: Items::default(),
            interfaces: Items::default(),
            gpus: Items::default(),
            chips: Items::default(),
            chips_read: false,
            online: Err(None),
            host: HostNow::default(),
            mounts: Items::default(),
            apps: AppTable::default(),
            opened: Opened::default(),
            custom: Readings::default(),
            change_over: 600,
        }
    }
}

impl Frame {
    /// Brings the frame up to `sample`, reusing its buffers.
    pub fn fill(&mut self, sample: &Sample<'_>) {
        fill::cpu(&mut self.cpu, sample);
        self.memory = sample.memory.map(fill::memory);
        fill::swaps(&mut self.swaps, sample.swaps);
        self.zram = fill::zram(sample.zram);
        self.pressure = fill::pressure(sample.pressure);
        fill::disks(&mut self.disks, sample);
        fill::interfaces(&mut self.interfaces, sample);
        fill::gpus(&mut self.gpus, sample.gpus, sample.taken);
        self.custom.fill(sample, &self.gpus);
        self.online = system::online(sample);
        system::host(&mut self.host, sample);
        system::mounts(&mut self.mounts, sample);
        let processes = sample
            .processes
            .as_ref()
            .and_then(|read| read.as_ref().ok());
        let boot_time = sample.cpu.as_ref().ok().and_then(|cpu| cpu.stat.boot_time);
        let vram = VramSample {
            gpus: sample.gpus.as_ref().map_or(&[], |gpus| gpus),
            listed: sample.process_vram,
        };
        self.apps
            .fill(processes, vram, sample.taken, self.change_over, boot_time);
        vram_users::fill(&mut self.gpus, &self.apps);
        self.opened.fill(processes, sample.taken);
        self.chips_read = sample.sensors.is_some();
        if let Some(chips) = sample.sensors {
            let zones = sample
                .thermal_zones
                .and_then(Result::ok)
                .unwrap_or_default();
            fill::chips(&mut self.chips, chips, zones, sample.gpus);
        }
    }

    /// A frame of `sample`.
    #[must_use]
    pub fn of(sample: &Sample<'_>) -> Self {
        let mut frame = Self::default();
        frame.fill(sample);
        frame
    }
}
