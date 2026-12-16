//! Where a device is: its positions on the buses between it and the root
//! of the kernel's device tree, with every number the kernel gives
//! devices in the order they come left out (udev's `path_id` builds its
//! `by-path` names the same way).
//!
//! A device's path under `/sys/devices` holds both. `0000:00:17.0` is a
//! PCI address and the `1.4` of `1-1.4` a USB port path: positions, the
//! same on every boot. The bus number before the `-` (the root hub
//! `usb1`), `ata1`, `host0`, `nvme0`, `virtio0` and `mmc0` are instances,
//! numbered as they are found: NVM Express controllers are found
//! asynchronously, so two of them can swap numbers between boots, and
//! USB buses are numbered in the order their controllers register. A
//! place is built from the positions alone:
//!
//! | Bus | Position | Written |
//! |---|---|---|
//! | PCI | its address; the last one only, since it is unique | `pci-0000:3d:00.0` |
//! | platform | its name, unless the kernel numbered it (`.N.auto`) | `platform-fe320000.mmc` |
//! | USB | its root hub's USB revision and its port path, without the bus number; the last one only, since it holds the rest | `usbv2-1.4:1.0` |
//! | ATA | its port on its controller, `port_no` | `ata-2` |
//! | SCSI | `channel:target:lun`, without the host | `scsi-0:0:0` |
//! | NVM Express | its namespace's `nsid`, without the controller | `nsid-2` |
//! | eMMC | its area, after `mmcblkN`; nothing for the main area | `area-boot0` |
//! | SDIO | its function on the card | `sdio-1` |
//! | network | its `dev_port`, when not 0 | `port-1` |
//!
//! joined by `/`: `pci-0000:00:17.0/ata-2/scsi-0:0:0`, or
//! `pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0` for a USB stick behind a
//! hub. A virtio device is its PCI or platform device's place, and an MMC
//! host and card add nothing: a host's number is an instance, and an MMC
//! host holds one card, whose address the card or host chose when it started. A USB root
//! hub adds nothing either, but the devices below it are written with the
//! USB revision it runs, read from its `speed`: an xHCI controller has a
//! USB 2 and a USB 3 root hub, whose port paths are counted alike.
//!
//! A step dropped for its number must be the only one of its kind under its
//! parent (one SCSI host on an ATA port, one MMC host on a controller);
//! with others beside it, only the number says which, so there is no
//! place. So too for two root hubs under one controller that run the same
//! USB revision, and for a root hub whose `speed` is not one the kernel
//! documents (1.5, 12, 480 and 5000 in `Documentation/ABI/stable/
//! sysfs-bus-usb`, 10000 and 20000 in `Documentation/ABI/testing/
//! sysfs-bus-usb`), even alone under its controller: its devices are
//! written with its revision, and that is not known. A step of any other
//! kind, a device tree rooted anywhere but PCI or the platform bus
//! (`/sys/devices/virtual`, Xen's, Hyper-V's), or a path that ends where a
//! disk or interface is not, gives no place either, and the device falls
//! to its next key ([`names`](crate::names) says which a device without
//! one has). A place is never guessed.

mod names;
mod steps;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod usb_tests;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub(crate) use names::mmc_area;
use steps::{Emit, Step};

use crate::error::Unavailable;
use crate::sysfs;

/// The tree of every device, `/sys/devices` under a source's root, to find
/// a device's place in.
#[derive(Debug, Clone)]
pub(crate) struct DeviceTree {
    root: PathBuf,
}

/// A device found in the tree: the positions down to it, and what it is.
#[derive(Debug, PartialEq, Eq)]
struct Located {
    /// Its positions, as a place writes them.
    positions: Vec<String>,
    /// What its last step is.
    end: Step,
}

impl DeviceTree {
    /// The tree at `devices`, a source's `sys/devices`.
    pub(crate) fn new(devices: PathBuf) -> Self {
        Self { root: devices }
    }

    /// The place of a whole disk, from its `/sys/class/block` entry
    /// `block`: `None` when it has none.
    ///
    /// A SCSI device (SATA, SAS, USB storage) and a virtio disk are one
    /// disk each, at their device's place. An NVM Express namespace is
    /// its controller's place and its `nsid`, its number on the controller
    /// (`nvme_ns_attrs` in `drivers/nvme/host/sysfs.c`). A drive whose
    /// subsystem can have several controllers (CMIC bit 1), with native
    /// multipath on, is a multipath disk instead: it is added under its
    /// subsystem (`nvme_mpath_alloc_disk` in `drivers/nvme/host/
    /// multipath.c`), so `device` leads to `/sys/devices/virtual/
    /// nvme-subsystem/nvme-subsysN`, made in software, and it has no
    /// place; its paths (`nvme0c0n1`) are hidden disks. An eMMC area is its card's
    /// place and its area (`area-boot0`).
    pub(crate) fn disk_place(&self, block: &Path) -> Option<Result<String, Unavailable>> {
        let located = match self.locate(&block.join("device"))? {
            Ok(located) => located,
            Err(why) => return Some(Err(why)),
        };
        let mut positions = located.positions;
        match located.end {
            Step::ScsiDevice | Step::Virtio => {}
            Step::NvmeController => {
                match sysfs::read_optional::<u32>(&block.join("nsid"), &mut String::new())? {
                    Ok(nsid) => positions.push(format!("nsid-{nsid}")),
                    Err(why) => return Some(Err(why)),
                }
            }
            Step::MmcCard => {
                let area = mmc_area(block.file_name()?.to_str()?)?;
                if !names::is_documented_area(area) {
                    return None;
                }
                if !area.is_empty() {
                    positions.push(format!("area-{area}"));
                }
            }
            _ => return None,
        }
        Some(Ok(positions.join("/")))
    }

