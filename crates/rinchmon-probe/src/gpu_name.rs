//! A GPU's marketing name: the one its driver reads from the card, or else
//! the one the system's PCI ID database gives its ids. The probe holds no
//! table of names of its own.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::Unavailable;
use crate::source::Source;
use crate::sysfs;

/// Where distributions install the PCI ID database (the `hwdata` or
/// `pciutils` package), under `usr/share/`, in the order they are tried.
/// A system with the database elsewhere or only compressed (`pci.ids.gz`),
/// or none at all (some minimal systems, NixOS, a Flatpak sandbox), names
/// its cards only when they name themselves.
const PCI_IDS_PATHS: [&str; 3] = ["hwdata/pci.ids", "misc/pci.ids", "pci.ids"];

/// Where a GPU's [`GpuName`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameSource {
    /// The card itself: amdgpu's `product_name`, read from the board's FRU
    /// memory. Only some cards (workstation and server boards, mostly)
    /// carry one.
    Driver,
    /// The PCI ID database's name for the card's vendor, device and board
    /// maker's subsystem ids: the board's own name, as the database writes
    /// it (`Navi 48 XTX [Sapphire Pulse Radeon RX 9070 XT]`).
    PciSubsystem,
    /// The PCI ID database's name for the chip's vendor and device ids,
    /// shared by every board built on it: AMD's are the chip's code name
    /// then its marketing names in brackets (`Navi 48 [Radeon RX 9070/9070
    /// XT/9070 GRE]`).
    PciDevice,
}

/// A GPU's name, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuName {
    /// The name, as its source writes it.
    pub name: String,
    /// Where it came from.
    pub source: NameSource,
}

/// The system's PCI ID database, read the first time a card needs it and
/// kept while the cards are found.
#[derive(Debug)]
pub(crate) struct PciIds {
    share_dir: PathBuf,
    /// Whether the database has been looked for yet.
    read: bool,
    /// The database's contents once read: `None` when the system has none,
    /// or why it could not be read.
    text: Option<Result<String, Unavailable>>,
}

impl PciIds {
    /// The database of `source`, not yet read.
    pub(crate) fn new(source: &Source) -> Self {
        Self {
            share_dir: source.share_path(""),
            read: false,
            text: None,
        }
    }

    /// The database's contents, read now if they have not been.
    fn text(&mut self) -> Option<Result<&str, Unavailable>> {
        if !self.read {
            self.text = read_first(&self.share_dir);
            self.read = true;
        }
        self.text
            .as_ref()
            .map(|text| text.as_deref().map_err(|error| *error))
    }
}

/// The first of the places the database is installed that holds it, read.
fn read_first(share_dir: &Path) -> Option<Result<String, Unavailable>> {
    PCI_IDS_PATHS.iter().find_map(|relative| {
        let mut text = String::new();
        match sysfs::read_attr(&share_dir.join(relative), &mut text) {
            Ok(()) => Some(Ok(text)),
            Err(Unavailable::Unreadable(ErrorKind::NotFound)) => None,
            Err(error) => Some(Err(error)),
        }
    })
}

/// Parses a `vendor:device` pair as `uevent` writes it (`1002:7550`).
fn parse_id_pair(text: &str) -> Option<(u16, u16)> {
    let (vendor, device) = text.split_once(':')?;
    Some((
        u16::from_str_radix(vendor, 16).ok()?,
        u16::from_str_radix(device, 16).ok()?,
    ))
}

/// A card's name: amdgpu's `product_name` in `device` when it has one,
/// else the database's name for its `pci_id` and `subsystem_id` (both as
/// `uevent` writes them). `None` when there is neither: the card has no
/// PCI ids, the system no database, or the database does not know them.
///
/// A `product_name` that cannot be read makes the name unavailable, as a
/// database that cannot be read does when the card needs it.
pub(crate) fn find(
    device: &Path,
    pci_id: Option<&str>,
    subsystem_id: Option<&str>,
    pci_ids: &mut PciIds,
) -> Option<Result<GpuName, Unavailable>> {
    if let Some(name) = sysfs::read_text(&device.join("product_name")) {
        return Some(name.map(|name| GpuName {
            name,
            source: NameSource::Driver,
        }));
    }
    let (vendor, device) = parse_id_pair(pci_id?)?;
    let subsystem = subsystem_id.and_then(parse_id_pair);
    match pci_ids.text()? {
        Err(error) => Some(Err(error)),
        Ok(text) => lookup(text, vendor, device, subsystem).map(|(name, source)| {
            Ok(GpuName {
                name: name.to_owned(),
                source,
            })
        }),
    }
}

/// One entry of the database: its id, then two spaces, then its name.
fn entry(line: &str) -> Option<(u16, &str)> {
    let (id, name) = line.split_once("  ")?;
    Some((u16::from_str_radix(id, 16).ok()?, name.trim()))
}

/// Looks a device up in the text of `pci.ids`: the name of its board by
/// `subsystem` (vendor and device) when the database lists one, else the
/// name of its device.
///
/// The database lists each vendor at the start of a line, its devices
/// under it indented by one tab, and each device's boards by two (shown
/// here as `→`):
///
/// ```text
/// 1002  Advanced Micro Devices, Inc. [AMD/ATI]
/// →7550  Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]
/// →→1da2 e490  Navi 48 XTX [Sapphire Pulse Radeon RX 9070 XT]
/// ```
pub(crate) fn lookup(
    text: &str,
    vendor: u16,
    device: u16,
    subsystem: Option<(u16, u16)>,
) -> Option<(&str, NameSource)> {
    let mut in_vendor = false;
    let mut device_name = None;
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(board) = line.strip_prefix("\t\t") {
            if device_name.is_some()
                && let Some((sub_vendor, rest)) = board.split_once(' ')
                && let Ok(sub_vendor) = u16::from_str_radix(sub_vendor, 16)
                && let Some((sub_device, name)) = entry(rest)
                && subsystem == Some((sub_vendor, sub_device))
            {
                return Some((name, NameSource::PciSubsystem));
            }
        } else if let Some(chip) = line.strip_prefix('\t') {
            if device_name.is_some() {
                break;
            }
            if in_vendor && let Some((id, name)) = entry(chip) {
                device_name = (id == device).then_some(name);
            }
        } else {
            if in_vendor {
                break;
            }
            in_vendor = entry(line).is_some_and(|(id, _)| id == vendor);
        }
    }
    device_name.map(|name| (name, NameSource::PciDevice))
}

#[cfg(test)]
#[path = "gpu_name_tests.rs"]
mod tests;
