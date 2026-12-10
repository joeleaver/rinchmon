//! One hwmon chip's inputs: found once from its directory, then read on
//! every sample. The sensors collector reads every chip this way, and the
//! GPU collector reads its card's chip.

use std::path::{Path, PathBuf};

use crate::error::ProbeError;
use crate::sensors::{Sensor, SensorKind};
use crate::sysfs;

/// A chip's inputs and where to read them.
#[derive(Debug, Clone, Default)]
pub(crate) struct HwmonInputs {
    /// The device's `power/runtime_status`.
    runtime_status: PathBuf,
    sensors: Vec<Sensor>,
    /// Each sensor's value file, in the same order as `sensors`.
    paths: Vec<PathBuf>,
}

/// Which file of an input holds its value: `_input` is the reading now,
/// `_average` an average the chip keeps (some chips have only that for
/// power).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ValueFile {
    Input,
    Average,
}

/// What an attribute file name says: `temp2_input` is the second
/// temperature's reading. `None` for every other attribute (labels, limits,
/// alarms, controls).
pub(crate) fn parse_input_name(name: &str) -> Option<(SensorKind, u32, ValueFile)> {
    let (stem, file) = if let Some(stem) = name.strip_suffix("_input") {
        (stem, ValueFile::Input)
    } else {
        (name.strip_suffix("_average")?, ValueFile::Average)
    };
    let digits = stem.trim_start_matches(|c: char| c.is_ascii_lowercase());
    let kind = SensorKind::from_prefix(&stem[..stem.len() - digits.len()])?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((kind, digits.parse().ok()?, file))
}

impl HwmonInputs {
    /// Finds the inputs of the chip in `dir`, with their labels.
    ///
    /// When an input has both an `_input` and an `_average` file, the
    /// reading now is used.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `dir` exists but cannot be listed.
    pub(crate) fn discover(dir: &Path) -> Result<Self, ProbeError> {
        let mut found: Vec<(SensorKind, u32, ValueFile, String)> = sysfs::list_dir(dir)?
            .into_iter()
            .filter_map(|name| {
                let (kind, index, file) = parse_input_name(&name)?;
                Some((kind, index, file, name))
            })
            .collect();
        found.sort_by_key(|input| (input.0, input.1, input.2));
        found.dedup_by_key(|input| (input.0, input.1));
        let mut inputs = Self {
            runtime_status: dir.join("device/power/runtime_status"),
            sensors: Vec::with_capacity(found.len()),
            paths: Vec::with_capacity(found.len()),
        };
        for (kind, index, _, name) in found {
            let label = sysfs::read_text(&dir.join(format!("{}{index}_label", kind.prefix())));
            inputs.sensors.push(Sensor {
                kind,
                index,
                label,
                raw: None,
            });
            inputs.paths.push(dir.join(name));
        }
        Ok(inputs)
    }

    /// The inputs, with the values the last [`sample`](Self::sample) read.
    pub(crate) fn sensors(&self) -> &[Sensor] {
        &self.sensors
    }

    /// Reads every input's value now, into the sensors.
    ///
    /// A chip whose device is runtime suspended is not read (that would wake
    /// it): its inputs have no value. So does an input whose file cannot be
    /// read now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Parse`] when an input holds something other than a
    /// number.
    pub(crate) fn sample(&mut self, buf: &mut String) -> Result<(), ProbeError> {
        if sysfs::is_suspended(&self.runtime_status, buf) {
            self.clear();
            return Ok(());
        }
        for (sensor, path) in self.sensors.iter_mut().zip(&self.paths) {
            sensor.raw = sysfs::read_value(path, buf)?;
        }
        Ok(())
    }

    /// Forgets every value, for a device left alone while it sleeps.
    pub(crate) fn clear(&mut self) {
        for sensor in &mut self.sensors {
            sensor.raw = None;
        }
    }
}
