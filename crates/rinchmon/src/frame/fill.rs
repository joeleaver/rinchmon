//! How each collector's reading fills its part of a [`Frame`](super::Frame).

use std::time::{Duration, Instant};

use rinchmon_probe::Unavailable;
use rinchmon_probe::disk::{Disk, DiskKind, DiskRates};
use rinchmon_probe::gpu::{BusySource, Gpu};
use rinchmon_probe::memory::MemInfo;
use rinchmon_probe::net::{Interface, NetKind, NetRates};
use rinchmon_probe::pressure::{ResourcePressure, SystemPressure};
use rinchmon_probe::sampler::Sample;
use rinchmon_probe::sensors::{HwmonChip, Sensor, SensorKind};
use rinchmon_probe::swap::SwapDevice;
use rinchmon_probe::thermal::ThermalZone;
use rinchmon_probe::zram::ZramDevice;

use super::{
    ChipValues, CpuNow, Device, DiskRatesNow, DiskValues, GpuValues, Item, Items, Labelled,
    MemoryNow, NetValues, Reading, SwapValues, ZramNow, fill_vec, set, set_joined, set_str,
};

/// `bytes` as a value to draw or write.
#[expect(
    clippy::cast_precision_loss,
    reason = "byte counts are far below f64's 2^53 exact range, and a graph needs no more"
)]
#[must_use]
pub fn bytes(bytes: u64) -> f64 {
    bytes as f64
}

/// A share from 0 to 1 as a percentage.
fn percent(share: f32) -> f64 {
    f64::from(share) * 100.0
}

/// The CPUs.
pub(super) fn cpu(into: &mut Result<CpuNow, Unavailable>, sample: &Sample<'_>) {
    *into = sample.cpu.map(|cpu| CpuNow {
        busy: cpu.usage.map(|usage| percent(usage.busy())),
        cores: u32::try_from(cpu.cores.len()).unwrap_or(u32::MAX),
        runnable: cpu.stat.procs_running,
        blocked: cpu.stat.procs_blocked,
    });
}

/// Memory: the cache is buffers, the page cache and reclaimable slab.
pub(super) fn memory(memory: &MemInfo) -> MemoryNow {
    MemoryNow {
        total: memory.total,
        free: memory.free.min(memory.total),
        available: memory.available.min(memory.total),
        cache: memory.buffers + memory.cached + memory.slab_reclaimable,
    }
}

/// Each swap area, zram's included.
pub(super) fn swaps(into: &mut Items<SwapValues>, swaps: Result<&[SwapDevice], Unavailable>) {
    into.fill(swaps.map(<[SwapDevice]>::iter), |swap, item| {
        item.values = SwapValues {
            size: swap.size,
            used: swap.used.min(swap.size),
            zram: is_zram(&swap.path),
        };
        set_str(&mut item.head.key, &swap.path)
    });
}