    /// The place of a physical interface, from its `/sys/class/net` entry
    /// `dir`: its device's, with its `dev_port` when that is not 0. Some
    /// cards have several ports on one PCI function, and `dev_port` is
    /// what "allows userspace to distinguish the respective interfaces"
    /// (`Documentation/ABI/testing/sysfs-class-net`).
    pub(crate) fn interface_place(
        &self,
        dir: &Path,
        buf: &mut String,
    ) -> Option<Result<String, Unavailable>> {
        let located = match self.locate(&dir.join("device"))? {
            Ok(located) => located,
            Err(why) => return Some(Err(why)),
        };
        let mut positions = located.positions;
        match located.end {
            Step::Pci
            | Step::Platform
            | Step::UsbInterface(_)
            | Step::Virtio
            | Step::SdioFunction => {}
            _ => return None,
        }
        match sysfs::read_optional::<u32>(&dir.join("dev_port"), buf) {
            None | Some(Ok(0)) => {}
            Some(Ok(port)) => positions.push(format!("port-{port}")),
            Some(Err(why)) => return Some(Err(why)),
        }
        Some(Ok(positions.join("/")))
    }

    /// Where the device `link`, a `device` link that is there, leads in the
    /// tree: its path under `/sys/devices`, all links resolved
    /// (`pci0000:00/0000:00:01.0/0000:03:00.0`). The kernel keeps a
    /// device at one path while it is there, whatever class devices it
    /// carries and in whatever order they were numbered.
    ///
    /// # Errors
    ///
    /// Why the link or the tree could not be followed (`EACCES`, `EIO`),
    /// and [`Unavailable::OutsideDeviceTree`] when it leads nowhere, to
    /// the tree itself or outside it: the kernel never makes such a link.
    pub(crate) fn path_of(&self, link: &Path) -> Result<PathBuf, Unavailable> {
        self.resolve(link).map(|(_, relative)| relative)
    }

    /// The tree's own resolved path, and `link`'s resolved path under it,
    /// not empty.
    fn resolve(&self, link: &Path) -> Result<(PathBuf, PathBuf), Unavailable> {
        let resolved = |path: &Path| match std::fs::canonicalize(path) {
            Ok(path) => Ok(path),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Err(Unavailable::OutsideDeviceTree)
            }
            Err(error) => Err(Unavailable::from(&error)),
        };
        let device = resolved(link)?;
        let root = resolved(&self.root)?;
        match device.strip_prefix(&root) {
            Ok(relative) if !relative.as_os_str().is_empty() => {
                let relative = relative.to_path_buf();
                Ok((root, relative))
            }
            _ => Err(Unavailable::OutsideDeviceTree),
        }
    }

    /// The device `link`, an entry's `device` link, leads to: `None` when
    /// there is no such link (a device the kernel makes in software), or
    /// no place can be built for it. A link that is there but cannot be
    /// followed (`EACCES`, `EIO`), leads nowhere, or leads outside the
    /// device tree is an error: the kernel never makes one, so the place
    /// a device has cannot be told.
    fn locate(&self, link: &Path) -> Option<Result<Located, Unavailable>> {
        match sysfs::has_device_link(link) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(why) => return Some(Err(why)),
        }
        let (mut dir, relative) = match self.resolve(link) {
            Ok(resolved) => resolved,
            Err(why) => return Some(Err(why)),
        };
        let mut located = Located {
            positions: Vec::new(),
            end: Step::Root,
        };
        for component in relative.components() {
            let name = component.as_os_str().to_str()?;
            let (end, emit) = match steps::next(located.end, name, &dir) {
                Ok(next) => next?,
                Err(why) => return Some(Err(why)),
            };
            match emit {
                Emit::Nothing => {}
                Emit::Push(position) => located.positions.push(position),
                Emit::Replace(position) => {
                    let bus = &position[..=position.find('-')?];
                    match located.positions.last_mut() {
                        Some(last) if last.starts_with(bus) => *last = position,
                        _ => located.positions.push(position),
                    }
                }
            }
            dir.push(name);
            located.end = end;
        }
        (!located.positions.is_empty()).then_some(Ok(located))
    }
}

/// The PCI device the virtio device `device` is carried by: its parent,
/// when `device` is on the virtio bus and its parent on PCI. virtio-pci
/// makes the PCI function the parent of the virtio device it registers
/// (`virtio_pci_probe` in `drivers/virtio/virtio_pci_common.c`), so the
/// function's position is the virtio device's, as for a place. `None` for
/// a device on any other bus, and for a virtio device on another
/// transport (virtio-mmio's platform device, a channel of s390's CCW).
/// Only that one step is taken: a device's nearest PCI ancestor in general
/// is not its own position (a USB device's is its USB controller, which
/// every device on that controller shares).
///
/// `device` may be a `device` link: the parent is read through it, as
/// `device/..`, which the kernel resolves from where the link leads.
///
/// # Errors
///
/// Why a `subsystem` link could not be read.
pub(crate) fn virtio_pci_parent(device: &Path) -> Result<Option<PathBuf>, Unavailable> {
    if !steps::on_bus(device, "virtio")? {
        return Ok(None);
    }
    let parent = device.join("..");
    Ok(steps::on_bus(&parent, "pci")?.then_some(parent))
}
