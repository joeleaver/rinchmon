//! Totals the window shows that a frame does not hold as such: memory split
//! the way the Memory card draws it, all swap together, all disks' and all
//! interfaces' rates, and the hottest temperature of each kind of device.

use super::fill::bytes;
use super::{Device, Frame, Item, Items, Labelled};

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

    /// Whether each kind of device, in [`Device::ALL`]'s order, has a line
    /// in the Temperatures graph: a kind with a temperature sensor listed,
    /// GPUs included. [`Device::Other`] has one only when it is the only
    /// kind, so that a machine whose sensors are all unclassified still
    /// gets a line.
    #[must_use]
    pub fn sensed(&self) -> [bool; 5] {
        let mut sensed = [false; 5];
        for chip in &self.chips.list {
            sensed[chip.values.device.index()] |= !chip.values.temperatures.is_empty();
        }
        for gpu in &self.gpus.list {
            sensed[Device::Gpu.index()] |= !gpu.values.temperatures.is_empty();
        }
        let other = Device::Other.index();
        if sensed[..other].iter().any(|&kind| kind) {
            sensed[other] = false;
        }
        sensed
    }

    /// The hottest temperature read of each kind of device, in degrees
    /// Celsius, in [`Device::ALL`]'s order. The chips' are from their last
    /// read.
    #[must_use]
    pub fn hottest(&self) -> [Option<f64>; 5] {
        let mut hottest = [None; 5];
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
            take(chip.values.device, &chip.values.temperatures);
        }
        for gpu in &self.gpus.list {
            take(Device::Gpu, &gpu.values.temperatures);
        }
        hottest
    }

    /// How near each kind of device runs to its sensors' own limits, in
    /// [`Device::ALL`]'s order: the highest share any of its sensors reads
    /// of its own limit (critical, else maximum). The sensor nearest its
    /// limit counts, not the hottest reading, since sensors on one device
    /// have different limits. `None` for a kind none of whose sensors
    /// reports a limit, as none is guessed. The chips' are from their last
    /// read.
    #[must_use]
    pub fn nearest_limit(&self) -> [Option<f64>; 5] {
        let mut nearest = [None; 5];
        let mut take = |device: Device, temperatures: &[Labelled]| {
            let slot = &mut nearest[device.index()];
            *slot = temperatures.iter().filter_map(Labelled::share).fold(
                *slot,
                |nearest: Option<f64>, share| {
                    Some(nearest.map_or(share, |nearest| nearest.max(share)))
                },
            );
        };
        for chip in &self.chips.list {
            take(chip.values.device, &chip.values.temperatures);
        }
        for gpu in &self.gpus.list {
            take(Device::Gpu, &gpu.values.temperatures);
        }
        nearest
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
