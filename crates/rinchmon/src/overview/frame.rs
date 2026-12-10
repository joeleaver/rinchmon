//! What one sample shows, as plain owned values that can cross to the UI
//! thread.
//!
//! The sampler lends each [`Sample`] to its callback on its own thread, so
//! the callback maps it to a [`Frame`] there and sends that. The mapping is
//! pure, and decides everything the overview shows: which values each graph
//! gets, in which units, and which disks, interfaces and sensor chips are
//! shown at all.

use rinchmon_probe::Unavailable;
use rinchmon_probe::disk::{Disk, DiskKind};
use rinchmon_probe::gpu::Gpu;
use rinchmon_probe::memory::MemInfo;
use rinchmon_probe::net::{Interface, NetKind};
use rinchmon_probe::pressure::ResourcePressure;
use rinchmon_probe::sampler::Sample;
use rinchmon_probe::sensors::{HwmonChip, Sensor, SensorKind};
use rinchmon_probe::swap::SwapDevice;
use rinchmon_probe::zram::ZramDevice;

use crate::graph::Reasons;

/// The CPU graph's series: the busy states, stacked.
pub const CPU_STATES: [&str; 5] = ["User", "Nice", "System", "I/O wait", "Steal"];
/// The memory graph's bands, stacked from the bottom to the total.
pub const MEMORY_BANDS: [&str; 4] = ["Used", "Cache", "Dirty + writeback", "Free"];
/// The swap graph's series.
pub const SWAP_SERIES: [&str; 3] = ["Swap used", "zram data", "zram in RAM"];
/// The pressure graph's series: the share of time some task stalled on
/// each resource, over the last ten seconds.
pub const PRESSURE_SERIES: [&str; 3] = ["CPU", "Memory", "I/O"];
/// A disk graph's series.
pub const DISK_SERIES: [&str; 2] = ["Read", "Write"];
/// A network interface graph's series.
pub const NET_SERIES: [&str; 2] = ["Received", "Sent"];
/// A GPU's VRAM graph's bands, stacked to its size.
pub const VRAM_BANDS: [&str; 2] = ["Used", "Free"];

/// One graph's values at one sample: one per series, NaN for a value that
/// is missing, with the reason when one is known.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// One value per series; NaN where there is none.
    pub values: Vec<f64>,
    /// Why each series has no value, as long as `values`.
    pub reasons: Reasons,
}

impl Row {
    /// A row of known values.
    #[must_use]
    pub fn known(values: Vec<f64>) -> Self {
        let reasons = vec![None; values.len()];
        Self { values, reasons }
    }

    /// A row of `width` missing values, each for `reason`.
    #[must_use]
    pub fn missing(width: usize, reason: Option<Unavailable>) -> Self {
        Self {
            values: vec![f64::NAN; width],
            reasons: vec![reason; width],
        }
    }

    /// One value per series, each missing for its own reason.
    fn each(readings: impl IntoIterator<Item = Reading>) -> Self {
        let mut row = Self::default();
        for reading in readings {
            row.values.push(reading.unwrap_or(f64::NAN));
            row.reasons.push(reading.err().flatten());
        }
        row
    }

    /// `values`, or `width` missing values when they are unavailable.
    fn of(values: Result<Vec<f64>, Unavailable>, width: usize) -> Self {
        match values {
            Ok(values) => Self::known(values),
            Err(reason) => Self::missing(width, Some(reason)),
        }
    }
}

/// One value, or why it is missing: `Err(None)` when it is simply not
/// reported.
type Reading = Result<f64, Option<Unavailable>>;

/// What a disk, interface, GPU or sensor chip is called, and what its
/// graph's series are: everything about it that does not change from one
/// sample to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// What tells it apart from the others of its kind: the kernel's name
    /// for it (`nvme0n1`, `eno1`, `card1`, `hwmon3`).
    pub key: String,
    /// Its heading.
    pub title: String,
    /// Its graph's series, for the graphs whose series depend on the item.
    pub labels: Vec<String>,
}

