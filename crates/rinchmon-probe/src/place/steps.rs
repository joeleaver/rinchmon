//! One step down a device's path: what kind of device the step is, given
//! the step above it, and what it adds to the place.

use std::path::Path;

use super::names::{
    auto_numbered, is_mmc_card, is_numbered, is_pci_address, is_pci_root, is_scsi_target,
    is_usb_device, is_usb_interface, scsi_position, sdio_function, usb_ports, usb_revision,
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
    /// A USB bus's root hub, `usb1`, and the USB revision it runs.
    UsbRoot(u8),
    /// A USB device, `1-1.4`, under a root hub of that revision.
    UsbDevice(u8),
    /// An interface of a USB device, `1-1.4:1.0`, under a root hub of that
    /// revision.
    UsbInterface(u8),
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
    /// bus (`pci-`, `usbv2-`): a PCI address is unique on its own, and a
    /// USB device's name holds every port above it.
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
        UsbRoot(revision) | UsbDevice(revision) if is_usb_device(name) => {
            (UsbDevice(revision), usb(revision, name))
        }
        UsbDevice(revision) if is_usb_interface(name) => {
            (UsbInterface(revision), usb(revision, name))
        }
        UsbInterface(_) | Step::AtaPort | Virtio if is_numbered(name, "host") => {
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
        root_hub(name, parent)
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

/// A USB device's or interface's position: its ports, after the USB
/// revision of its root hub (`usbv2-2.3:1.0` from `1-2.3:1.0`).
fn usb(revision: u8, name: &str) -> Emit {
    let ports = usb_ports(name).unwrap_or(name);
    Emit::Replace(format!("usbv{revision}-{ports}"))
}

/// A USB root hub, `usb<bus>`, which adds nothing: its bus number is an
/// instance, and the controller above it is the position. An xHCI
/// controller has two root hubs, one for its USB 2 ports and one for its
/// USB 3 ports (`usb_create_shared_hcd`, `xhci_pci_common_probe` in
/// `drivers/usb/host/xhci-pci.c`), each counting its ports from 1, so a
/// root hub is told from the others under its controller by the USB
/// revision its `speed` says it runs. When that is not a speed the
/// kernel documents ([`usb_revision`]: `Unknown`, a rate added since, a
/// file that is missing), its devices' revision is not known, and there
/// is no place, even for a root hub alone under its controller. When
/// another root hub there runs the same revision, which it is shows only
/// in its bus number, and there is no place either.
fn root_hub(name: &str, parent: &Path) -> Result<Option<(Step, Emit)>, Unavailable> {
    let mut buf = String::new();
    let Some(revision) = hub_revision(&parent.join(name), &mut buf)? else {
        return Ok(None);
    };
    let names = sysfs::list_dir(parent).map_err(|error| Unavailable::from(&error))?;
    for sibling in names
        .iter()
        .filter(|sibling| *sibling != name && is_numbered(sibling, "usb"))
    {
        match hub_revision(&parent.join(sibling), &mut buf)? {
            Some(other) if other != revision => {}
            _ => return Ok(None),
        }
    }
    Ok(Some((Step::UsbRoot(revision), Emit::Nothing)))
}

/// The USB revision of the root hub at `hub`, from its `speed`: `None`
/// when it has none, or one not documented.
fn hub_revision(hub: &Path, buf: &mut String) -> Result<Option<u8>, Unavailable> {
    match sysfs::read_attr(&hub.join("speed"), buf) {
        Ok(()) => Ok(usb_revision(buf.trim())),
        Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)) => Ok(None),
        Err(why) => Err(why),
    }
}

/// An ATA port, by its `port_no`: "Host local port number"
/// (`Documentation/ABI/testing/sysfs-ata`, `/sys/class/ata_port/ataX/
/// port_no`, Linux 3.11), counted from 1 on its controller. The `X` of
/// `ataX` is a number the kernel gives ports in the order they come.
/// `port_no` counts the ports of one ATA host, so this takes a
/// controller device to hold one host, as libata's PCI drivers make it
/// (`ata_pci_sff_prepare_host`, `ahci_init_one`): its ports are the
/// `ataX` directly under it. A controller that registered two hosts
/// would give two ports the same `port_no`, and its disks the same
/// place, which [`Identity::shared`](crate::identity::Identity::shared)
/// then sets aside.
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
/// named under `parent`. Only a device on the platform bus is one, as its
/// `subsystem` link says (`device_add` in `drivers/base/core.c` links
/// every device on a bus to it). Other devices under a platform device,
/// an SPI controller's `spi_master/spi32766` or an I2C adapter `i2c-1`,
/// are numbered as they are found, and are steps of kinds a place is not
/// built from.
fn platform(name: &str, parent: &Path) -> Result<Option<(Step, Emit)>, Unavailable> {
    if !on_bus(&parent.join(name), "platform")? {
        return Ok(None);
    }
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

/// Whether the device at `dir` is on the bus `bus`: the last element of
/// its `subsystem` link's target is `bus`, which is how
/// `Documentation/admin-guide/sysfs-rules.rst` says a device's subsystem
/// is read (the link leads to `/sys/bus/<bus>`, or to
/// `/sys/subsystem/<bus>` where that exists). A device with no such link
/// is on no bus.
pub(super) fn on_bus(dir: &Path, bus: &str) -> Result<bool, Unavailable> {
    match std::fs::read_link(dir.join("subsystem")) {
        Ok(target) => Ok(target.file_name().is_some_and(|last| last == bus)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Unavailable::from(&error)),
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
