//! Thermal zones from `/sys/class/thermal`: the temperatures the kernel's
//! thermal framework manages, which on many boards (ARM ones above all) are
//! the only CPU temperature there is.
//!
//! The kernel documents the class in
//! `Documentation/ABI/testing/sysfs-class-thermal` and
//! `Documentation/driver-api/thermal/sysfs-api.rst`: each zone is a
//! `thermal_zoneN` directory whose `type` names it and whose `temp` is its
//! temperature in millidegrees Celsius; its trip points are
//! `trip_point_N_type` (`critical`, `hot`, `passive`, `active`) and
//! `trip_point_N_temp`.
//!
//! Many zones are also hwmon chips. The thermal core registers one hwmon
//! device for all its zones of the same type, as a child of the first of
//! them (`thermal_add_hwmon_sysfs` in `drivers/thermal/thermal_hwmon.c`),
//! unless the zone's driver asks for none (`no_hwmon`), as every zone from
//! a device tree does (`thermal_of_parameters_init` in
//! `drivers/thermal/thermal_of.c`) until its driver adds the hwmon device
//! itself, and as `x86_pkg_temp_thermal` does. [`ThermalZone::in_hwmon`]
//! says which zones are, so that what reads both does not count one sensor
//! twice.

use std::path::PathBuf;

use crate::error::{ProbeError, Unavailable};
use crate::sensors::{LimitKind, Sensor, SensorKind, SensorLimit};
use crate::source::Source;
use crate::sysfs;

/// The prefix of a zone's directory; the class also lists cooling devices.
const ZONE_PREFIX: &str = "thermal_zone";

/// One thermal zone: a temperature the kernel's thermal framework manages.
#[derive(Debug, Clone)]
pub struct ThermalZone {
    id: String,
    kind: Result<String, Unavailable>,
    in_hwmon: bool,
    temp: PathBuf,
    sensor: Sensor,
}

impl ThermalZone {
    /// The kernel's name for the zone's directory (`thermal_zone0`).
    /// Numbers are handed out as drivers load, so they can differ from one
    /// boot to the next.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The zone's `type`, which its driver gives it (`acpitz`,
    /// `x86_pkg_temp`, or for a zone from a device tree, the name of its
    /// node there, such as `cpu-thermal`), read when it was found.
    ///
    /// # Errors
    ///
    /// Why the file could not be read, or that it was empty.
    pub fn kind(&self) -> Result<&str, Unavailable> {
        self.kind.as_deref().map_err(|error| *error)
    }

    /// Whether the zone is also a hwmon chip's temperature: whether the
    /// thermal core made a hwmon device for zones of its type. That device
    /// is a child of the first such zone's directory, and holds the
    /// temperature of every zone of the type.
    #[must_use]
    pub fn in_hwmon(&self) -> bool {
        self.in_hwmon
    }

    /// The zone's temperature, as a sensor: its reading at the last
    /// sample, and its critical trip point, if it has one, as its limit.
    /// Its label is the zone's [`kind`](Self::kind).
    #[must_use]
    pub fn sensor(&self) -> &Sensor {
        &self.sensor
    }
}

/// Reads every thermal zone's temperature on each [`sample`](Self::sample).
///
/// The zones, their types and their critical trip points are found on the
/// first sample and kept: a steady sample reads only each `temp`, into one
/// reused buffer, and allocates nothing. Zones come and go only when
/// drivers load or unload; call [`rescan`](Self::rescan) to find them
/// again.
///
/// A zone's driver may read its sensor over a slow bus, so take a sample
/// off the UI thread, as for [`SensorsReader`](crate::sensors::SensorsReader).
#[derive(Debug)]
pub struct ThermalReader {
    dir: PathBuf,
    buf: String,
    zones: Vec<ThermalZone>,
    scanned: bool,
}

impl ThermalReader {
    /// A reader of `source`'s `sys/class/thermal`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            dir: source.sys_path("class/thermal"),
            buf: String::new(),
            zones: Vec::new(),
            scanned: false,
        }
    }

    /// Finds the zones again; the next sample reads them. A kernel built
    /// without the thermal framework has no class directory, and no zones.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory exists but cannot be
    /// listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.zones.clear();
        let mut with_hwmon = Vec::new();
        for id in sysfs::list_dir(&self.dir)? {
            if !is_numbered(&id, ZONE_PREFIX) {
                continue;
            }
            let dir = self.dir.join(&id);
            let kind = sysfs::read_text(&dir.join("type"))
                .unwrap_or(Err(Unavailable::Malformed { line: 1 }));
            // A zone's entries can be listed only by listing its directory;
            // one that cannot be is a zone with no hwmon device and no
            // trip points known.
            let entries = sysfs::list_dir(&dir).unwrap_or_default();
            if let Ok(kind) = &kind
                && entries.iter().any(|entry| is_numbered(entry, "hwmon"))
            {
                with_hwmon.push(kind.clone());
            }
            let limit = critical_trip(&dir, &entries, &mut self.buf);
            self.zones.push(ThermalZone {
                temp: dir.join("temp"),
                sensor: Sensor {
                    kind: SensorKind::Temperature,
                    index: 1,
                    label: Some(kind.clone()),
                    raw: None,
                    limit,
                },
                kind,
                in_hwmon: false,
                id,
            });
        }
        for zone in &mut self.zones {
            zone.in_hwmon = zone
                .kind
                .as_ref()
                .is_ok_and(|kind| with_hwmon.contains(kind));
        }
        self.scanned = true;
        Ok(())
    }

    /// Reads every zone's temperature now. A zone whose `temp` cannot be
    /// read or parsed is [`Unavailable`] (a disabled zone, or one whose
    /// device is not up, fails its read); the rest are read as usual.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample.
    pub fn sample(&mut self) -> Result<&[ThermalZone], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        for zone in &mut self.zones {
            zone.sensor.raw = Some(sysfs::read_value(&zone.temp, &mut self.buf));
        }
        Ok(&self.zones)
    }
}

/// Whether `name` is `prefix` and a number (`thermal_zone3`, `hwmon3`).
fn is_numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|number| number.parse::<u32>().is_ok())
}

/// The zone's critical trip point, from its `trip_point_N_type` and
/// `trip_point_N_temp` among `entries`: the first whose type is
/// `critical`, where the kernel shuts the system down. A trip point at or
/// below 0 °C is one left unset (the kernel's `THERMAL_TEMP_INVALID` is
/// -274 000), and no limit. `None` when the zone has no critical trip.
fn critical_trip(
    dir: &std::path::Path,
    entries: &[String],
    buf: &mut String,
) -> Option<SensorLimit> {
    let critical = entries.iter().find(|entry| {
        entry.starts_with("trip_point_")
            && entry.ends_with("_type")
            && sysfs::read_attr(&dir.join(entry), buf).is_ok()
            && buf.trim() == "critical"
    })?;
    let temp = dir.join(critical.replace("_type", "_temp"));
    let raw = sysfs::read_value::<i64>(&temp, buf);
    if matches!(raw, Ok(raw) if raw <= 0) {
        return None;
    }
    Some(SensorLimit {
        kind: LimitKind::Critical,
        raw: Some(raw),
    })
}

#[cfg(test)]
#[path = "thermal_tests.rs"]
mod tests;
