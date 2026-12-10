//! GPUs from `/sys/class/drm/card*/device`: what each is called, how busy
//! it is, its memory, and from its hwmon chip, its temperatures, power and
//! power limit, fan and clocks.
//!
//! Busy time and memory are read from the attributes amdgpu writes; the
//! sensors and power limit from the card's hwmon chip, by the hwmon ABI
//! every driver follows; the name from the card or the system's PCI ID
//! database. The types are not tied to any driver: a card whose driver
//! writes none of them (nvidia today) is still listed, with its driver's
//! name, and reports each of them as not available.

use std::path::{Path, PathBuf};

use crate::error::{ProbeError, Unavailable};
use crate::gpu_name::{self, PciIds};
pub use crate::gpu_name::{GpuName, NameSource};
use crate::hwmon::HwmonInputs;
use crate::sensors::{Sensor, SensorKind};
use crate::source::Source;
use crate::sysfs;

/// Memory in use out of a total, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryUse {
    /// Bytes in use.
    pub used: u64,
    /// Bytes there are.
    pub total: u64,
}

/// The value of `key` in a `uevent` file's `KEY=value` lines.
fn uevent_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    })
}

/// Where a card's attributes are.
#[derive(Debug, Clone)]
struct GpuPaths {
    runtime_status: PathBuf,
    busy_percent: PathBuf,
    vram_used: PathBuf,
    vram_total: PathBuf,
    gtt_used: PathBuf,
    gtt_total: PathBuf,
    /// The hwmon chip's power limit, and when it has one, the most it can
    /// be raised to; `None` when the card has no chip, or its chip neither.
    power_limit: Option<(PathBuf, Option<PathBuf>)>,
}

/// Which of a hwmon chip's attributes in `dir` hold its power limit, by the
/// hwmon ABI: `power1_cap` with its `power1_cap_max` (amdgpu, and nouveau
/// on some boards), or else `power1_max` (i915 and xe: the sustained limit,
/// PL1). A chip that cannot say whether it has a cap is read for it, so the
/// failure shows.
fn power_limit_files(dir: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let cap = dir.join("power1_cap");
    if sysfs::exists(&cap).unwrap_or(true) {
        return Some((cap, Some(dir.join("power1_cap_max"))));
    }
    let max = dir.join("power1_max");
    sysfs::exists(&max).unwrap_or(true).then_some((max, None))
}

impl GpuPaths {
    fn new(device: &Path, hwmon_dir: Option<&Path>) -> Self {
        Self {
            power_limit: hwmon_dir.and_then(power_limit_files),
            runtime_status: device.join("power/runtime_status"),
            busy_percent: device.join("gpu_busy_percent"),
            vram_used: device.join("mem_info_vram_used"),
            vram_total: device.join("mem_info_vram_total"),
            gtt_used: device.join("mem_info_gtt_used"),
            gtt_total: device.join("mem_info_gtt_total"),
        }
    }
}

/// What a card's `device/uevent` says of it.
#[derive(Debug, Clone, Default)]
struct Identity {
    driver: Option<String>,
    pci_id: Option<String>,
    subsystem_id: Option<String>,
    pci_slot: Option<String>,
}

/// One GPU, and what the last sample read of it.
///
/// Each reading is `None` when the card's driver does not provide it, or
/// when the card was not read because it was asleep or could not say
/// whether it was (see [`is_suspended`](Gpu::is_suspended)); and an
/// [`Unavailable`] when its files could not be read or parsed. One reading
/// failing leaves the others.
#[derive(Debug, Clone)]
pub struct Gpu {
    card: String,
    identity: Result<Identity, Unavailable>,
    name: Option<Result<GpuName, Unavailable>>,
    suspended: Result<bool, Unavailable>,
    busy: Option<Result<f32, Unavailable>>,
    vram: Option<Result<MemoryUse, Unavailable>>,
    gtt: Option<Result<MemoryUse, Unavailable>>,
    power_limit: Option<Result<f64, Unavailable>>,
    power_limit_max: Option<Result<f64, Unavailable>>,
    hwmon_chip: Option<String>,
    hwmon: HwmonInputs,
    paths: GpuPaths,
}

impl Gpu {
    /// The kernel's name for the card (`card1`). Numbers are handed out as
    /// drivers load, so they can differ from one boot to the next.
    #[must_use]
    pub fn card(&self) -> &str {
        &self.card
    }

