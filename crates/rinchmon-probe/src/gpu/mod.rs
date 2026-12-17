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
//!   and any sensors from the same chip (`gpu/readings.rs`). How busy they are
//!   from their DRM clients' engine time (`gpu/clients.rs`).
//! - **nvidia** (NVIDIA's proprietary driver and its open kernel modules):
//!   everything through NVML, opened at run time only if installed
//!   (`gpu/nvml.rs`).
//! - **nouveau** and any other driver: whatever its hwmon chip reports, and
//!   how busy it is from its DRM clients when the driver reports their
//!   engine time (the drivers of ARM GPUs do).
//!
//! How much of each GPU's VRAM each process holds is listed by
//! [`GpuReader::process_vram`], from the DRM clients' `fdinfo` or NVML
//! (`gpu/vram.rs`).
//!
//! The name comes from the card or the system's PCI ID database. The types
//! are not tied to any driver: a card whose driver reports none of them is
//! still listed, with its driver's name, and each value it lacks is `None`.

mod clients;
mod discover;
mod fdinfo;
mod name;
mod nvml;
mod nvml_processes;
mod pace;
mod reader;
mod readings;
mod sample;
mod vram;

use std::path::PathBuf;
use std::time::Instant;

use crate::error::Unavailable;
use crate::handle::Handle;
use crate::hwmon::HwmonInputs;
use crate::sensors::{Sensor, SensorKind};
pub use name::{GpuName, NameSource};
use nvml::LibraryCard;
use pace::{Pace, Takes};
pub use reader::GpuReader;
use readings::{GpuPaths, Readings};
use vram::VramNames;
pub use vram::{ProcessVram, ProcessVramSource};

/// Memory in use out of a total, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryUse {
    /// Bytes in use.
    pub used: u64,
    /// Bytes there are.
    pub total: u64,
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

/// What a card's `device` link and `device/uevent` say of it.
#[derive(Debug, Clone)]
struct Identity {
    /// Whether it has a `device` link: a device backs it.
    backed: bool,
    driver: Option<String>,
    pci_id: Option<String>,
    subsystem_id: Option<String>,
    /// Its own PCI slot, or its virtio device's PCI parent's, which is
    /// read apart from its `uevent` and can fail on its own.
    pci_slot: Result<Option<String>, Unavailable>,
    /// Where its `device` link leads under `/sys/devices`
    /// ([`DeviceTree::path_of`](crate::place::DeviceTree::path_of)),
    /// `None` when it has no link. Read apart, and can fail on its own.
    device_path: Result<Option<PathBuf>, Unavailable>,
}

/// One GPU, and what the last sample read of it.
///
/// Each reading is `None` when the card's driver does not provide it, or
/// when the card was not read because it was asleep or could not say
/// whether it was (see [`is_suspended`](Gpu::is_suspended)); and an
/// [`Unavailable`] when its files could not be read or parsed. One reading
/// failing leaves the others. On a card under runtime PM, readings that
/// take its runtime-PM reference are held between reads, which are made
/// only so often ([`read_every`](Gpu::read_every)), with their age
/// ([`read_at`](Gpu::read_at)).
#[derive(Debug, Clone)]
pub struct Gpu {
    card: String,
    identity: Result<Identity, Unavailable>,
    handle: Handle,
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
    /// Which of its clients' memory regions are its VRAM, when its driver
    /// is known to write them.
    vram_names: Option<VramNames>,
    /// Where its processes' VRAM came from at the last sample.
    process_vram: Option<ProcessVramSource>,
    paths: GpuPaths,
    /// How often its reads that take a runtime-PM reference may be made.
    pace: Pace,
    /// Which of its driver's reads take one.
    takes: Takes,
    /// Whether its paced reads may be made in this sample.
    due: bool,
    /// For a card read through NVML, how often the library is opened,
    /// and whether it waits for another card.
    library_pace: LibraryPace,
    /// When its clients were last read, for a busy share from them.
    clients_read_at: Option<Instant>,
    /// Whether its own values were read in this sample.
    device_read: bool,
    /// Whether its driver gave a busy share of its own when last read.
    device_busy: bool,
    /// When its own values were last read.
    read_at: Option<Instant>,
}

impl Gpu {
    /// The kernel's name for the card (`card1`). Numbers are handed out as
    /// drivers load, so they can differ from one boot to the next.
    #[must_use]
    pub fn card(&self) -> &str {
        &self.card
    }

