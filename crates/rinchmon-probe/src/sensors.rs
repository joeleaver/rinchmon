//! Hardware sensors from `/sys/class/hwmon`: each chip's temperatures, fans,
//! voltages, power and clocks, with the labels the driver gives them.

use std::path::PathBuf;

pub use crate::chip_parent::ChipParent;
use crate::chip_parent::disks_of;
use crate::error::{ProbeError, Unavailable};
use crate::hwmon::HwmonInputs;
use crate::source::Source;
use crate::sysfs;

/// What a sensor measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SensorKind {
    /// A temperature (`temp*`), in degrees Celsius.
    Temperature,
    /// A fan's speed (`fan*`), in revolutions a minute.
    Fan,
    /// A voltage (`in*`), in volts.
    Voltage,
    /// Power drawn (`power*`), in watts.
    Power,
    /// A clock (`freq*`), in hertz. GPUs report their core and memory
    /// clocks this way.
    Frequency,
}

impl SensorKind {
    /// The kind whose attribute files start with `prefix`.
    pub(crate) fn from_prefix(prefix: &str) -> Option<Self> {
        Some(match prefix {
            "temp" => Self::Temperature,
            "fan" => Self::Fan,
            "in" => Self::Voltage,
            "power" => Self::Power,
            "freq" => Self::Frequency,
            _ => return None,
        })
    }

    /// The start of this kind's attribute file names.
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Temperature => "temp",
            Self::Fan => "fan",
            Self::Voltage => "in",
            Self::Power => "power",
            Self::Frequency => "freq",
        }
    }

    /// How many of the kernel's units make one of the unit this kind is
    /// reported in: the kernel writes millidegrees, millivolts and
    /// microwatts.
    fn units_per_value(self) -> f64 {
        match self {
            Self::Temperature | Self::Voltage => 1_000.0,
            Self::Power => 1_000_000.0,
            Self::Fan | Self::Frequency => 1.0,
        }
    }
}

/// Which of the driver's limits a sensor's [`SensorLimit`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// Its critical limit (`temp1_crit`): where the hardware protects
    /// itself, by throttling or shutting down.
    Critical,
    /// Its maximum (`temp1_max`, `fan1_max`), used when the driver gives no
    /// critical limit: for a temperature, the drive's or module's warning
    /// threshold; for a fan, its top speed.
    Max,
}

/// A limit the driver reports for a sensor, in the same units as its
/// reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorLimit {
    /// Which limit it is.
    pub kind: LimitKind,
    /// The limit in the kernel's units, or why its file could not be read
    /// or parsed. `None` until the chip has been awake for a sample: limits
    /// are read once, without waking a sleeping device.
    pub raw: Option<Result<i64, Unavailable>>,
}

/// One sensor input of a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sensor {
    /// What it measures.
    pub kind: SensorKind,
    /// The driver's number for it among those of its kind (the `2` of
    /// `temp2_input`). Voltages count from 0, the rest from 1.
    pub index: u32,
    /// The driver's name for it (`edge`, `Tctl`, `Composite`), read when
    /// the chip was found (and kept, failed or not, until the next
    /// [`rescan`](SensorsReader::rescan)): `None` when the driver gives none.
    pub label: Option<Result<String, Unavailable>>,
    /// The reading in the kernel's units (see [`value`](Self::value)) at
    /// the last sample, or why its file could not be read or parsed. `None`
    /// when it was not read: its chip's device was asleep, or could not say
    /// whether it was, and was left alone (see [`HwmonChip::is_suspended`],
    /// or for a GPU's sensors [`Gpu::is_suspended`](crate::gpu::Gpu::is_suspended)).
    pub raw: Option<Result<i64, Unavailable>>,
    /// The sensor's own limit: its critical limit (`_crit`), or else its
    /// maximum (`_max`), when the critical limit is missing or unset.
    /// `None` when the driver reports neither, or only temperature limits
    /// the device leaves unset (an NVM Express drive's 65 261.85 °C, or a
    /// Super I/O chip's 0 °C): nothing is guessed in its place.
    pub limit: Option<SensorLimit>,
}

impl Sensor {
    /// The reading in the unit its [`kind`](Self::kind) names: degrees
    /// Celsius, revolutions a minute, volts, watts or hertz.
    /// As [`raw`](Self::raw) says, `None` when it was not read.
    #[must_use]
    pub fn value(&self) -> Option<Result<f64, Unavailable>> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "sensor readings are far below f64's 2^53 exact range"
        )]
        let value = self
            .raw
            .map(|raw| raw.map(|raw| raw as f64 / self.kind.units_per_value()));
        value
    }

    /// Its [`limit`](Self::limit) in the unit its reading is in. `None`
    /// when it has none, or the limit has not been read yet.
    #[must_use]
    pub fn limit_value(&self) -> Option<Result<f64, Unavailable>> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "sensor limits are far below f64's 2^53 exact range"
        )]
        let value = self
            .limit?
            .raw
            .map(|raw| raw.map(|raw| raw as f64 / self.kind.units_per_value()));
        value
    }
}

/// One hwmon chip: a driver's set of sensors.
#[derive(Debug, Clone)]
pub struct HwmonChip {
    id: String,
    name: Option<Result<String, Unavailable>>,
    parent: ChipParent,
    disks: Result<Vec<String>, Unavailable>,
    inputs: HwmonInputs,
}

