//! GPUs from `/sys/class/drm/card*/device`: what each is called, how busy
//! it is, its memory, and from its hwmon chip, its temperatures, power and
//! power limit, fan and clocks.
//!
//! Each value comes from where its driver reports it:
//!
//! - **amdgpu:** busy time and memory from the device's attributes; the
//!   sensors, clocks, power and power limit from its hwmon chip.
//! - **i915 and xe** (Intel): the actual frequency from the driver's sysfs
//!   files, power from the hwmon chip's energy counter, and the power limit
//!   and any sensors from the same chip ([`readings`]). How busy they are
//!   from their DRM clients' engine time ([`clients`]).
//! - **nvidia** (NVIDIA's proprietary driver and its open kernel modules):
//!   everything through NVML, opened at run time only if installed
//!   ([`nvml`]).
//! - **nouveau** and any other driver: whatever its hwmon chip reports, and
//!   how busy it is from its DRM clients when the driver reports their
//!   engine time (the drivers of ARM GPUs do).
//!
//! The name comes from the card or the system's PCI ID database. The types
//! are not tied to any driver: a card whose driver reports none of them is
//! still listed, with its driver's name, and each value it lacks is `None`.

mod clients;
mod name;
mod nvml;
mod readings;

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::error::{ProbeError, Unavailable};
use crate::hwmon::HwmonInputs;
use crate::sensors::{Sensor, SensorKind};
use crate::source::Source;
use crate::sysfs;
use clients::Clients;
use name::PciIds;
pub use name::{GpuName, NameSource};
use nvml::{LibraryCard, LibraryState, Opener};
use readings::{GpuPaths, Readings};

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

/// Where a GPU's [`busy`](Gpu::busy) share comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusySource {
    /// The driver measures the whole GPU (amdgpu's `gpu_busy_percent`,
    /// NVML).
    Device,
    /// The engine time of the GPU's DRM clients this user can see: its own
    /// processes' (everyone's when run as root). Work by other users'
    /// processes is not counted, so it is a lower bound.
    Clients,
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
    readings: Readings,
    hwmon_chip: Option<String>,
    hwmon: HwmonInputs,
    /// For a card read through a vendor's library (NVML), the card to the
    /// library, and why the library gave nothing at the last sample.
    library: Option<(LibraryCard, Option<Unavailable>)>,
    /// The card's DRM device nodes (`card0`, `renderD128`), by which its
    /// clients' descriptors are told apart from other cards'.
    nodes: Vec<String>,
    busy_source: Option<BusySource>,
    paths: GpuPaths,
}

