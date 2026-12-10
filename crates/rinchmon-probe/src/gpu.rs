//! GPUs from `/sys/class/drm/card*/device`: how busy each is, its memory,
//! and from its hwmon chip, its temperatures, power, fan and clocks.
//!
//! The attributes read are the ones amdgpu writes. The types are not tied
//! to that driver: a card whose driver writes none of them (i915, nouveau,
//! nvidia today) is still listed, with its driver's name, and reports each
//! of them as not available.

use std::path::{Path, PathBuf};

use crate::error::ProbeError;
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
}

impl GpuPaths {
    fn new(device: &Path) -> Self {
        Self {
            runtime_status: device.join("power/runtime_status"),
            busy_percent: device.join("gpu_busy_percent"),
            vram_used: device.join("mem_info_vram_used"),
            vram_total: device.join("mem_info_vram_total"),
            gtt_used: device.join("mem_info_gtt_used"),
            gtt_total: device.join("mem_info_gtt_total"),
        }
    }
}

/// One GPU, and what the last sample read of it. Each reading is `None`
/// when the card's driver does not provide it, or the card was asleep.
#[derive(Debug, Clone)]
pub struct Gpu {
    card: String,
    driver: Option<String>,
    pci_id: Option<String>,
    pci_slot: Option<String>,
    suspended: bool,
    busy: Option<f32>,
    vram: Option<MemoryUse>,
    gtt: Option<MemoryUse>,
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

    /// The kernel driver bound to it (`amdgpu`, `i915`).
    #[must_use]
    pub fn driver(&self) -> Option<&str> {
        self.driver.as_deref()
    }

    /// Its PCI vendor and device ids (`1002:7550`), for looking up its
    /// marketing name.
    #[must_use]
    pub fn pci_id(&self) -> Option<&str> {
        self.pci_id.as_deref()
    }

    /// Its PCI address (`0000:03:00.0`), which stays the same across boots
    /// while the card stays in its slot.
    #[must_use]
    pub fn pci_slot(&self) -> Option<&str> {
        self.pci_slot.as_deref()
    }

    /// Whether the card was runtime suspended at the last sample. A
    /// sleeping card is not read, since reading it would wake it: every
    /// reading is `None` until it wakes.
    #[must_use]
    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// The share of the last moment the GPU was busy, from 0 to 1, as the
    /// driver measures it.
    #[must_use]
    pub fn busy(&self) -> Option<f32> {
        self.busy
    }

    /// Its own memory (VRAM). An integrated GPU has a small carve-out of
    /// system memory here.
    #[must_use]
    pub fn vram(&self) -> Option<MemoryUse> {
        self.vram
    }

    /// System memory mapped for it (GTT).
    #[must_use]
    pub fn gtt(&self) -> Option<MemoryUse> {
        self.gtt
    }

    /// Every sensor of its hwmon chip, in the order
    /// [`HwmonChip::sensors`](crate::sensors::HwmonChip::sensors) gives.
    #[must_use]
    pub fn sensors(&self) -> &[Sensor] {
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

    /// Its fan: the first fan sensor. A card that stops its fan when cool
    /// reads 0.
    #[must_use]
    pub fn fan(&self) -> Option<&Sensor> {
        self.of_kind(SensorKind::Fan).next()
    }

    fn of_kind(&self, kind: SensorKind) -> impl Iterator<Item = &Sensor> {
        self.sensors()
            .iter()
            .filter(move |sensor| sensor.kind == kind)
    }

    /// Finds the card in `card_dir`: its driver from `device/uevent`, and
    /// its hwmon chip.
    fn discover(card: String, card_dir: &Path) -> Result<Self, ProbeError> {
        let device = card_dir.join("device");
        let uevent = sysfs::read_text(&device.join("uevent")).unwrap_or_default();
        let field = |key| uevent_value(&uevent, key).map(str::to_owned);
        let hwmon_dir = device.join("hwmon");
        let hwmon = match sysfs::list_dir(&hwmon_dir)?
            .iter()
            .find(|name| name.starts_with("hwmon"))
        {
            Some(chip) => HwmonInputs::discover(&hwmon_dir.join(chip))?,
            None => HwmonInputs::default(),
        };
        Ok(Self {
            driver: field("DRIVER"),
            pci_id: field("PCI_ID"),
            pci_slot: field("PCI_SLOT_NAME"),
            card,
            suspended: false,
            busy: None,
            vram: None,
            gtt: None,
            hwmon,
            paths: GpuPaths::new(&device),
        })
    }

    /// Reads the card's attributes now, unless it sleeps.
    fn sample(&mut self, buf: &mut String) -> Result<(), ProbeError> {
        self.suspended = sysfs::is_suspended(&self.paths.runtime_status, buf);
        if self.suspended {
            self.busy = None;
            self.vram = None;
            self.gtt = None;
            self.hwmon.clear();
            return Ok(());
        }
        #[expect(clippy::cast_precision_loss, reason = "a percentage is exact in f32")]
        let busy = sysfs::read_value::<u32>(&self.paths.busy_percent, buf)?
            .map(|percent| percent.min(100) as f32 / 100.0);
        self.busy = busy;
        self.vram = read_memory(&self.paths.vram_used, &self.paths.vram_total, buf)?;
        self.gtt = read_memory(&self.paths.gtt_used, &self.paths.gtt_total, buf)?;
        self.hwmon.sample(buf)
    }
}

/// A memory pool's use, when both its attributes can be read.
fn read_memory(
    used: &Path,
    total: &Path,
    buf: &mut String,
) -> Result<Option<MemoryUse>, ProbeError> {
    let Some(used) = sysfs::read_value(used, buf)? else {
        return Ok(None);
    };
    Ok(sysfs::read_value(total, buf)?.map(|total| MemoryUse { used, total }))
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
    buf: String,
    gpus: Vec<Gpu>,
    scanned: bool,
}

impl GpuReader {
    /// A reader of `source`'s `sys/class/drm`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            dir: source.sys_path("class/drm"),
            buf: String::new(),
            gpus: Vec::new(),
            scanned: false,
        }
    }

    /// Finds the cards again; the next sample reads them.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the class directory, or a card's hwmon
    /// directory, exists but cannot be listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.gpus.clear();
        for name in sysfs::list_dir(&self.dir)? {
            if is_card(&name) {
                let card_dir = self.dir.join(&name);
                self.gpus.push(Gpu::discover(name, &card_dir)?);
            }
        }
        self.scanned = true;
        Ok(())
    }

    /// Reads every card now, in the order of their numbers.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample, and
    /// [`ProbeError::Parse`] when an attribute holds something other than a
    /// number.
    pub fn sample(&mut self) -> Result<&[Gpu], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        for gpu in &mut self.gpus {
            gpu.sample(&mut self.buf)?;
        }
        Ok(&self.gpus)
    }
}

#[cfg(test)]
#[path = "gpu_tests.rs"]
mod tests;