impl Head {
    /// A key that changes when anything about the head does, so a list
    /// keyed by it remakes an item whose series changed.
    #[must_use]
    pub fn signature(&self) -> String {
        let mut signature = format!("{}\u{1f}{}", self.key, self.title);
        for label in &self.labels {
            signature.push('\u{1f}');
            signature.push_str(label);
        }
        signature
    }
}

/// One disk, interface or sensor chip, and its graph's values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    /// What it is.
    pub head: Head,
    /// Its values.
    pub row: Row,
}

/// One GPU and its graphs' values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuItem {
    /// What it is; its labels are its temperatures'.
    pub head: Head,
    /// How busy it is, in percent.
    pub busy: Row,
    /// Its VRAM, as [`VRAM_BANDS`].
    pub vram: Row,
    /// Its temperatures, in degrees Celsius, one per label.
    pub temperatures: Row,
    /// The power it draws, in watts.
    pub power: Row,
    /// Whether it was runtime suspended, and so not read: its readings are
    /// missing until it wakes.
    pub asleep: bool,
}

/// One CPU core's busy share, in percent; NaN before there is a rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Core {
    /// The kernel's number for it.
    pub id: u32,
    /// Its busy share over the last interval, in percent.
    pub busy: f64,
}

/// The memory facts written beside the memory graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemorySummary {
    /// The RAM there is, in bytes.
    pub total: u64,
    /// What could be handed out without swapping, in bytes.
    pub available: u64,
}

/// Everything the overview shows of one sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// CPU time by state, in percent, as [`CPU_STATES`].
    pub cpu: Row,
    /// Each core's busy share.
    pub cores: Result<Vec<Core>, Unavailable>,
    /// Memory, in bytes, as [`MEMORY_BANDS`].
    pub memory: Row,
    /// The memory facts written beside the graph.
    pub memory_summary: Result<MemorySummary, Unavailable>,
    /// Swap and zram, in bytes, as [`SWAP_SERIES`].
    pub swap: Row,
    /// Pressure, in percent, as [`PRESSURE_SERIES`].
    pub pressure: Row,
    /// Each whole disk's reads and writes, in bytes a second.
    pub disks: Result<Vec<Item>, Unavailable>,
    /// Each physical interface's traffic, in bytes a second.
    pub interfaces: Result<Vec<Item>, Unavailable>,
    /// Each GPU.
    pub gpus: Result<Vec<GpuItem>, Unavailable>,
    /// Each sensor chip's temperatures, but a GPU's own; `None` when the
    /// sensors were not read this time.
    pub sensors: Option<Result<Vec<Item>, Unavailable>>,
}

impl Frame {
    /// What `sample` shows.
    #[must_use]
    pub fn from_sample(sample: &Sample<'_>) -> Self {
        let gpus = sample.gpus.map(|gpus| gpus.iter().map(gpu_item).collect());
        let gpu_chips: Vec<&str> = sample
            .gpus
            .iter()
            .flat_map(|gpus| gpus.iter())
            .filter_map(Gpu::hwmon_chip)
            .collect();
        Self {
            cpu: cpu_row(sample),
            cores: cores(sample),
            memory: Row::of(sample.memory.map(memory_bands), MEMORY_BANDS.len()),
            memory_summary: sample.memory.map(|memory| MemorySummary {
                total: memory.total,
                available: memory.available,
            }),
            swap: swap_row(sample.swaps, sample.zram),
            pressure: pressure_row(sample),
            disks: sample.disks.map(|disks| {
                disks
                    .iter()
                    .filter(|(disk, _)| disk.kind == Ok(DiskKind::Disk))
                    .map(|(disk, rates)| Item {
                        head: disk_head(disk),
                        row: rates.map_or_else(
                            || Row::missing(DISK_SERIES.len(), None),
                            |rates| {
                                Row::known(vec![
                                    rates.read_bytes_per_sec,
                                    rates.written_bytes_per_sec,
                                ])
                            },
                        ),
                    })
                    .collect()
            }),
            interfaces: sample.interfaces.map(|interfaces| {
                interfaces
                    .iter()
                    .filter(|(interface, _)| interface.kind == Ok(NetKind::Physical))
                    .map(|(interface, rates)| Item {
                        head: interface_head(interface),
                        row: rates.map_or_else(
                            || Row::missing(NET_SERIES.len(), None),
                            |rates| {
                                Row::known(vec![rates.rx_bytes_per_sec, rates.tx_bytes_per_sec])
                            },
                        ),
                    })
                    .collect()
            }),
            gpus,
            sensors: sample.sensors.map(|chips| {
                chips.map(|chips| {
                    chips
                        .iter()
                        .filter(|chip| !gpu_chips.contains(&chip.id()))
                        .filter_map(sensor_item)
                        .collect()
                })
            }),
        }
    }
}