    /// The probe's handle for the card, given when it was first found and
    /// kept across a [rescan](crate::gpu::GpuReader::rescan) while it is
    /// the same card ([`is_same_card`](Self::is_same_card)): what follows
    /// it while it stays.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.handle
    }

    /// Whether `other`, found on an earlier scan, is this card, so that
    /// one card's history is never joined to another's:
    ///
    /// - A card with a [PCI slot](Self::pci_slot) is the one at the same
    ///   slot with the same [ids](Self::pci_id), so also under another
    ///   number after its driver reloads. Another chip put in the slot
    ///   (a hot swap) is another card, unless it has the same ids: a card
    ///   of the same make and model swapped in between two scans keeps
    ///   the old one's handle, since nothing the kernel shows tells them
    ///   apart. A card whose `uevent` holds no ids
    ///   (virtio-gpu, whose slot is its PCI parent's) is matched by its
    ///   slot alone.
    /// - A card a device backs but with no slot (a system on a chip's
    ///   platform device, a USB display adapter) is the one whose `device`
    ///   link leads to the same place under `/sys/devices`. Its number is
    ///   no guide: two drivers that load in the other order on the next
    ///   boot or reload (v3d and vc4) swap their numbers, but each device
    ///   stays at its path.
    /// - A card with no device (vkms, made in software) is the one of the
    ///   same [name](Self::card), since nothing else tells it apart.
    ///
    /// A card whose identity, slot or device path could not be read is
    /// never the same as another, so it is given a new handle.
    #[must_use]
    pub fn is_same_card(&self, other: &Self) -> bool {
        let (Ok(mine), Ok(theirs)) = (&self.identity, &other.identity) else {
            return false;
        };
        match (&mine.pci_slot, &theirs.pci_slot) {
            (Ok(Some(slot)), Ok(Some(their_slot))) => {
                slot == their_slot && mine.pci_id == theirs.pci_id
            }
            (Ok(None), Ok(None)) => match (mine.backed, theirs.backed) {
                (false, false) => self.card == other.card,
                (true, true) => matches!(
                    (&mine.device_path, &theirs.device_path),
                    (Ok(Some(path)), Ok(Some(their_path))) if path == their_path
                ),
                _ => false,
            },
            _ => false,
        }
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

    /// Whether a device backs the card: whether it has a `device` link
    /// (`device_add_class_symlinks` in `drivers/base/core.c` makes one
    /// for a card a device in the device tree backs). A card a driver
    /// makes in software (vkms) has none.
    ///
    /// # Errors
    ///
    /// As for [`driver`](Self::driver).
    pub fn has_device(&self) -> Result<bool, Unavailable> {
        self.identity
            .as_ref()
            .map(|identity| identity.backed)
            .map_err(|error| *error)
    }

    /// The kernel driver bound to it (`amdgpu`, `i915`).
    ///
    /// # Errors
    ///
    /// Why its `device` link could not be read, or its `device/uevent`
    /// could not be, as for the other fields read from it.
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
    /// while the card stays in its slot. A card whose device is on PCI
    /// has its own, the `PCI_SLOT_NAME` its `device/uevent` holds, which
    /// `pci_uevent` (`drivers/pci/pci-driver.c`) writes for every PCI
    /// device. A card whose device is a virtio device (virtio-gpu in a
    /// virtual machine) has the address of the PCI function that carries
    /// it, its parent, when it is on virtio-pci
    /// (`drivers/virtio/virtio_pci_common.c`). Any other card has none: a
    /// USB display adapter (udl, gud), whose nearest PCI ancestor is its
    /// USB controller and shared by every adapter on it; a system on a
    /// chip's platform device; and a virtio device on another transport.
    ///
    /// # Errors
    ///
    /// As for [`driver`](Self::driver), and why the `subsystem` link of
    /// its device or of that device's parent, or the parent's `uevent`,
    /// could not be read.
    pub fn pci_slot(&self) -> Result<Option<&str>, Unavailable> {
        match &self.identity {
            Ok(identity) => identity
                .pci_slot
                .as_ref()
                .map(Option::as_deref)
                .map_err(|e| *e),
            Err(error) => Err(*error),
        }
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

    /// Where the VRAM its processes hold
    /// ([`GpuReader::process_vram`]) came from at the last sample. `None`
    /// when it was not listed: the driver writes no per-process VRAM (it
    /// has none of its own, or is not known to say which memory is), no
    /// client of it has been seen yet, the card sleeps, or its library
    /// does not list processes.
    #[must_use]
    pub fn process_vram(&self) -> Option<ProcessVramSource> {
        self.process_vram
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
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "drivers_tests.rs"]
mod drivers_tests;

#[cfg(test)]
#[path = "rescan_tests.rs"]
mod rescan_tests;

/// When NVML is opened for a card it serves.
#[derive(Debug, Clone, Copy, Default)]
struct LibraryPace {
    /// How often it is opened when it cannot be held open: opening it
    /// attaches every card it serves, so it waits for the slowest of their
    /// paces.
    every: Option<std::time::Duration>,
    /// Whether the card is awake but not read because another card NVML
    /// serves is asleep.
    waits: bool,
}

#[cfg(test)]
#[path = "pace_tests.rs"]
mod pace_tests;

#[cfg(test)]
#[path = "vram_reader_tests.rs"]
mod vram_reader_tests;
