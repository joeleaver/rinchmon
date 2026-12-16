//! One step down a device's path: what kind of device the step is, given
//! the step above it, and what it adds to the place.

use std::path::Path;

use super::names::{
    auto_numbered, is_mmc_card, is_numbered, is_pci_address, is_pci_root, is_scsi_target,
    is_usb_device, is_usb_interface, scsi_position, sdio_function,
};
use crate::error::Unavailable;
use crate::sysfs;

/// What kind of device a step of a device's path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// `/sys/devices` itself, above the first step.
    Root,
    /// A PCI root bus, `pci0000:00`.
    PciRoot,
    /// A PCI device, `0000:00:17.0`.
    Pci,
    /// `/sys/devices/platform`, where platform devices are.
    PlatformBus,
    /// A platform device, `fe320000.mmc`.
    Platform,
    /// A USB bus's root hub, `usb1`.
    UsbRoot,
    /// A USB device, `1-1.4`.
    UsbDevice,
    /// An interface of a USB device, `1-1.4:1.0`.
    UsbInterface,
    /// A port of an ATA host, `ata1`.
    AtaPort,
    /// A SCSI host, `host0`.
    ScsiHost,
    /// A SCSI target, `target0:0:0`.
    ScsiTarget,
    /// A SCSI device, `0:0:0:0`: one logical unit.
    ScsiDevice,
    /// A virtio device, `virtio0`.
    Virtio,
    /// The `nvme` directory of an NVM Express controller's class.
    NvmeClass,
    /// An NVM Express controller, `nvme0`.
    NvmeController,
    /// The `mmc_host` directory of an MMC host's class.
    MmcHostClass,
    /// An MMC host, `mmc0`.
    MmcHost,
    /// The card in an MMC host, `mmc0:0001`.
    MmcCard,
    /// A function of an SDIO card, `mmc0:0001:1`.
    SdioFunction,
}

/// What a step adds to the place.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Emit {
    /// Nothing: an instance number, or a step that holds no position.
    Nothing,
    /// A position on a bus.
    Push(String),
    /// A position that holds the one before it when that is of the same
    /// bus (`pci-`, `usb-`): a PCI address is unique on its own, and a USB
    /// device's name holds every port above it.
    Replace(String),
}

/// What `name`, a step under the directory `parent` whose own step was
/// `above`, is and adds: `Ok(None)` when it is not a step a place is
/// built from, or holds an instance number that is not the only one of
/// its kind there.
pub(super) fn next(
    above: Step,
    name: &str,
    parent: &Path,
) -> Result<Option<(Step, Emit)>, Unavailable> {
    use Step::{
        MmcCard, MmcHost, MmcHostClass, NvmeClass, NvmeController, Pci, PciRoot, Platform,
        PlatformBus, Root, ScsiDevice, ScsiHost, ScsiTarget, SdioFunction, UsbDevice, UsbInterface,
        UsbRoot, Virtio,
    };
    Ok(Some(match above {
        Root if name == "platform" => (PlatformBus, Emit::Nothing),
        Root | Pci | Platform | PlatformBus if is_pci_root(name) => (PciRoot, Emit::Nothing),
        PciRoot | Pci if is_pci_address(name) => (Pci, Emit::Replace(format!("pci-{name}"))),
        Pci | Platform => match controller_child(name, parent)? {
            Some(next) => next,
            None if above == Platform => return platform(name, parent),
            None => return Ok(None),
        },
        PlatformBus => return platform(name, parent),
        UsbRoot | UsbDevice if is_usb_device(name) => {
            (UsbDevice, Emit::Replace(format!("usb-{name}")))
        }
        UsbDevice if is_usb_interface(name) => (UsbInterface, Emit::Replace(format!("usb-{name}"))),
        UsbInterface | Step::AtaPort | Virtio if is_numbered(name, "host") => {
            return only(parent, "host", (ScsiHost, Emit::Nothing));
        }
        ScsiHost if is_scsi_target(name) => (ScsiTarget, Emit::Nothing),
        ScsiTarget => match scsi_position(name) {
            Some(position) => (ScsiDevice, Emit::Push(format!("scsi-{position}"))),
            None => return Ok(None),
        },
        NvmeClass if is_numbered(name, "nvme") => {
            return only(parent, "nvme", (NvmeController, Emit::Nothing));
        }
        MmcHostClass if is_numbered(name, "mmc") => {
            return only(parent, "mmc", (MmcHost, Emit::Nothing));
        }
        // The card's address is not a position: an MMC host has one card,
        // and the address is one the card or host chose when it started.
        MmcHost if is_mmc_card(name) => (MmcCard, Emit::Nothing),
        MmcCard => match sdio_function(name) {
            Some(function) => (SdioFunction, Emit::Push(format!("sdio-{function}"))),
            None => return Ok(None),
        },
        _ => return Ok(None),
    }))
}

