//! Reading a resolved sensor's number out of a sample: by its slot alone,
//! with no name compared and nothing looked up or allocated.
//!
//! Each value is in the unit the cards show it in: bytes and operations a
//! second, percent for a busy share, megabits a second for a link speed,
//! hertz, bytes and watts for a GPU. A value that could not be read is
//! `NaN`, as the stock histories push a gap.

use rinchmon_probe::disk::DiskRates;
use rinchmon_probe::names::{Class, Present, Quantity};
use rinchmon_probe::net::{Interface, NetRates};
use rinchmon_probe::sampler::Sample;

use crate::frame::{GpuValues, Items, bytes};

use super::layout::Slot;

/// The number at `slot` in `sample`; a GPU's from `gpus`, the frame's
/// GPUs as the GPU cards show them, filled from the same sample.
pub(super) fn read(slot: Slot, sample: &Sample<'_>, gpus: &Items<GpuValues>) -> f64 {
    let value = match slot {
        Slot::Item { index, quantity } => item(index, quantity, sample, gpus),
        Slot::Total(quantity) => total(quantity, sample),
        Slot::Absent(_) | Slot::Unlisted(_) => None,
    };
    value.unwrap_or(f64::NAN)
}

/// `quantity` of the device at `index` of its class.
fn item(
    index: usize,
    quantity: Quantity,
    sample: &Sample<'_>,
    gpus: &Items<GpuValues>,
) -> Option<f64> {
    match quantity.class() {
        Class::Disk => {
            let (_, rates) = sample.disks.ok()?.get(index)?;
            disk(rates?, quantity)
        }
        Class::Net => {
            let (interface, rates) = sample.interfaces.ok()?.get(index)?;
            net(interface, rates, quantity)
        }
        Class::Gpu => {
            // A layout kept while the GPUs cannot be listed reads nothing.
            sample.gpus.ok()?;
            gpu(&gpus.list.get(index)?.values, quantity)
        }
    }
}

/// `quantity` of a disk whose rates are `rates`.
fn disk(rates: DiskRates, quantity: Quantity) -> Option<f64> {
    match quantity {
        Quantity::DiskReadRate => Some(rates.read_bytes_per_sec),
        Quantity::DiskWriteRate => Some(rates.written_bytes_per_sec),
        Quantity::DiskReads => Some(rates.reads_per_sec),
        Quantity::DiskWrites => Some(rates.writes_per_sec),
        Quantity::DiskBusy => Some(f64::from(rates.utilisation) * 100.0),
        Quantity::DiskQueue => Some(f64::from(rates.queue_depth)),
        _ => None,
    }
}

/// `quantity` of `interface`, whose rates are `rates`.
fn net(interface: &Interface, rates: Option<NetRates>, quantity: Quantity) -> Option<f64> {
    if quantity == Quantity::NetLinkSpeed {
        return match interface.link_speed {
            Some(Ok(speed)) => Some(f64::from(speed)),
            Some(Err(_)) | None => None,
        };
    }
    let rates = rates?;
    match quantity {
        Quantity::NetRxRate => Some(rates.rx_bytes_per_sec),
        Quantity::NetTxRate => Some(rates.tx_bytes_per_sec),
        Quantity::NetRxPackets => Some(rates.rx_packets_per_sec),
        Quantity::NetTxPackets => Some(rates.tx_packets_per_sec),
        Quantity::NetErrors => Some(count(rates.errors)),
        Quantity::NetDrops => Some(count(rates.drops)),
        _ => None,
    }
}

/// `quantity` of a GPU, as its card shows it.
fn gpu(values: &GpuValues, quantity: Quantity) -> Option<f64> {
    match quantity {
        Quantity::GpuBusy => values.busy.ok(),
        Quantity::GpuClock => values.clock.ok(),
        Quantity::GpuVramUsed => values.vram.ok().map(|(used, _)| bytes(used)),
        Quantity::GpuVramTotal => values.vram.ok().map(|(_, total)| bytes(total)),
        Quantity::GpuPower => values.power.ok(),
        Quantity::GpuPowerLimit => values.power_limit.ok(),
        _ => None,
    }
}

/// `quantity` summed over the devices its class's totals take
/// ([`Class::totals`]) that have a rate; `None` when none has, as the
/// Disks and Network cards total.
fn total(quantity: Quantity, sample: &Sample<'_>) -> Option<f64> {
    let filter = quantity.class().totals()?;
    let sum = |sum: f64, value: f64| sum + value;
    match quantity.class() {
        Class::Disk => sample
            .disks
            .ok()?
            .iter()
            .filter(|(disk, _)| filter.admits(Present::disk(disk).kind))
            .filter_map(|(_, rates)| disk(rates?, quantity))
            .reduce(sum),
        Class::Net => sample
            .interfaces
            .ok()?
            .iter()
            .filter(|(interface, _)| filter.admits(Present::interface(interface).kind))
            .filter_map(|(interface, rates)| net(interface, Some(rates?), quantity))
            .reduce(sum),
        Class::Gpu => None,
    }
}

/// A count as a value to draw or write.
#[expect(
    clippy::cast_precision_loss,
    reason = "a count of packets in one interval is far below f64's 2^53 exact range"
)]
fn count(count: u64) -> f64 {
    count as f64
}