    /// One field of its `device/uevent`, read when the card was found.
    fn identity(
        &self,
        field: impl FnOnce(&Identity) -> &Option<String>,
    ) -> Result<Option<&str>, Unavailable> {
        match &self.identity {
            Ok(identity) => Ok(field(identity).as_deref()),
            Err(error) => Err(*error),
        }
    }

    /// The kernel driver bound to it (`amdgpu`, `i915`).
    ///
    /// # Errors
    ///
    /// Why its `device/uevent` could not be read, as for the other fields
    /// read from it.
    pub fn driver(&self) -> Result<Option<&str>, Unavailable> {
        self.identity(|identity| &identity.driver)
    }

    /// Its PCI vendor and device ids (`1002:7550`), which name the chip.
    ///
    /// # Errors
    ///
    /// As for [`driver`](Self::driver).
    pub fn pci_id(&self) -> Result<Option<&str>, Unavailable> {
        self.identity(|identity| &identity.pci_id)
    }

    /// Its PCI subsystem vendor and device ids (`1043:0633`), which name the
    /// board built around the chip.
    ///
    /// # Errors
    ///
    /// As for [`driver`](Self::driver).
    pub fn subsystem_id(&self) -> Result<Option<&str>, Unavailable> {
        self.identity(|identity| &identity.subsystem_id)
    }

    /// Its marketing name, found when the card was: the name the card
    /// itself carries (amdgpu's `product_name`), or else the system's PCI
    /// ID database's name for its board or chip, with which of those it is.
    /// `None` when there is none: no PCI ids, no database, or ids the
    /// database does not know. The probe holds no table of names itself.
    #[must_use]
    pub fn name(&self) -> Option<Result<&GpuName, Unavailable>> {
        self.name
            .as_ref()
            .map(|name| name.as_ref().map_err(|error| *error))
    }

    /// Its PCI address (`0000:03:00.0`), which stays the same across boots
    /// while the card stays in its slot.
    ///
    /// # Errors
    ///
    /// As for [`driver`](Self::driver).
    pub fn pci_slot(&self) -> Result<Option<&str>, Unavailable> {
        self.identity(|identity| &identity.pci_slot)
    }

    /// The kernel's name for the card's hwmon chip (`hwmon3`), the same as
    /// [`HwmonChip::id`](crate::sensors::HwmonChip::id) gives for it, so
    /// the chip can be told apart from the others
    /// [`SensorsReader`](crate::sensors::SensorsReader) lists. `None` when
    /// the card has no chip, or its chips could not be listed.
    #[must_use]
    pub fn hwmon_chip(&self) -> Option<&str> {
        self.hwmon_chip.as_deref()
    }

    /// Whether the card was runtime suspended at the last sample. A
    /// sleeping card is not read, since reading it would wake it: every
    /// reading is `None` until it wakes.
    ///
    /// # Errors
    ///
    /// Why its `power/runtime_status` could not be read. A card that cannot
    /// say is left alone too.
    pub fn is_suspended(&self) -> Result<bool, Unavailable> {
        self.suspended
    }

    /// The share of the last moment the GPU was busy, from 0 to 1, as the
    /// driver measures it.
    #[must_use]
    pub fn busy(&self) -> Option<Result<f32, Unavailable>> {
        self.busy
    }

    /// Its own memory (VRAM). An integrated GPU has a small carve-out of
    /// system memory here. Read from two files; the first that fails says
    /// why.
    #[must_use]
    pub fn vram(&self) -> Option<Result<MemoryUse, Unavailable>> {
        self.vram
    }

    /// System memory mapped for it (GTT), read as [`vram`](Self::vram) is.
    #[must_use]
    pub fn gtt(&self) -> Option<Result<MemoryUse, Unavailable>> {
        self.gtt
    }

    /// Every sensor of its hwmon chip, in the order
    /// [`HwmonChip::sensors`](crate::sensors::HwmonChip::sensors) gives.
    /// A card without a hwmon chip has none.
    ///
    /// # Errors
    ///
    /// Why its hwmon chip could not be listed when the card was found.
    pub fn sensors(&self) -> Result<&[Sensor], Unavailable> {
        self.hwmon.sensors()
    }