/// `bytes` as a graph value.
#[expect(
    clippy::cast_precision_loss,
    reason = "byte counts are far below f64's 2^53 exact range, and a graph needs no more"
)]
fn bytes(bytes: u64) -> f64 {
    bytes as f64
}

/// A share from 0 to 1 as a percentage.
fn percent(share: f32) -> f64 {
    f64::from(share) * 100.0
}

/// CPU time by state; missing on the first sample, which has no rate yet.
fn cpu_row(sample: &Sample<'_>) -> Row {
    match &sample.cpu {
        Ok(cpu) => match cpu.usage {
            Some(usage) => Row::known(vec![
                percent(usage.user),
                percent(usage.nice),
                percent(usage.system),
                percent(usage.iowait),
                percent(usage.steal),
            ]),
            None => Row::missing(CPU_STATES.len(), None),
        },
        Err(reason) => Row::missing(CPU_STATES.len(), Some(*reason)),
    }
}

/// Each core's busy share.
fn cores(sample: &Sample<'_>) -> Result<Vec<Core>, Unavailable> {
    let cpu = sample.cpu.as_ref().map_err(|reason| *reason)?;
    Ok(cpu
        .cores
        .iter()
        .map(|(core, usage)| Core {
            id: core.id,
            busy: usage.map_or(f64::NAN, |usage| percent(usage.busy())),
        })
        .collect())
}

/// Memory as [`MEMORY_BANDS`], adding up to the total as `free` counts it:
/// the cache is buffers, the page cache and reclaimable slab, of which
/// dirty and writeback pages are a band of their own, and used is the rest.
fn memory_bands(memory: &MemInfo) -> Vec<f64> {
    let free = memory.free.min(memory.total);
    let cache = (memory.buffers + memory.cached + memory.slab_reclaimable).min(memory.total - free);
    let dirty = (memory.dirty + memory.writeback).min(cache);
    let used = memory.total - free - cache;
    vec![bytes(used), bytes(cache - dirty), bytes(dirty), bytes(free)]
}

/// Swap in use on every device, zram's included, and what zram holds:
/// the data stored, and the RAM it takes compressed.
fn swap_row(
    swaps: Result<&[SwapDevice], Unavailable>,
    zram: Result<&[ZramDevice], Unavailable>,
) -> Row {
    let used = swaps.map(|swaps| bytes(swaps.iter().map(|swap| swap.used).sum()));
    let stats: Result<(u64, u64), Unavailable> = zram.and_then(|devices| {
        devices.iter().try_fold((0, 0), |(data, ram), device| {
            let stats = device.stats?;
            Ok((data + stats.original, ram + stats.memory_used))
        })
    });
    Row::each(
        [
            used,
            stats.map(|(data, _)| bytes(data)),
            stats.map(|(_, ram)| bytes(ram)),
        ]
        .map(|value| value.map_err(Some)),
    )
}

/// Each resource's `some` pressure over the last ten seconds.
fn pressure_row(sample: &Sample<'_>) -> Row {
    let pressure = sample.pressure;
    Row::each(
        [&pressure.cpu, &pressure.memory, &pressure.io].map(|resource| {
            resource
                .as_ref()
                .map(|resource: &ResourcePressure| percent(resource.some.avg10))
                .map_err(|reason| Some(*reason))
        }),
    )
}

