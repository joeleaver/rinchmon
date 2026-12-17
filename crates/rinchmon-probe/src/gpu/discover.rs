//! Finding a card: what its `device` link and `device/uevent` say of it,
//! its PCI slot, where its device is, its name, its hwmon chip and its
//! DRM nodes, read once when the card is found.

use std::path::Path;

use super::name::{self, PciIds};
use super::nvml::LibraryCard;
use super::pace::{self, Pace};
use super::readings::{GpuPaths, Readings};
use super::vram::VramNames;
use super::{Gpu, Identity, LibraryPace};
use crate::error::Unavailable;
use crate::handle::Handle;
use crate::hwmon::HwmonInputs;
use crate::place::{self, DeviceTree};
use crate::sysfs;

/// The driver whose cards are read through NVML.
const NVIDIA: &str = "nvidia";

impl Gpu {
    /// Finds the card in `card_dir`: its driver and ids from
    /// `device/uevent`, its PCI slot, where its device is in `tree`, its
    /// name, and its hwmon chip.
    pub(super) fn discover(
        card: String,
        card_dir: &Path,
        tree: &DeviceTree,
        pci_ids: &mut PciIds,
    ) -> Self {
        let device = card_dir.join("device");
        let identity = identity(&device, tree);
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
                let slot = match pci_slot {
                    Ok(Some(slot)) => Ok(slot.clone()),
                    Ok(None) => Err(Unavailable::NotProvided),
                    Err(error) => Err(*error),
                };
                Some((LibraryCard::new(slot), None))
            }
            _ => None,
        };
        let driver = match &identity {
            Ok(identity) => identity.driver.as_deref(),
            Err(_) => None,
        };
        let takes = pace::takes(driver);
        let vram_names = VramNames::of(driver);
        Self {
            pace: Pace::new(&device),
            takes,
            due: true,
            library_pace: LibraryPace::default(),
            clients_read_at: None,
            device_read: false,
            device_busy: false,
            read_at: None,
            card,
            identity,
            handle: Handle::next(),
            name,
            suspended: Ok(false),
            readings: Readings::default(),
            paths: GpuPaths::new(card_dir, &device, chip_dir.as_deref()),
            hwmon_chip,
            hwmon,
            library,
            nodes,
            busy_source: None,
            vram_names,
            process_vram: None,
        }
    }
}

/// What the card's `device` link, `device`, and its `uevent` say of it,
/// and where the link leads in `tree`.
fn identity(device: &Path, tree: &DeviceTree) -> Result<Identity, Unavailable> {
    let backed = sysfs::has_device_link(device)?;
    let device_path = if backed {
        tree.path_of(device).map(Some)
    } else {
        Ok(None)
    };
    let Some(uevent) = sysfs::read_text(&device.join("uevent")).transpose()? else {
        return Ok(Identity {
            backed,
            driver: None,
            pci_id: None,
            subsystem_id: None,
            pci_slot: Ok(None),
            device_path,
        });
    };
    let field = |key| uevent_value(&uevent, key).map(str::to_owned);
    Ok(Identity {
        backed: true,
        driver: field("DRIVER"),
        pci_id: field("PCI_ID"),
        subsystem_id: field("PCI_SUBSYS_ID"),
        pci_slot: match field("PCI_SLOT_NAME") {
            Some(slot) => Ok(Some(slot)),
            None => virtio_slot(device),
        },
        device_path,
    })
}

/// The PCI slot of the PCI function that carries the virtio device
/// `device` ([`place::virtio_pci_parent`]): `None` when `device` is not a
/// virtio device on PCI. The function's `uevent` holds its slot, as any
/// PCI device's does.
fn virtio_slot(device: &Path) -> Result<Option<String>, Unavailable> {
    let Some(parent) = place::virtio_pci_parent(device)? else {
        return Ok(None);
    };
    Ok(sysfs::read_text(&parent.join("uevent"))
        .transpose()?
        .and_then(|uevent| uevent_value(&uevent, "PCI_SLOT_NAME").map(str::to_owned)))
}

/// The value of `key` in a `uevent` file's `KEY=value` lines.
pub(super) fn uevent_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    })
}

/// Whether a `/sys/class/drm` entry is a card (`card1`), rather than one of
/// its connectors (`card1-DP-2`), a render node or the `version` file.
pub(super) fn is_card(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}