/// A step under a PCI or platform device, a controller of some bus.
fn controller_child(name: &str, parent: &Path) -> Result<Option<(Step, Emit)>, Unavailable> {
    if is_numbered(name, "usb") {
        // The bus number is in every USB device's name below it.
        Ok(Some((Step::UsbRoot, Emit::Nothing)))
    } else if is_numbered(name, "ata") {
        ata_port(name, parent)
    } else if is_numbered(name, "host") {
        only(parent, "host", (Step::ScsiHost, Emit::Nothing))
    } else if is_numbered(name, "virtio") {
        only(parent, "virtio", (Step::Virtio, Emit::Nothing))
    } else if name == "nvme" {
        Ok(Some((Step::NvmeClass, Emit::Nothing)))
    } else if name == "mmc_host" {
        Ok(Some((Step::MmcHostClass, Emit::Nothing)))
    } else {
        Ok(None)
    }
}

/// An ATA port, by its `port_no`: "Host local port number"
/// (`Documentation/ABI/testing/sysfs-ata`, `/sys/class/ata_port/ataX/
/// port_no`, Linux 3.11), counted from 1 on its controller. The `X` of
/// `ataX` is a number the kernel gives ports in the order they come.
fn ata_port(name: &str, parent: &Path) -> Result<Option<(Step, Emit)>, Unavailable> {
    let path = parent
        .join(name)
        .join("ata_port")
        .join(name)
        .join("port_no");
    match sysfs::read_optional::<u32>(&path, &mut String::new()) {
        Some(Ok(port)) => Ok(Some((Step::AtaPort, Emit::Push(format!("ata-{port}"))))),
        None => Ok(None),
        Some(Err(why)) => Err(why),
    }
}

/// A platform device, as its name stands, unless the kernel numbered it
/// (`<name>.<id>.auto`): then it adds nothing, if it is the only one so
/// named under `parent`.
fn platform(name: &str, parent: &Path) -> Result<Option<(Step, Emit)>, Unavailable> {
    match auto_numbered(name) {
        None => Ok(Some((
            Step::Platform,
            Emit::Push(format!("platform-{name}")),
        ))),
        Some(stem) => {
            let siblings = siblings(parent, |sibling| auto_numbered(sibling) == Some(stem))?;
            Ok((siblings == 1).then_some((Step::Platform, Emit::Nothing)))
        }
    }
}

/// `next` when the step, an instance number `prefix<N>`, is the only one
/// under `parent`: its parent's place is then its own. With others beside
/// it, which of them it is shows only in that number, so it has no place.
fn only(
    parent: &Path,
    prefix: &str,
    next: (Step, Emit),
) -> Result<Option<(Step, Emit)>, Unavailable> {
    let siblings = siblings(parent, |sibling| is_numbered(sibling, prefix))?;
    Ok((siblings == 1).then_some(next))
}

/// How many entries of the directory `parent` are `wanted`.
fn siblings(parent: &Path, wanted: impl Fn(&str) -> bool) -> Result<usize, Unavailable> {
    match sysfs::list_dir(parent) {
        Ok(names) => Ok(names.iter().filter(|name| wanted(name)).count()),
        Err(error) => Err(Unavailable::from(&error)),
    }
}