/// A disk's name, and its model when it has one.
fn disk_head(disk: &Disk) -> Head {
    let name = &disk.stat.name;
    let model = disk.model.as_ref().and_then(|model| model.as_deref().ok());
    let title = match model.map(str::trim) {
        Some(model) if !model.is_empty() => format!("{name} · {model}"),
        _ => name.clone(),
    };
    Head {
        key: name.clone(),
        title,
        labels: Vec::new(),
    }
}

/// An interface's name.
fn interface_head(interface: &Interface) -> Head {
    Head {
        key: interface.stat.name.clone(),
        title: interface.stat.name.clone(),
        labels: Vec::new(),
    }
}

/// A temperature sensor's label: the driver's, or `temp` and its number,
/// as its attribute files are named.
fn sensor_label(sensor: &Sensor) -> String {
    match &sensor.label {
        Some(Ok(label)) => label.clone(),
        _ => format!("temp{}", sensor.index),
    }
}

/// A sensor's reading.
fn reading(sensor: &Sensor) -> Reading {
    reported(sensor.value(), |value| value)
}

/// What a reading the driver may not report says: `Err(None)` when it does
/// not.
fn reported<T>(value: Option<Result<T, Unavailable>>, map: impl FnOnce(T) -> f64) -> Reading {
    match value {
        Some(value) => value.map(map).map_err(Some),
        None => Err(None),
    }
}

/// The labels and readings of `sensors`' temperatures; one missing
/// "Temperature" when they could not be listed.
fn temperatures(sensors: Result<&[Sensor], Unavailable>) -> (Vec<String>, Row) {
    match sensors {
        Ok(sensors) => {
            let temperatures: Vec<&Sensor> = sensors
                .iter()
                .filter(|sensor| sensor.kind == SensorKind::Temperature)
                .collect();
            (
                temperatures
                    .iter()
                    .map(|sensor| sensor_label(sensor))
                    .collect(),
                Row::each(temperatures.iter().map(|sensor| reading(sensor))),
            )
        }
        Err(reason) => (
            vec!["Temperature".to_owned()],
            Row::missing(1, Some(reason)),
        ),
    }
}

/// A GPU's graphs: busy, VRAM, temperatures and power.
fn gpu_item(gpu: &Gpu) -> GpuItem {
    let card = gpu.card();
    let driver = gpu.driver().ok().flatten();
    let title = match (driver, gpu.pci_id().ok().flatten()) {
        (Some(driver), Some(id)) => format!("{card} · {driver} ({id})"),
        (Some(driver), None) => format!("{card} · {driver}"),
        (None, Some(id)) => format!("{card} ({id})"),
        (None, None) => card.to_owned(),
    };
    let sensors = gpu.sensors();
    let (labels, temperatures) = temperatures(sensors);
    let power = match sensors {
        Ok(_) => gpu.power().map_or(Err(None), reading),
        Err(reason) => Err(Some(reason)),
    };
    let vram = match gpu.vram() {
        Some(Ok(vram)) => {
            let used = vram.used.min(vram.total);
            Row::known(vec![bytes(used), bytes(vram.total - used)])
        }
        Some(Err(reason)) => Row::missing(VRAM_BANDS.len(), Some(reason)),
        None => Row::missing(VRAM_BANDS.len(), None),
    };
    GpuItem {
        head: Head {
            key: card.to_owned(),
            title,
            labels,
        },
        busy: Row::each([reported(gpu.busy(), percent)]),
        vram,
        temperatures,
        power: Row::each([power]),
        asleep: gpu.is_suspended() == Ok(true),
    }
}

/// A sensor chip's temperatures, or one missing "Temperature" when its
/// sensors could not be listed; `None` for a chip that has no temperatures.
fn sensor_item(chip: &HwmonChip) -> Option<Item> {
    let (labels, row) = temperatures(chip.sensors());
    if labels.is_empty() {
        return None;
    }
    let id = chip.id();
    let title = match chip.name() {
        Some(Ok(name)) => format!("{name} · {id}"),
        _ => id.to_owned(),
    };
    Some(Item {
        head: Head {
            key: id.to_owned(),
            title,
            labels,
        },
        row,
    })
}
