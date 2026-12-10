//! Totals the window shows that a frame does not hold as such: memory split
//! the way the Memory card draws it, all swap together, all disks' and all
//! interfaces' rates, and the hottest temperature of each kind of device.

use super::fill::bytes;
use super::{Frame, Item, Items, Labelled};

/// RAM split the way the Memory card stacks it, in bytes: the four add up
/// to the RAM there is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemorySplit {
    /// What programs hold: in use, but neither cache nor zram's store.
    pub programs: u64,
    /// The RAM zram's compressed pages take.
    pub zram: u64,
    /// Buffers, the page cache and reclaimable slab.
    pub cache: u64,
    /// RAM nothing uses.
    pub free: u64,
    /// The RAM there is.
    pub total: u64,
}

impl MemorySplit {
    /// What is in use: programs and zram's store, not the cache.
    #[must_use]
    pub fn used(self) -> u64 {
        self.programs + self.zram
    }
}

/// A kind of device whose hottest temperature the Temperatures graph draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// The processor.
    Cpu,
    /// The graphics cards.
    Gpu,
    /// The drives.
    Drive,
    /// The memory modules.
    Memory,
}

impl Device {
    /// Every kind, in the graph's series order.
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Gpu, Self::Drive, Self::Memory];

    /// What a sensor chip of driver `name` measures, if it is one of these.
    #[must_use]
    pub fn of_chip(name: &str) -> Option<Self> {
        match name {
            "k10temp" | "coretemp" | "zenpower" => Some(Self::Cpu),
            "nvme" | "drivetemp" => Some(Self::Drive),
            "spd5118" | "jc42" | "ee1004" => Some(Self::Memory),
            "amdgpu" | "radeon" | "nouveau" | "i915" | "xe" => Some(Self::Gpu),
            _ => None,
        }
    }

    /// Its series index in the graph.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Gpu => 1,
            Self::Drive => 2,
            Self::Memory => 3,
        }
    }

    /// Its name, as the Temperatures card groups its sensors under.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Drive => "Drive",
            Self::Memory => "Memory",
        }
    }
}

impl Frame {
    /// RAM split as the Memory card draws it; `None` when memory could not
    /// be read.
    #[must_use]
    pub fn memory_split(&self) -> Option<MemorySplit> {
        let memory = self.memory.ok()?;
        let zram = self.zram.map_or(0, |zram| zram.ram);
        let cache = memory.cache.min(memory.total - memory.free);
        let used = memory.total - memory.free - cache;
        let zram = zram.min(used);
        Some(MemorySplit {
            programs: used - zram,
            zram,
            cache,
            free: memory.free,
            total: memory.total,
        })
    }

    /// All swap in use and its size together, in bytes; `None` when the
    /// swap areas could not be read.
    #[must_use]
    pub fn swap_total(&self) -> Option<(u64, u64)> {
        if self.swaps.why.is_some() {
            return None;
        }
        Some(self.swaps.list.iter().fold((0, 0), |(used, size), swap| {
            (used + swap.values.used, size + swap.values.size)
        }))
    }

    /// Bytes read and written a second by every whole disk together; `None`
    /// when none has a rate.
    #[must_use]
    pub fn disk_rates(&self) -> Option<(f64, f64)> {
        known(&self.disks)
            .filter_map(|disk| disk.values.rates)
            .map(|rates| (rates.read, rates.write))
            .reduce(|(read, write), (r, w)| (read + r, write + w))
    }

    /// The busiest disk's share of the time busy, in percent.
    #[must_use]
    pub fn busiest_disk(&self) -> Option<f64> {
        known(&self.disks)
            .filter_map(|disk| disk.values.rates)
            .map(|rates| rates.busy)
            .reduce(f64::max)
    }

    /// Bytes received and sent a second by every physical interface
    /// together; `None` when none has a rate.
    #[must_use]
    pub fn net_rates(&self) -> Option<(f64, f64)> {
        known(&self.interfaces)
            .filter_map(|interface| interface.values.rates)
            .reduce(|(rx, tx), (r, t)| (rx + r, tx + t))
    }

    /// Whether there is swap, or whether it could not be listed: false
    /// only when there is known to be none.
    #[must_use]
    pub fn has_swap(&self) -> bool {
        !self.swaps.list.is_empty() || self.swaps.why.is_some()
    }

    /// Whether there is a zram device, or whether zram could not be read:
    /// false only when there is known to be none.
    #[must_use]
    pub fn has_zram(&self) -> bool {
        self.zram.map_or(true, |zram| zram.devices > 0)
    }

    /// Whether there is a GPU, or whether GPUs could not be listed: false
    /// only when there is known to be none.
    #[must_use]
    pub fn has_gpu(&self) -> bool {
        !self.gpus.list.is_empty() || self.gpus.why.is_some()
    }

    /// Whether any temperature sensor of each kind of device is listed, in
    /// [`Device::ALL`]'s order.
    #[must_use]
    pub fn sensed(&self) -> [bool; 4] {
        let mut sensed = [false; 4];
        for chip in &self.chips.list {
            if let Some(device) = Device::of_chip(&chip.head.label) {
                sensed[device.index()] |= !chip.values.temperatures.is_empty();
            }
        }
        for gpu in &self.gpus.list {
            sensed[Device::Gpu.index()] |= !gpu.values.temperatures.is_empty();
        }
        sensed
    }

    /// The hottest temperature read of each kind of device, in degrees
    /// Celsius, in [`Device::ALL`]'s order. The chips' are from their last
    /// read.
    #[must_use]
    pub fn hottest(&self) -> [Option<f64>; 4] {
        let mut hottest = [None; 4];
        let mut take = |device: Device, temperatures: &[Labelled]| {
            let slot = &mut hottest[device.index()];
            *slot = temperatures
                .iter()
                .filter_map(|sensor| sensor.value.ok())
                .fold(*slot, |hottest: Option<f64>, value| {
                    Some(hottest.map_or(value, |hottest| hottest.max(value)))
                });
        };
        for chip in &self.chips.list {
            if let Some(device) = Device::of_chip(&chip.head.label) {
                take(device, &chip.values.temperatures);
            }
        }
        for gpu in &self.gpus.list {
            take(Device::Gpu, &gpu.values.temperatures);
        }
        hottest
    }

    /// The busiest GPU's busy share, in percent.
    #[must_use]
    pub fn busiest_gpu(&self) -> Option<f64> {
        self.gpus
            .list
            .iter()
            .filter_map(|gpu| gpu.values.busy.ok())
            .reduce(f64::max)
    }

    /// The fullest GPU's VRAM, as a share from 0 to 1.
    #[must_use]
    pub fn fullest_vram(&self) -> Option<f64> {
        self.gpus
            .list
            .iter()
            .filter_map(|gpu| gpu.values.vram.ok())
            .filter(|&(_, total)| total > 0)
            .map(|(used, total)| bytes(used) / bytes(total))
            .reduce(f64::max)
    }
}

/// The items whose type is known: whole disks, physical interfaces.
fn known<T>(items: &Items<T>) -> impl Iterator<Item = &Item<T>> {
    items.list.iter().filter(|item| item.head.unknown.is_none())
}