/// The driver whose cards are read through NVML.
const NVIDIA: &str = "nvidia";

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

    /// The share of the last moment the GPU was busy, from 0 to 1: as the
    /// driver measures it, or else from its DRM clients' engine time over
    /// the time since the last sample (see [`busy_source`](Self::busy_source)).
    /// From clients it is `None` on the first sample, and until one of the
    /// card's clients has reported its engine time.
    #[must_use]
    pub fn busy(&self) -> Option<Result<f32, Unavailable>> {
        self.readings.busy
    }

    /// Where [`busy`](Self::busy) came from, when it has a value.
    #[must_use]
    pub fn busy_source(&self) -> Option<BusySource> {
        self.busy_source
    }

    /// Its own memory (VRAM). An integrated GPU has a small carve-out of
    /// system memory here. Read from two files; the first that fails says
    /// why.
    #[must_use]
    pub fn vram(&self) -> Option<Result<MemoryUse, Unavailable>> {
        self.readings.vram
    }

    /// System memory mapped for it (GTT), read as [`vram`](Self::vram) is.
    #[must_use]
    pub fn gtt(&self) -> Option<Result<MemoryUse, Unavailable>> {
        self.readings.gtt
    }

    /// Every sensor of its hwmon chip, in the order
    /// [`HwmonChip::sensors`](crate::sensors::HwmonChip::sensors) gives.
    /// A card without a hwmon chip has none.
    ///
    /// # Errors
    ///
    /// Why its hwmon chip could not be listed when the card was found.
    ///
    /// A card read through NVML has its die's temperature, labelled by
    /// nothing, with the temperature where it starts to throttle as its
    /// critical limit.
    pub fn sensors(&self) -> Result<&[Sensor], Unavailable> {
        match &self.library {
            Some((_, Some(reason))) => Err(*reason),
            Some((card, None)) => Ok(card.sensors()),
            None => self.hwmon.sensors(),
        }
    }

    /// Its temperatures, labelled by the driver (amdgpu: `edge`,
    /// `junction`, `mem`).
    pub fn temperatures(&self) -> impl Iterator<Item = &Sensor> {
        self.of_kind(SensorKind::Temperature)
    }

    /// Its hwmon chip's clocks, labelled by the driver (amdgpu: `sclk` for
    /// the shader core, `mclk` for memory).
    pub fn clocks(&self) -> impl Iterator<Item = &Sensor> {
        self.of_kind(SensorKind::Frequency)
    }

    /// The clock its cores run at now, in hertz: its hwmon chip's first
    /// clock (amdgpu's `sclk`), or else the actual frequency the driver
    /// writes (i915, xe: 0 while the GPU idles), or NVML's graphics clock.
    #[must_use]
    pub fn core_clock(&self) -> Option<Result<f64, Unavailable>> {
        match self.clocks().next() {
            Some(sensor) => sensor.value(),
            None => self.readings.clock,
        }
    }

    /// The power the card draws now, in watts: its hwmon chip's first power
    /// input (amdgpu, nouveau), or else the power taken from its chip's
    /// energy counter over the last sample (i915 and xe; `None` on the
    /// first sample), or NVML's.
    #[must_use]
    pub fn power(&self) -> Option<Result<f64, Unavailable>> {
        match self.of_kind(SensorKind::Power).next() {
            Some(sensor) => sensor.value(),
            None => self.readings.power,
        }
    }

    /// Its power limit in watts: what the card holds the power it draws
    /// ([`power`](Self::power)) to, as the board sets it or the user changed
    /// it. From its hwmon chip's `power1_cap` (amdgpu), or else its
    /// `power1_max` (i915, and xe where its card channel has one: the
    /// sustained limit, PL1; nouveau: the board's maximum), or NVML's
    /// enforced limit. Read on every
    /// sample, since it can be changed at any time. `None` when the driver
    /// reports neither (amdgpu's integrated GPUs, a GPU with no hwmon
    /// chip), when i915 or xe has the limit switched off (`power1_max` of
    /// 0), or when the card was not read.
    #[must_use]
    pub fn power_limit(&self) -> Option<Result<f64, Unavailable>> {
        self.readings.power_limit
    }

    /// The most its [`power_limit`](Self::power_limit) can be raised to, in
    /// watts (`power1_cap_max`), read as the limit is. `None` when the
    /// limit is not a `power1_cap`, or the driver gives no maximum for it.
    #[must_use]
    pub fn power_limit_max(&self) -> Option<Result<f64, Unavailable>> {
        self.readings.power_limit_max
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
            Ok(identity) => name::find(
                &device,
                identity.pci_id.as_deref(),
                identity.subsystem_id.as_deref(),
                pci_ids,
            ),
            // Without its ids, only the name the card carries can be found.
            Err(error) => name::find(&device, None, None, pci_ids).or(Some(Err(*error))),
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
        // The device's `drm/` lists every node of it: the card and its
        // render node.
        let mut nodes: Vec<String> = sysfs::list_dir(&device.join("drm"))
            .unwrap_or_default()
            .into_iter()
            .filter(|node| is_card(node) || node.starts_with("renderD"))
            .collect();
        if !nodes.contains(&card) {
            nodes.push(card.clone());
        }
        let library = match &identity {
            Ok(Identity {
                driver: Some(driver),
                pci_slot,
                ..
            }) if driver == NVIDIA => {
                let slot = pci_slot.clone().ok_or(Unavailable::NotProvided);
                Some((LibraryCard::new(slot), None))
            }
            _ => None,
        };
        Self {
            card,
            identity,
            name,
            suspended: Ok(false),
            readings: Readings::default(),
            paths: GpuPaths::new(card_dir, &device, chip_dir.as_deref()),
            hwmon_chip,
            hwmon,
            library,
            nodes,
            busy_source: None,
        }
    }

    /// Reads the card now, `at`, unless it sleeps or cannot say whether it
    /// does. Its hwmon chip's device is the card, so the chip is told the
    /// card's state rather than reading it again. A card read through NVML
    /// opens it, with `open`, the first time one is awake.
    fn sample(&mut self, at: Instant, library: &mut LibraryState, open: Opener, buf: &mut String) {
        self.suspended = sysfs::is_suspended(&self.paths.runtime_status, buf);
        let awake = self.suspended == Ok(false);
        self.readings = match (&mut self.library, awake) {
            (_, false) => {
                self.paths.sleep();
                if let Some((card, why)) = &mut self.library {
                    card.clear();
                    *why = None;
                }
                Readings::default()
            }
            (None, true) => self.paths.read(at, buf),
            (Some((card, why)), true) => {
                let read = library.get(open).and_then(|library| card.read(library));
                *why = read.as_ref().err().copied();
                if why.is_some() {
                    card.clear();
                }
                read.unwrap_or_else(Readings::all)
            }
        };
        self.busy_source = matches!(self.readings.busy, Some(Ok(_))).then_some(BusySource::Device);
        self.hwmon.sample_awake(self.suspended, buf);
    }

    /// Whether its busy share is to be taken from its clients: it is awake,
    /// and its driver gave none of its own.
    fn wants_clients(&self) -> bool {
        self.suspended == Ok(false) && self.readings.busy.is_none() && self.library.is_none()
    }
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
    /// NVML, for the cards bound to `nvidia`.
    library: LibraryState,
    /// How NVML is opened: not at all for a source other than the live
    /// system, since it reads the hardware rather than the source's files.
    open: Opener,
    /// The cards' DRM clients, for the busy share of a card whose driver
    /// gives none.
    clients: Clients,
    /// Which cards' clients to read in this sample.
    wanted: Vec<bool>,
}

