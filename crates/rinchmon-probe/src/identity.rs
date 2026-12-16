//! What tells a device apart from every other across reboots, renames and
//! moves: an id it carries, and its place in the kernel's device tree.
//!
//! Both are read once, when a collector first finds the device, and kept:
//! never on a sample. A device with neither (a loop device, a VPN's
//! interface) is told apart only by the name the kernel gives it.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::Unavailable;
use crate::sysfs;

/// An id the device itself carries, which follows it to another port.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Carried {
    /// A disk's world wide identifier, as the kernel gives it: an NVM Express
    /// namespace's `wwid` (from its UUID, NGUID or EUI-64, or else made of
    /// the controller's vendor, serial and model), or a SCSI device's
    /// `wwid`, from its device identification VPD page (`0x83`). For
    /// example `eui.0025385b71b0a1c2` or `naa.5002538f4123abcd`.
    Wwid(String),
    /// A disk's serial number, with its model when it reports one: for a
    /// drive whose kernel gives no `wwid`, such as a virtio disk with a
    /// serial set or an SD card.
    Serial {
        /// The model, as the hardware reports it.
        model: Option<String>,
        /// The serial number.
        serial: String,
    },
    /// A network interface's permanent hardware address, which its driver
    /// read from the hardware (`addr_assign_type` 0, `NET_ADDR_PERM` in
    /// `include/linux/netdevice.h`). An address that is random, stolen
    /// from another interface or set by hand is never one.
    Mac(String),
}

/// How a device can be told apart: what it carries, and where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    /// The id it carries; `None` when it carries none.
    pub carried: Option<Result<Carried, Unavailable>>,
    /// Its place in the device tree: the path of its `device` link under
    /// `/sys/devices`, such as `pci0000:00/0000:00:17.0/ata1/host0/
    /// target0:0:0/0:0:0:0`. It survives reboots and renames, though not
    /// a move to another port. `None` for a device the kernel makes in
    /// software, which has no `device` link.
    pub place: Option<Result<String, Unavailable>>,
}

/// Why a `device` link was there but led outside the device tree, which
/// the kernel never makes: there is no place in it to read.
const NOT_A_DEVICE: Unavailable = Unavailable::Unreadable(ErrorKind::InvalidData);

/// The tree of every device, `/sys/devices` under a source's root, with
/// links resolved, to find a device's place in.
#[derive(Debug, Clone)]
pub(crate) struct DeviceTree {
    root: PathBuf,
}

impl DeviceTree {
    /// The tree at `devices`, a source's `sys/devices`.
    pub(crate) fn new(devices: PathBuf) -> Self {
        Self { root: devices }
    }

    /// The place of the device that `link`, an entry's `device` link,
    /// leads to: `None` when there is no such link.
    pub(crate) fn place_of(&self, link: &Path) -> Option<Result<String, Unavailable>> {
        let device = match std::fs::canonicalize(link) {
            Ok(device) => device,
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(error) => return Some(Err(Unavailable::from(&error))),
        };
        let root = match std::fs::canonicalize(&self.root) {
            Ok(root) => root,
            Err(error) => return Some(Err(Unavailable::from(&error))),
        };
        let place = device
            .strip_prefix(&root)
            .ok()
            .and_then(Path::to_str)
            .filter(|place| !place.is_empty());
        Some(place.map(str::to_owned).ok_or(NOT_A_DEVICE))
    }
}

impl Identity {
    /// A whole disk's identity, from its `/sys/class/block` entry `block`.
    ///
    /// Its `wwid` is the namespace's own attribute for NVM Express, and the SCSI
    /// device's (`device/wwid`) for SATA and SAS drives. A SCSI device
    /// whose identification page (VPD `0x83`) was never read, as with most
    /// USB sticks and card readers, still has the file, but reading it
    /// fails with `ENXIO` (`scsi_vpd_lun_id`): it carries no `wwid`. Without one, a
    /// serial is the disk's own `serial` (virtio) or its device's
    /// (`device/serial`: an NVM Express controller's, an MMC or SD card's).
    pub(crate) fn of_disk(block: &Path, model: Option<&str>, tree: &DeviceTree) -> Self {
        let wwid = sysfs::read_text(&block.join("wwid"))
            .or_else(|| scsi_wwid(std::fs::read_to_string(block.join("device/wwid"))));
        let carried = match wwid {
            Some(wwid) => Some(wwid.map(Carried::Wwid)),
            None => sysfs::read_text(&block.join("serial"))
                .or_else(|| sysfs::read_text(&block.join("device/serial")))
                .map(|serial| {
                    serial.map(|serial| Carried::Serial {
                        model: model.map(str::to_owned),
                        serial,
                    })
                }),
        };
        Self {
            carried,
            place: tree.place_of(&block.join("device")),
        }
    }

    /// A physical interface's identity, from its `/sys/class/net` entry
    /// `dir`: its address when the driver says it is permanent, and its
    /// place. An address of all zeros is none, and so is any address on a
    /// kernel that does not say how it was assigned (`addr_assign_type`
    /// came in Linux 3.9).
    pub(crate) fn of_interface(dir: &Path, tree: &DeviceTree, buf: &mut String) -> Self {
        let carried = match sysfs::read_optional::<u8>(&dir.join("addr_assign_type"), buf) {
            Some(Ok(NET_ADDR_PERM)) => sysfs::read_text(&dir.join("address"))
                .filter(|address| !matches!(address, Ok(address) if is_zero(address)))
                .map(|address| address.map(Carried::Mac)),
            Some(Ok(_)) | None => None,
            Some(Err(why)) => Some(Err(why)),
        };
        Self {
            carried,
            place: tree.place_of(&dir.join("device")),
        }
    }
}

/// A SCSI device's `wwid` from reading its attribute: `None` when it has
/// none, which is a missing file, an empty one, or a read failing with
/// `ENXIO` for a device without an identification page.
fn scsi_wwid(read: std::io::Result<String>) -> Option<Result<String, Unavailable>> {
    match read {
        Ok(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| Ok(text.to_owned()))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) if rustix::io::Errno::from_io_error(&error) == Some(rustix::io::Errno::NXIO) => {
            None
        }
        Err(error) => Some(Err(Unavailable::from(&error))),
    }
}

/// `addr_assign_type`'s value for an address read from the hardware.
const NET_ADDR_PERM: u8 = 0;

/// Whether a hardware address is all zeros (`00:00:00:00:00:00`): none at
/// all, as interfaces without one write it.
fn is_zero(address: &str) -> bool {
    address.split(':').all(|byte| byte == "00")
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