impl HwmonChip {
    /// The kernel's name for the chip's directory (`hwmon3`). Numbers are
    /// handed out as drivers load, so they can differ from one boot to the
    /// next.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The driver's name for the chip (`k10temp`, `nvme`, `amdgpu`), read
    /// when it was found: `None` when it has none.
    #[must_use]
    pub fn name(&self) -> Option<Result<&str, Unavailable>> {
        self.name
            .as_ref()
            .map(|name| name.as_deref().map_err(|error| *error))
    }

    /// The device its sensors are on, read when it was found.
    #[must_use]
    pub fn parent(&self) -> &ChipParent {
        &self.parent
    }

    /// The disks of the drive it is on, by their block device names
    /// (`nvme0n1`, `sda`), read when it was found: empty for a chip that is
    /// not on a drive (see [`ChipParent`]), or whose drive lists no disk
    /// the kernel can name.
    ///
    /// # Errors
    ///
    /// Why the drive's directory could not be listed.
    pub fn disks(&self) -> Result<&[String], Unavailable> {
        self.disks.as_deref().map_err(|error| *error)
    }

    /// Its sensors, temperatures first, then fans, voltages, power and
    /// clocks, each kind in the driver's order; or why the chip's directory
    /// could not be listed when it was found.
    ///
    /// # Errors
    ///
    /// The [`Unavailable`] from listing the chip's directory.
    pub fn sensors(&self) -> Result<&[Sensor], Unavailable> {
        self.inputs.sensors()
    }

    /// Whether the chip's device was runtime suspended at the last sample,
    /// and so left alone: its sensors were not read.
    ///
    /// # Errors
    ///
    /// Why its `power/runtime_status` could not be read. A chip that cannot
    /// say is left alone too, so as not to wake it.
    pub fn is_suspended(&self) -> Result<bool, Unavailable> {
        self.inputs.is_suspended()
    }
}

/// Reads every hwmon chip's sensors on each [`sample`](Self::sample).
///
/// The chips and their inputs are found on the first sample and kept: a
/// steady sample reads only the value files, into one reused buffer, and
/// allocates nothing. Chips come and go only when drivers load or unload;
/// call [`rescan`](Self::rescan) to find them again.
///
/// Some chips are slow to answer, though cheap in CPU: each NVM Express
/// temperature read sends the drive a command (2 to 3 ms here), and memory
/// modules' `spd5118` sensors are read over the system management bus
/// (about 1.5 ms). A sample can block for tens of milliseconds, so take it
/// off the UI thread.
///
/// A GPU's own chip is listed here too, as well as by
/// [`GpuReader`](crate::gpu::GpuReader).
#[derive(Debug)]
pub struct SensorsReader {
    dir: PathBuf,
    /// `sys/class/nvme-subsystem`, where multipath NVM Express disks are.
    nvme_subsystems: PathBuf,
    buf: String,
    chips: Vec<HwmonChip>,
    scanned: bool,
}

impl SensorsReader {
    /// A reader of `source`'s `sys/class/hwmon`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            dir: source.sys_path("class/hwmon"),
            nvme_subsystems: source.sys_path("class/nvme-subsystem"),
            buf: String::new(),
            chips: Vec::new(),
            scanned: false,
        }
    }

    /// Finds the chips and their inputs again; the next sample reads them.
    ///
    /// A chip whose directory cannot be listed is kept, its
    /// [`sensors`](HwmonChip::sensors) unavailable.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory exists but cannot be
    /// listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.chips.clear();
        for id in sysfs::list_dir(&self.dir)? {
            let dir = self.dir.join(&id);
            let parent = ChipParent::read(&dir);
            self.chips.push(HwmonChip {
                name: sysfs::read_text(&dir.join("name")),
                disks: disks_of(&dir, &parent, &self.nvme_subsystems),
                parent,
                inputs: HwmonInputs::discover(&dir),
                id,
            });
        }
        self.scanned = true;
        Ok(())
    }

    /// Reads every chip's sensors now. A chip whose device is runtime
    /// suspended is left alone, and its sensors are not read, as is a
    /// GPU's chip ([`sample_leaving`](Self::sample_leaving)). A sensor
    /// whose file cannot be read or parsed is [`Unavailable`]; the rest are
    /// read as usual.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample.
    pub fn sample(&mut self) -> Result<&[HwmonChip], ProbeError> {
        self.sample_leaving(|_| false)
    }

    /// Reads every chip's sensors now, as [`sample`](Self::sample) does,
    /// but those of each chip whose [`id`](HwmonChip::id) `leave` names,
    /// and of each chip on a PCI display controller, which have no value.
    /// A GPU's chip is left to the [`GpuReader`](crate::gpu::GpuReader),
    /// which reads it only as often as the card's runtime PM allows: many
    /// GPU drivers take the card's runtime-PM reference to read their chip,
    /// which would keep it awake. A chip on a display controller is left
    /// alone even when no GPU reader lists it (its class could not be
    /// listed, or it failed): reading it here could keep a GPU awake.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample.
    pub fn sample_leaving(
        &mut self,
        leave: impl Fn(&str) -> bool,
    ) -> Result<&[HwmonChip], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        for chip in &mut self.chips {
            if leave(&chip.id) || chip.parent.is_display() {
                chip.inputs.leave();
            } else {
                chip.inputs.sample(&mut self.buf);
            }
        }
        Ok(&self.chips)
    }
}

#[cfg(test)]
#[path = "sensors_tests.rs"]
mod tests;