/// Whether a swap area at `path` is a zram device.
fn is_zram(path: &str) -> bool {
    path.strip_prefix("/dev/zram")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// What every zram device holds: missing when any device's stats are.
pub(super) fn zram(devices: Result<&[ZramDevice], Unavailable>) -> Result<ZramNow, Unavailable> {
    devices?.iter().try_fold(ZramNow::default(), |now, device| {
        let stats = device.stats?;
        Ok(ZramNow {
            data: now.data + stats.original,
            ram: now.ram + stats.memory_used,
            devices: now.devices + 1,
        })
    })
}

/// Each resource's `some` pressure over the last ten seconds.
pub(super) fn pressure(pressure: &SystemPressure) -> [Reading; 3] {
    [&pressure.cpu, &pressure.memory, &pressure.io].map(|resource| {
        resource
            .as_ref()
            .map(|resource: &ResourcePressure| percent(resource.some.avg10))
            .map_err(|reason| Some(*reason))
    })
}

/// Whether a block device is shown: a whole disk, or one whose type could
/// not be read, so that nothing is hidden for want of knowing what it is.
fn shown_disk(disk: &Disk) -> bool {
    matches!(disk.kind, Ok(DiskKind::Disk) | Err(_))
}

/// The whole disks, and those of unknown type.
pub(super) fn disks(into: &mut Items<DiskValues>, sample: &Sample<'_>) {
    let shown = sample
        .disks
        .map(|disks| disks.iter().filter(|(disk, _)| shown_disk(disk)));
    into.fill(shown, |(disk, rates): (&Disk, Option<DiskRates>), item| {
        item.values = DiskValues {
            rates: rates.map(|rates| DiskRatesNow {
                read: rates.read_bytes_per_sec,
                write: rates.written_bytes_per_sec,
                busy: percent(rates.utilisation),
            }),
        };
        let model = disk.model.as_ref().and_then(|model| model.as_deref().ok());
        let mut changed = set_str(&mut item.head.key, &disk.stat.name);
        changed |= set_str(&mut item.head.label, model.map_or("", str::trim));
        changed | set(&mut item.head.unknown, disk.kind.err())
    });
}

/// Whether an interface is shown: a physical one, or one whose type could
/// not be read.
fn shown_interface(interface: &Interface) -> bool {
    matches!(interface.kind, Ok(NetKind::Physical) | Err(_))
}

/// The physical interfaces, and those of unknown type.
pub(super) fn interfaces(into: &mut Items<NetValues>, sample: &Sample<'_>) {
    let shown = sample.interfaces.map(|interfaces| {
        interfaces
            .iter()
            .filter(|(interface, _)| shown_interface(interface))
    });
    into.fill(
        shown,
        |(interface, rates): (&Interface, Option<NetRates>), item| {
            item.values = NetValues {
                rates: rates.map(|rates| (rates.rx_bytes_per_sec, rates.tx_bytes_per_sec)),
                up: interface.is_up(),
                speed: interface.link_speed,
            };
            let changed = set_str(&mut item.head.key, &interface.stat.name);
            changed | set(&mut item.head.unknown, interface.kind.err())
        },
    );
}

/// A probe value as a [`Reading`]: `Err(None)` when there is none.
fn optional(value: Option<Result<f64, Unavailable>>) -> Reading {
    match value {
        Some(value) => value.map_err(Some),
        None => Err(None),
    }
}

/// A sensor's reading: `Err(None)` when it was not read.
fn reading(sensor: &Sensor) -> Reading {
    optional(sensor.value())
}

/// A sensor's label: the driver's, or `temp` and its number, as its
/// attribute files are named.
fn write_label(into: &mut String, sensor: &Sensor) -> bool {
    if let Some(Ok(label)) = &sensor.label {
        set_str(into, label)
    } else {
        // `temp` and a number of at most ten digits: compared without
        // making the new label.
        let mut digits = [0_u8; 10];
        let mut at = digits.len();
        let mut number = sensor.index;
        loop {
            at -= 1;
            digits[at] = b'0' + u8::try_from(number % 10).unwrap_or(0);
            number /= 10;
            if number == 0 {
                break;
            }
        }
        let number = std::str::from_utf8(&digits[at..]).unwrap_or("");
        if into.strip_prefix("temp") == Some(number) {
            return false;
        }
        into.clear();
        into.push_str("temp");
        into.push_str(number);
        true
    }
}

/// The temperatures of `sensors`, labelled; whether a label changed or one
/// came or went.
fn temperatures(into: &mut Vec<Labelled>, sensors: &[Sensor]) -> bool {
    let temperatures = sensors
        .iter()
        .filter(|sensor| sensor.kind == SensorKind::Temperature);
    fill_vec(into, temperatures, |sensor, entry: &mut Labelled| {
        entry.value = reading(sensor);
        entry.limit = optional(sensor.limit_value());
        write_label(&mut entry.label, sensor)
    })
}

/// Each GPU, from a sample `taken` then.
pub(super) fn gpus(into: &mut Items<GpuValues>, gpus: Result<&[Gpu], Unavailable>, taken: Instant) {
    into.fill(
        gpus.map(<[Gpu]>::iter),
        |gpu, item: &mut Item<GpuValues>| {
            let values = &mut item.values;
            values.busy = match gpu.busy() {
                Some(busy) => busy.map(percent).map_err(Some),
                None => Err(None),
            };
            values.busy_of_clients = gpu.busy_source() == Some(BusySource::Clients);
            values.clock = optional(gpu.core_clock());
            values.vram = match gpu.vram() {
                Some(Ok(vram)) => Ok((vram.used.min(vram.total), vram.total)),
                Some(Err(reason)) => Err(Some(reason)),
                None => Err(None),
            };
            values.asleep = gpu.is_suspended() == Ok(true);
            // A card asleep, or not read yet since it woke, has no values to
            // be held: nothing says how old they are.
            let read_at = gpu.read_at();
            values.read_every = read_at.and(gpu.read_every()).map(seconds);
            values.busy_read_every = gpu.busy_read_at().and(gpu.busy_read_every()).map(seconds);
            values.age = read_at.map(|at| seconds(taken.saturating_duration_since(at)));
            values.waiting = gpu.waits_for_another_gpu();
            values.users.source = gpu.process_vram();
            values.power_limit = optional(gpu.power_limit());
            let mut changed = match gpu.sensors() {
                Ok(sensors) => {
                    values.sensors_why = None;
                    values.power = optional(gpu.power());
                    temperatures(&mut values.temperatures, sensors)
                }
                Err(reason) => {
                    values.sensors_why = Some(reason);
                    values.power = Err(Some(reason));
                    // Its temperatures were not read either: none stays
                    // shown as current.
                    fill_vec(
                        &mut values.temperatures,
                        std::iter::empty::<()>(),
                        |(), _| false,
                    )
                }
            };
            changed |= set_str(&mut item.head.key, gpu.card());
            changed |= set_str(
                &mut item.head.label,
                gpu.driver().ok().flatten().unwrap_or(""),
            );
            changed |= set_str(
                &mut item.head.name,
                gpu.name()
                    .and_then(Result::ok)
                    .map_or("", |name| name.name.as_str()),
            );
            changed |= set_str(
                &mut item.head.slot,
                gpu.pci_slot().ok().flatten().unwrap_or(""),
            );
            changed
                | set_str(
                    &mut item.head.extra,
                    gpu.pci_id().ok().flatten().unwrap_or(""),
                )
        },
    );
}

/// Whether `chip` has temperatures to show, or could not be listed.
fn has_temperatures(chip: &HwmonChip) -> bool {
    chip.sensors().map_or(true, |sensors| {
        sensors
            .iter()
            .any(|sensor| sensor.kind == SensorKind::Temperature)
    })
}

/// Where a row of the Temperatures card comes from.
#[derive(Clone, Copy)]
enum Temperatures<'a> {
    /// A hwmon chip.
    Chip(&'a HwmonChip),
    /// A thermal zone that is no hwmon chip.
    Zone(&'a ThermalZone),
}

/// The sensor chips with temperatures, but the GPUs' own, which their GPU
/// shows; then the thermal zones that are no hwmon chip.
///
/// A thermal zone of a CPU is left out when a hwmon chip measures the CPU:
/// both read the same sensor (`x86_pkg_temp` is the package temperature
/// `coretemp` reads too), and hwmon names its inputs; so every CPU zone is
/// left out once any shown chip measures the CPU. Zones that could not be
/// listed are left out; `/sys/class/thermal` is one directory, readable by
/// everyone, when the kernel has it. When the hwmon chips could not be
/// listed, the card says why, with no zones: which of them a chip also
/// reads is not known then.
pub(super) fn chips(
    into: &mut Items<ChipValues>,
    chips: Result<&[HwmonChip], Unavailable>,
    zones: &[ThermalZone],
    gpus: Result<&[Gpu], Unavailable>,
) {
    let gpus = gpus.unwrap_or_default();
    let is_shown = move |chip: &&HwmonChip| {
        // A GPU's chip is the GPU card's, and is not read for this one
        // (`SensorsReader::sample_leaving`).
        has_temperatures(chip)
            && !chip.parent().is_display()
            && !gpus.iter().any(|gpu| gpu.hwmon_chip() == Some(chip.id()))
    };
    let chip_device = |chip: &HwmonChip| {
        Device::of_chip(
            chip.name().and_then(Result::ok).unwrap_or(""),
            chip.parent(),
        )
    };
    let hwmon_has_cpu = chips.is_ok_and(|chips| {
        chips
            .iter()
            .filter(is_shown)
            .any(|chip| chip_device(chip) == Device::Cpu)
    });
    let zones = zones.iter().filter(move |zone| {
        let of_cpu = zone
            .kind()
            .is_ok_and(|kind| Device::of_zone(kind) == Device::Cpu);
        !zone.in_hwmon() && (!of_cpu || !hwmon_has_cpu)
    });
    let shown = chips.map(|chips| {
        chips
            .iter()
            .filter(is_shown)
            .map(Temperatures::Chip)
            .chain(zones.map(Temperatures::Zone))
    });
    into.fill(shown, |source, item: &mut Item<ChipValues>| match source {
        Temperatures::Chip(chip) => fill_chip(chip, chip_device(chip), item),
        Temperatures::Zone(zone) => fill_zone(zone, item),
    });
}

/// A duration in whole seconds, rounded to the nearest.
fn seconds(duration: Duration) -> u32 {
    let rounded = duration + Duration::from_millis(500);
    u32::try_from(rounded.as_secs()).unwrap_or(u32::MAX)
}

/// A hwmon chip's row, of a chip that measures `device`.
fn fill_chip(chip: &HwmonChip, device: Device, item: &mut Item<ChipValues>) -> bool {
    let values = &mut item.values;
    let mut changed = match chip.sensors() {
        Ok(sensors) => {
            values.sensors_why = None;
            temperatures(&mut values.temperatures, sensors)
        }
        Err(reason) => {
            values.sensors_why = Some(reason);
            fill_vec(
                &mut values.temperatures,
                std::iter::empty::<()>(),
                |(), _| false,
            )
        }
    };
    changed |= set_str(&mut item.head.key, chip.id());
    changed |= set(&mut values.device, device);
    changed |= set_joined(&mut item.head.name, chip.disks().unwrap_or_default());
    changed
        | set_str(
            &mut item.head.label,
            chip.name().and_then(Result::ok).unwrap_or(""),
        )
}

/// A thermal zone's row: one temperature, labelled by its zone's type.
fn fill_zone(zone: &ThermalZone, item: &mut Item<ChipValues>) -> bool {
    let values = &mut item.values;
    values.sensors_why = None;
    let kind = zone.kind().unwrap_or("");
    let mut changed = temperatures(
        &mut values.temperatures,
        std::slice::from_ref(zone.sensor()),
    );
    changed |= set_str(&mut item.head.key, zone.id());
    changed |= set(&mut values.device, Device::of_zone(kind));
    changed |= set_joined::<&str>(&mut item.head.name, &[]);
    changed | set_str(&mut item.head.label, kind)
}
