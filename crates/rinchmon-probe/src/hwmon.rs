//! One hwmon chip's inputs: found once from its directory, then read on
//! every sample. The sensors collector reads every chip this way, and the
//! GPU collector reads its card's chip.

use std::path::{Path, PathBuf};

use crate::error::Unavailable;
use crate::sensors::{LimitKind, Sensor, SensorKind, SensorLimit};
use crate::sysfs;

/// A chip's inputs and where to read them.
#[derive(Debug, Clone)]
pub(crate) struct HwmonInputs {
    /// The device's `power/runtime_status`.
    runtime_status: PathBuf,
    /// Whether the device was runtime suspended at the last sample.
    suspended: Result<bool, Unavailable>,
    /// Whether the chip's directory could be listed when it was found.
    listed: Result<(), Unavailable>,
    sensors: Vec<Sensor>,
    /// Each sensor's value file, in the same order as `sensors`.
    paths: Vec<PathBuf>,
    /// Each sensor's limit file, when the driver writes one, in the same
    /// order as `sensors`.
    limit_paths: Vec<Option<PathBuf>>,
}

/// What the NVM Express hwmon driver writes for a temperature threshold
/// the drive leaves unset: `0xFFFF` kelvin, in millidegrees Celsius
/// (65 261.85 °C). Both of the capture machine's drives report it as the
/// `temp*_max` of their extra sensors.
const NVME_UNSET_THRESHOLD: i64 = 65_535_000 - 273_150;

/// Which file holds the limit of the input `{prefix}{index}`, given the
/// chip's attribute names: its critical limit, or else its maximum. `None`
/// when the driver writes neither.
fn limit_file(names: &[String], prefix: &str, index: u32) -> Option<(LimitKind, String)> {
    [(LimitKind::Critical, "crit"), (LimitKind::Max, "max")]
        .into_iter()
        .map(|(kind, suffix)| (kind, format!("{prefix}{index}_{suffix}")))
        .find(|(_, name)| names.contains(name))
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
    /// Finds the inputs of the chip in `dir`, with their labels and which
    /// limit each has.
    ///
    /// When an input has both an `_input` and an `_average` file, the
    /// reading now is used. A directory that cannot be listed gives a chip
    /// with no inputs, whose sensors are unavailable.
    pub(crate) fn discover(dir: &Path) -> Self {
        let listing = sysfs::list_dir(dir).map_err(|error| Unavailable::from(&error));
        let listed = listing.as_ref().map(drop).map_err(|error| *error);
        let names = listing.unwrap_or_default();
        let mut found: Vec<(SensorKind, u32, ValueFile, &str)> = names
            .iter()
            .filter_map(|name| {
                let (kind, index, file) = parse_input_name(name)?;
                Some((kind, index, file, name.as_str()))
            })
            .collect();
        found.sort_by_key(|input| (input.0, input.1, input.2));
        found.dedup_by_key(|input| (input.0, input.1));
        let mut inputs = Self {
            runtime_status: dir.join("device/power/runtime_status"),
            suspended: Ok(false),
            listed,
            sensors: Vec::with_capacity(found.len()),
            paths: Vec::with_capacity(found.len()),
            limit_paths: Vec::with_capacity(found.len()),
        };
        for (kind, index, _, name) in found {
            let label = sysfs::read_text(&dir.join(format!("{}{index}_label", kind.prefix())));
            let limit = limit_file(&names, kind.prefix(), index);
            inputs.sensors.push(Sensor {
                kind,
                index,
                label,
                raw: None,
                limit: limit
                    .as_ref()
                    .map(|&(kind, _)| SensorLimit { kind, raw: None }),
            });
            inputs.paths.push(dir.join(name));
            inputs
                .limit_paths
                .push(limit.map(|(_, file)| dir.join(file)));
        }
        inputs
    }

    /// A chip with no inputs, for a device that has no hwmon chip, or whose
    /// chips could not be listed (`listed`).
    pub(crate) fn empty(listed: Result<(), Unavailable>) -> Self {
        Self {
            runtime_status: PathBuf::new(),
            suspended: Ok(false),
            listed,
            sensors: Vec::new(),
            paths: Vec::new(),
            limit_paths: Vec::new(),
        }
    }

    /// Whether the chip's device was runtime suspended at the last sample,
    /// or why that could not be read.
    pub(crate) fn is_suspended(&self) -> Result<bool, Unavailable> {
        self.suspended
    }

    /// The inputs, with the values the last [`sample`](Self::sample) read,
    /// or why the chip's directory could not be listed.
    pub(crate) fn sensors(&self) -> Result<&[Sensor], Unavailable> {
        self.listed.map(|()| self.sensors.as_slice())
    }

    /// Reads whether the chip's device is suspended, then its inputs as
    /// [`sample_awake`](Self::sample_awake) does.
    pub(crate) fn sample(&mut self, buf: &mut String) {
        let suspended = sysfs::is_suspended(&self.runtime_status, buf);
        self.sample_awake(suspended, buf);
    }

    /// Reads every input's value now, given whether the chip's device is
    /// `suspended`, as read by whoever owns the device (a GPU reads its own
    /// power state, which is its chip's too).
    ///
    /// A chip whose device is runtime suspended, or cannot say whether it
    /// is, is not read (that would wake it): its inputs have no value. An
    /// input whose file cannot be read or parsed is unavailable; the other
    /// inputs are read as usual.
    ///
    /// Limits are set by the driver or the device and almost never change,
    /// so each is read on the first sample the chip is awake for, and kept
    /// until the chip is found again; one that could not be read is tried
    /// again on each sample after.
    pub(crate) fn sample_awake(&mut self, suspended: Result<bool, Unavailable>, buf: &mut String) {
        self.suspended = suspended;
        let awake = suspended == Ok(false);
        let sensors = self.sensors.iter_mut();
        for ((sensor, path), limit_path) in sensors.zip(&self.paths).zip(&self.limit_paths) {
            sensor.raw = awake.then(|| sysfs::read_value(path, buf));
            if awake && let (Some(limit), Some(limit_path)) = (&mut sensor.limit, limit_path) {
                if !matches!(limit.raw, Some(Ok(_))) {
                    limit.raw = Some(sysfs::read_value(limit_path, buf));
                }
                let unset = sensor.kind == SensorKind::Temperature
                    && limit.raw == Some(Ok(NVME_UNSET_THRESHOLD));
                if unset {
                    sensor.limit = None;
                }
            }
        }
    }
}