    /// Its temperatures, labelled by the driver (amdgpu: `edge`,
    /// `junction`, `mem`).
    pub fn temperatures(&self) -> impl Iterator<Item = &Sensor> {
        self.of_kind(SensorKind::Temperature)
    }

    /// Its clocks, labelled by the driver (amdgpu: `sclk` for the shader
    /// core, `mclk` for memory).
    pub fn clocks(&self) -> impl Iterator<Item = &Sensor> {
        self.of_kind(SensorKind::Frequency)
    }

    /// The power the card draws: its first power sensor.
    #[must_use]
    pub fn power(&self) -> Option<&Sensor> {
        self.of_kind(SensorKind::Power).next()
    }

    /// Its power limit in watts: what the card holds the power it draws
    /// ([`power`](Self::power)) to, as the board sets it or the user changed
    /// it. From its hwmon chip's `power1_cap` (amdgpu), or else its
    /// `power1_max` (i915 and xe: the sustained limit, PL1). Read on every
    /// sample, since it can be changed at any time. `None` when the driver
    /// reports neither (amdgpu's integrated GPUs, a GPU with no hwmon
    /// chip), or the card was not read.
    #[must_use]
    pub fn power_limit(&self) -> Option<Result<f64, Unavailable>> {
        self.power_limit
    }

    /// The most its [`power_limit`](Self::power_limit) can be raised to, in
    /// watts (`power1_cap_max`), read as the limit is. `None` when the
    /// limit is not a `power1_cap`, or the driver gives no maximum for it.
    #[must_use]
    pub fn power_limit_max(&self) -> Option<Result<f64, Unavailable>> {
        self.power_limit_max
    }

    /// Its fan: the first fan sensor. A card that stops its fan when cool
    /// reads 0.
    #[must_use]
    pub fn fan(&self) -> Option<&Sensor> {
        self.of_kind(SensorKind::Fan).next()
    }

    fn of_kind(&self, kind: SensorKind) -> impl Iterator<Item = &Sensor> {
        self.sensors()
            .unwrap_or_default()
            .iter()
            .filter(move |sensor| sensor.kind == kind)
    }

    /// Finds the card in `card_dir`: its driver and ids from
    /// `device/uevent`, its name, and its hwmon chip.
    fn discover(card: String, card_dir: &Path, pci_ids: &mut PciIds) -> Self {
        let device = card_dir.join("device");
        let identity = match sysfs::read_text(&device.join("uevent")) {
            None => Ok(Identity::default()),
            Some(Err(error)) => Err(error),
            Some(Ok(uevent)) => {
                let field = |key| uevent_value(&uevent, key).map(str::to_owned);
                Ok(Identity {
                    driver: field("DRIVER"),
                    pci_id: field("PCI_ID"),
                    subsystem_id: field("PCI_SUBSYS_ID"),
                    pci_slot: field("PCI_SLOT_NAME"),
                })
            }
        };
        let name = match &identity {
            Ok(identity) => gpu_name::find(
                &device,
                identity.pci_id.as_deref(),
                identity.subsystem_id.as_deref(),
                pci_ids,
            ),
            // Without its ids, only the name the card carries can be found.
            Err(error) => gpu_name::find(&device, None, None, pci_ids).or(Some(Err(*error))),
        };
        let hwmon_dir = device.join("hwmon");
        let (hwmon_chip, hwmon) = match sysfs::list_dir(&hwmon_dir) {
            Ok(chips) => match chips.into_iter().find(|name| name.starts_with("hwmon")) {
                Some(chip) => {
                    let inputs = HwmonInputs::discover(&hwmon_dir.join(&chip));
                    (Some(chip), inputs)
                }
                None => (None, HwmonInputs::empty(Ok(()))),
            },
            Err(error) => (None, HwmonInputs::empty(Err(Unavailable::from(&error)))),
        };
        let chip_dir = hwmon_chip.as_ref().map(|chip| hwmon_dir.join(chip));
        Self {
            card,
            identity,
            name,
            suspended: Ok(false),
            busy: None,
            vram: None,
            gtt: None,
            power_limit: None,
            power_limit_max: None,
            paths: GpuPaths::new(&device, chip_dir.as_deref()),
            hwmon_chip,
            hwmon,
        }
    }