/// The opener for a source that is not the live system: there is no
/// library to read it with.
fn no_library() -> Result<Box<dyn nvml::Library>, Unavailable> {
    Err(Unavailable::NoLibrary(nvml::NVML))
}

impl GpuReader {
    /// A reader of `source`'s `sys/class/drm`, naming cards from its PCI ID
    /// database under `usr/share/` when they do not name themselves.
    ///
    /// The cards bound to `nvidia` are read through NVML, only for the live
    /// system ([`Source::live`]); in any other source they report each
    /// reading as [`Unavailable::NoLibrary`], as on a system without it.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        let open = if source.is_live() {
            nvml::open_nvml
        } else {
            no_library
        };
        Self::with_opener(source, open)
    }

    /// A reader that opens its management library with `open`.
    fn with_opener(source: &Source, open: Opener) -> Self {
        Self {
            dir: source.sys_path("class/drm"),
            source: source.clone(),
            buf: String::new(),
            gpus: Vec::new(),
            scanned: false,
            library: LibraryState::default(),
            open,
            clients: Clients::new(source),
            wanted: Vec::new(),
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
        self.library.retry();
        let mut pci_ids = PciIds::new(&self.source);
        for name in sysfs::list_dir(&self.dir)? {
            if is_card(&name) {
                let card_dir = self.dir.join(&name);
                self.gpus.push(Gpu::discover(name, &card_dir, &mut pci_ids));
            }
        }
        self.clients.reset(self.gpus.len());
        self.scanned = true;
        Ok(())
    }

    /// Reads every card now, `at`, in the order of their numbers. Power
    /// taken from an energy counter is the power over the time since the
    /// last sample.
    ///
    /// # Errors
    ///
    /// The errors of [`rescan`](Self::rescan) on the first sample. A card
    /// attribute or sensor that cannot be read or parsed is
    /// [`Unavailable`]; the rest are read as usual.
    pub fn sample(&mut self, at: Instant) -> Result<&[Gpu], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        self.wanted.clear();
        for gpu in &mut self.gpus {
            gpu.sample(at, &mut self.library, self.open, &mut self.buf);
            self.wanted.push(gpu.wants_clients());
        }
        let gpus = &self.gpus;
        self.clients.sample(at, &self.wanted, |node| {
            gpus.iter()
                .position(|gpu| gpu.nodes.iter().any(|n| n == node))
        });
        for (index, gpu) in self.gpus.iter_mut().enumerate() {
            if self.wanted[index] {
                gpu.readings.busy = self.clients.busy(index).map(Ok);
                gpu.busy_source = gpu.readings.busy.is_some().then_some(BusySource::Clients);
            }
        }
        Ok(&self.gpus)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "drivers_tests.rs"]
mod drivers_tests;
