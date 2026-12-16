//! What tells a device apart from every other across reboots, renames and
//! moves: an id it carries, and its place, its positions on the buses it
//! is on ([`place`](crate::place) says how a place is built).
//!
//! Both are read once, when a collector first finds the device, and kept:
//! never on a sample. A device with neither (a loop device, a VPN's
//! interface) is told apart only by the name the kernel gives it.
//!
//! An identity must name one device. When two present devices carry the
//! same id or are at the same place, it tells neither apart, so neither
//! uses it: both are [`shared`](Identity::shared) and told apart by their
//! names. That happens: a monitor interface made with `iw dev wlp2s0
//! interface add mon0 type monitor` and an `IPoIB` child (`ib0.8001`) have
//! their parent's `device` link, `dev_port` and permanent address; two
//! identical cheap USB sticks can report the same serial and model; and a
//! multi-LUN card reader can give each of its slots the same `wwid`.

use std::io::ErrorKind;
use std::path::Path;

use crate::error::Unavailable;
use crate::place::{DeviceTree, mmc_area};
use crate::sysfs;

/// An id the device itself carries, which follows it to another port.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Carried {
    /// A disk's world wide identifier, as the kernel gives it: an NVM Express
    /// namespace's `wwid` (from its UUID, NGUID or EUI-64, or else made of
    /// the controller's vendor, serial and model), or a SCSI device's
    /// `wwid`, from its device identification VPD page (`0x83`). For
    /// example `eui.0025385b71b0a1c2` or `naa.5002538f4123abcd`. A
    /// multi-LUN card reader may report its one page for every slot: those
    /// disks are then [`shared`](Identity::shared).
    Wwid(String),
    /// A disk's serial number, with its model when it reports one: for a
    /// drive whose kernel gives no `wwid`, such as a virtio disk with a
    /// serial set or an SD card. Cheap identical USB sticks can report
    /// the same serial and model: those are then
    /// [`shared`](Identity::shared).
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
    /// Its place: its positions on the buses between it and the root of
    /// the device tree, with the numbers the kernel gives devices in the
    /// order they come left out, such as `pci-0000:00:17.0/ata-2/
    /// scsi-0:0:0` for the disk on a SATA controller's second port. It
    /// survives reboots, renames and the order devices are found in,
    /// though not a move to another port. `None` for a device the kernel
    /// makes in software, which has no `device` link, and for one on a bus
    /// a place can't be built for: either is told apart by its name.
    pub place: Option<Result<String, Unavailable>>,
    /// Whether another present device carries the same id or is at the
    /// same place: then neither its id nor its place tells it apart, and
    /// it is told apart by its name. Worked out again whenever the devices
    /// present change, never on a sample.
    pub shared: bool,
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
    /// An eMMC card's serial is the card's, which its boot areas share with
    /// its main area: only the main area carries it, and a boot area is
    /// told apart by its place.
    pub(crate) fn of_disk(block: &Path, model: Option<&str>, tree: &DeviceTree) -> Self {
        let wwid = sysfs::read_text(&block.join("wwid"))
            .or_else(|| scsi_wwid(std::fs::read_to_string(block.join("device/wwid"))));
        let name = block.file_name().and_then(|name| name.to_str());
        let an_area = name.and_then(mmc_area).is_some_and(|area| !area.is_empty());
        let carried = match wwid {
            Some(wwid) => Some(wwid.map(Carried::Wwid)),
            None => sysfs::read_text(&block.join("serial"))
                .or_else(|| {
                    (!an_area)
                        .then(|| sysfs::read_text(&block.join("device/serial")))
                        .flatten()
                })
                .map(|serial| {
                    serial.map(|serial| Carried::Serial {
                        model: model.map(str::to_owned),
                        serial,
                    })
                }),
        };
        Self {
            carried,
            place: tree.disk_place(block),
            shared: false,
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
            place: tree.interface_place(dir, buf),
            shared: false,
        }
    }
}

/// Marks each of `devices` whose identity's id or place another of them
/// has as [`shared`](Identity::shared), and clears the mark on the rest.
/// Compares every pair, and allocates nothing.
pub(crate) fn mark_shared<T>(
    devices: &mut [T],
    identity: impl Fn(&T) -> &Identity,
    identity_mut: impl Fn(&mut T) -> &mut Identity,
) {
    for at in 0..devices.len() {
        let own = identity(&devices[at]);
        let shared = devices
            .iter()
            .enumerate()
            .any(|(other, device)| other != at && own.collides(identity(device)));
        identity_mut(&mut devices[at]).shared = shared;
    }
}

impl Identity {
    /// Whether `other` carries the same id as this, or is at the same
    /// place. What could not be read is never the same as anything.
    fn collides(&self, other: &Identity) -> bool {
        same(self.carried.as_ref(), other.carried.as_ref())
            || same(self.place.as_ref(), other.place.as_ref())
    }
}

/// Whether `a` and `b` were both read, and are equal.
fn same<T: PartialEq>(
    a: Option<&Result<T, Unavailable>>,
    b: Option<&Result<T, Unavailable>>,
) -> bool {
    matches!((a, b), (Some(Ok(a)), Some(Ok(b))) if a == b)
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