    /// Reads the card's attributes now, unless it sleeps or cannot say
    /// whether it does. Its hwmon chip's device is the card, so the chip
    /// is told the card's state rather than reading it again.
    fn sample(&mut self, buf: &mut String) {
        self.suspended = sysfs::is_suspended(&self.paths.runtime_status, buf);
        if self.suspended == Ok(false) {
            #[expect(clippy::cast_precision_loss, reason = "a percentage is exact in f32")]
            let busy = sysfs::read_optional::<u32>(&self.paths.busy_percent, buf)
                .map(|busy| busy.map(|percent| percent.min(100) as f32 / 100.0));
            self.busy = busy;
            self.vram = read_memory(&self.paths.vram_used, &self.paths.vram_total, buf);
            self.gtt = read_memory(&self.paths.gtt_used, &self.paths.gtt_total, buf);
            (self.power_limit, self.power_limit_max) = match &self.paths.power_limit {
                Some((limit, max)) => (
                    read_watts(limit, buf),
                    max.as_ref().and_then(|max| read_watts(max, buf)),
                ),
                None => (None, None),
            };
        } else {
            self.busy = None;
            self.vram = None;
            self.gtt = None;
            self.power_limit = None;
            self.power_limit_max = None;
        }
        self.hwmon.sample_awake(self.suspended, buf);
    }
}

/// A power attribute in watts: the kernel writes microwatts. `None` when
/// the driver does not write it.
fn read_watts(path: &Path, buf: &mut String) -> Option<Result<f64, Unavailable>> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a GPU's power in microwatts is far below f64's 2^53 exact range"
    )]
    let watts = sysfs::read_optional::<u64>(path, buf)
        .map(|microwatts| microwatts.map(|microwatts| microwatts as f64 / 1_000_000.0));
    watts
}

/// A memory pool's use from its two attributes: `None` when the driver
/// writes neither, and the first failure when one cannot be read or parsed
/// (one written without the other is missing, so unavailable).
fn read_memory(
    used: &Path,
    total: &Path,
    buf: &mut String,
) -> Option<Result<MemoryUse, Unavailable>> {
    let used = sysfs::read_optional(used, buf);
    let total = sysfs::read_optional(total, buf);
    if used.is_none() && total.is_none() {
        return None;
    }
    let missing = Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
    Some(used.unwrap_or(missing).and_then(|used| {
        Ok(MemoryUse {
            used,
            total: total.unwrap_or(missing)?,
        })
    }))
}

/// Whether a `/sys/class/drm` entry is a card (`card1`), rather than one of
/// its connectors (`card1-DP-2`), a render node or the `version` file.
fn is_card(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Reads every GPU on each [`sample`](Self::sample).
///
/// The cards and their hwmon chips are found on the first sample and kept:
/// a steady sample reads only the value files, into one reused buffer, and
/// allocates nothing. Call [`rescan`](Self::rescan) to find them again after
/// a card is added or its driver reloaded.
#[derive(Debug)]
pub struct GpuReader {
    dir: PathBuf,
    /// The source, for its PCI ID database, read again on each rescan.
    source: Source,
    buf: String,
    gpus: Vec<Gpu>,
    scanned: bool,
}

impl GpuReader {
    /// A reader of `source`'s `sys/class/drm`, naming cards from its PCI ID
    /// database under `usr/share/` when they do not name themselves.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            dir: source.sys_path("class/drm"),
            source: source.clone(),
            buf: String::new(),
            gpus: Vec::new(),
            scanned: false,
        }
    }

    /// Finds the cards again; the next sample reads them.
    ///
    /// A card whose files cannot be read is kept, those of its readings
    /// [`Unavailable`].
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory exists but cannot be
    /// listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.gpus.clear();
        let mut pci_ids = PciIds::new(&self.source);
        for name in sysfs::list_dir(&self.dir)? {
            if is_card(&name) {
                let card_dir = self.dir.join(&name);
                self.gpus.push(Gpu::discover(name, &card_dir, &mut pci_ids));
            }
        }
        self.scanned = true;
        Ok(())
    }

    /// Reads every card now, in the order of their numbers.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample. A card
    /// attribute or sensor that cannot be read or parsed is
    /// [`Unavailable`]; the rest are read as usual.
    pub fn sample(&mut self) -> Result<&[Gpu], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        for gpu in &mut self.gpus {
            gpu.sample(&mut self.buf);
        }
        Ok(&self.gpus)
    }
}

#[cfg(test)]
#[path = "gpu_tests.rs"]
mod tests;
