//! The device a hwmon chip's sensors are on, and the disks it holds.

use std::io::ErrorKind;
use std::path::Path;

use crate::error::Unavailable;
use crate::sysfs;

/// The device a chip's sensors are on, as its `device` link shows it: the
/// bus or class the kernel puts that device in, and what the bus says it
/// is. Read when the chip is found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChipParent {
    /// The chip has no `device` link: it is not on a device.
    None,
    /// The link, or the device's `subsystem` link, could not be read.
    Unavailable(Unavailable),
    /// A PCI function, with its class code (`0x030000` for a VGA display
    /// controller) when it could be read.
    Pci {
        /// The function's `class`: base class, subclass and interface.
        class: Option<u32>,
    },
    /// An NVM Express controller.
    Nvme,
    /// A SCSI device, which includes ATA disks, with its peripheral device
    /// type when it could be read: `0` is a disk.
    Scsi {
        /// The device's `type`.
        kind: Option<u8>,
    },
    /// A device on another bus or class, named as sysfs names it (`i2c`,
    /// `platform`, `acpi`).
    Other(String),
}

impl ChipParent {
    /// Reads the parent of the chip in `dir`.
    pub(crate) fn read(dir: &Path) -> Self {
        let device = dir.join("device");
        let subsystem = match std::fs::read_link(device.join("subsystem")) {
            Ok(link) => link,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return match sysfs::exists(&device) {
                    Ok(false) => Self::None,
                    Ok(true) => Self::Unavailable(Unavailable::Unreadable(ErrorKind::NotFound)),
                    Err(why) => Self::Unavailable(why),
                };
            }
            Err(error) => return Self::Unavailable(Unavailable::Unreadable(error.kind())),
        };
        let Some(subsystem) = subsystem.file_name().and_then(|name| name.to_str()) else {
            return Self::Unavailable(Unavailable::Malformed { line: 1 });
        };
        let mut buf = String::new();
        match subsystem {
            "pci" => Self::Pci {
                class: sysfs::read_attr(&device.join("class"), &mut buf)
                    .ok()
                    .and_then(|()| parse_hex(buf.trim())),
            },
            "nvme" => Self::Nvme,
            "scsi" => Self::Scsi {
                kind: sysfs::read_value(&device.join("type"), &mut buf).ok(),
            },
            other => Self::Other(other.to_owned()),
        }
    }
}

/// The disks of the drive the chip in `dir` is on, by their block device
/// names (`nvme0n1`, `sda`), for a chip on an NVM Express controller or a
/// SCSI disk: the block devices the kernel puts under that device.
///
/// An NVM Express controller holds its namespaces' disks as its children
/// (`nvme0/nvme0n1`), beside their character devices (`ng0n1`). A SCSI disk
/// holds its disk in its `block` directory (`0:0:0:0/block/sda`). A disk is
/// told from the rest by its `queue` directory, which every block device
/// with a request queue has and partitions and character devices do not
/// (`Documentation/ABI/stable/sysfs-block`). A controller whose namespaces
/// are reached through several controllers (multipathing across
/// controllers) keeps its disks under its subsystem instead, and lists none.
///
/// Empty for a chip on any other device, or when the device lists none.
///
/// # Errors
///
/// Why the device's directory could not be listed.
pub(crate) fn disks_of(dir: &Path, parent: &ChipParent) -> Result<Vec<String>, Unavailable> {
    let holder = match parent {
        ChipParent::Nvme => dir.join("device"),
        ChipParent::Scsi { kind: Some(0) } => dir.join("device/block"),
        _ => return Ok(Vec::new()),
    };
    let mut disks = sysfs::list_dir(&holder).map_err(|error| Unavailable::from(&error))?;
    disks.retain(|name| sysfs::exists(&holder.join(name).join("queue")) == Ok(true));
    Ok(disks)
}

/// A `0x`-prefixed hexadecimal number, as sysfs writes PCI ids and classes.
fn parse_hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}
