//! What a widget calls a sensor, the unit its values are written in, and
//! what it says of one whose device is missing.

use std::fmt;

use rinchmon_probe::names::{Class, Quantity};

use super::options::ShowName;
use crate::custom::{Sensor, State};
use crate::graph::Unit;

/// The unit `quantity`'s values are written in, as the probe's readings
/// give them to the readings ([`crate::custom`]).
#[must_use]
pub const fn unit(quantity: Quantity) -> Unit {
    match quantity {
        Quantity::DiskReadRate
        | Quantity::DiskWriteRate
        | Quantity::NetRxRate
        | Quantity::NetTxRate => Unit::BytesPerSecond,
        Quantity::DiskReads
        | Quantity::DiskWrites
        | Quantity::NetRxPackets
        | Quantity::NetTxPackets => Unit::PerSecond,
        Quantity::DiskBusy | Quantity::GpuBusy => Unit::Percent,
        Quantity::DiskQueue | Quantity::NetErrors | Quantity::NetDrops => Unit::Plain,
        Quantity::NetLinkSpeed => Unit::Megabits,
        Quantity::GpuClock => Unit::Hertz,
        Quantity::GpuVramUsed | Quantity::GpuVramTotal => Unit::Bytes,
        Quantity::GpuPower | Quantity::GpuPowerLimit => Unit::Watts,
    }
}

/// What `quantity` is called beside a device's name.
#[must_use]
pub const fn noun(quantity: Quantity) -> &'static str {
    match quantity {
        Quantity::DiskReadRate => "read",
        Quantity::DiskWriteRate => "write",
        Quantity::DiskReads => "reads",
        Quantity::DiskWrites => "writes",
        Quantity::DiskBusy | Quantity::GpuBusy => "busy",
        Quantity::DiskQueue => "queue",
        Quantity::NetRxRate => "received",
        Quantity::NetTxRate => "sent",
        Quantity::NetRxPackets => "packets in",
        Quantity::NetTxPackets => "packets out",
        Quantity::NetErrors => "errors",
        Quantity::NetDrops => "drops",
        Quantity::NetLinkSpeed => "link speed",
        Quantity::GpuClock => "clock",
        Quantity::GpuVramUsed => "VRAM used",
        Quantity::GpuVramTotal => "VRAM",
        Quantity::GpuPower => "power",
        Quantity::GpuPowerLimit => "power limit",
    }
}

/// A sensor's latest value in its unit, or a dash when it has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading(pub f64, pub Unit);

impl Reading {
    /// `sensor`'s latest value, in its quantity's unit.
    #[must_use]
    pub fn of(sensor: Sensor<'_>) -> Self {
        Self(sensor.value(), unit(sensor.quantity()))
    }
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A value that is not finite is written as a dash.
        self.1.show(self.0).fmt(f)
    }
}

/// What a widget of `quantity` alone is headed: its noun, with a capital.
#[must_use]
pub fn caption(quantity: Quantity) -> String {
    let noun = noun(quantity);
    let mut chars = noun.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What a class's total is called.
const fn all_of(class: Class) -> &'static str {
    match class {
        Class::Disk => "All disks",
        Class::Net => "All interfaces",
        Class::Gpu => "All GPUs",
    }
}

/// What a class's devices are called when they could not be listed.
const fn plural(class: Class) -> &'static str {
    match class {
        Class::Disk => "disks",
        Class::Net => "network interfaces",
        Class::Gpu => "GPUs",
    }
}

/// Whether a sensor's device is there, as a widget says it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Presence {
    /// Its device is there, or it is a total.
    Here,
    /// Its device is not present: the dimmed note shown in place of its
    /// values, such as "Samsung SSD 980 1TB (was nvme1n1): not present".
    Gone(String),
    /// Its class could not be listed, so whether its device is there is
    /// not known: why, as its dash's tooltip.
    Unknown(String),
}

/// A sensor as a widget names it: made when its layout is resolved, never
/// on a sample.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Described {
    /// What it is called: its device's name or model, or its class's
    /// total, with what it follows after it when `with_noun` was asked.
    pub name: String,
    /// The device's model, or the driver's name, for a tooltip; empty when
    /// there is none.
    pub model: String,
    /// Whether its device is there.
    pub presence: Presence,
}

/// How `sensor` is named on a widget that `show`s devices so, with what it
/// follows after the name when `with_noun` (a widget of several
/// quantities).
#[must_use]
pub fn describe(sensor: Sensor<'_>, show: ShowName, with_noun: bool) -> Described {
    let quantity = sensor.quantity();
    let state = sensor.state();
    let seen = sensor.seen();
    let model = seen.map(|seen| seen.label.clone()).unwrap_or_default();
    let mut name = match (state, seen) {
        (State::Total, _) => all_of(quantity.class()).to_owned(),
        (_, Some(seen)) if show == ShowName::Model && !seen.label.is_empty() => seen.label.clone(),
        (_, Some(seen)) => seen.name.clone(),
        (_, None) => sensor.key().map(ToString::to_string).unwrap_or_default(),
    };
    if with_noun {
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(noun(quantity));
    }
    let presence = match state {
        State::Present | State::Total => Presence::Here,
        State::Unlisted => Presence::Unknown(format!(
            "The {} could not be listed",
            plural(quantity.class())
        )),
        State::NotPresent {
            last_seen,
            collision,
        } => {
            let mut note = match last_seen {
                Some(seen) if !seen.label.is_empty() => {
                    format!("{} (was {})", seen.label, seen.name)
                }
                Some(seen) => seen.name.clone(),
                None => sensor.key().map(ToString::to_string).unwrap_or_default(),
            };
            note.push_str(": not present");
            if let Some(collision) = collision {
                note.push_str("; ");
                note.push_str(&collision.to_string());
            }
            Presence::Gone(note)
        }
    };
    Described {
        name,
        model,
        presence,
    }
}
