//! The device a hwmon chip's sensors are on, and the disks it holds.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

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
/// SCSI disk. `subsystems` is the `nvme-subsystem` class directory.
///
/// A disk is a block device with a request queue (a `queue` directory,
/// which partitions and character devices lack) that is not hidden: the
/// kernel hides the per-path devices of a multipath namespace
/// (`hidden` in `Documentation/ABI/stable/sysfs-block`).
///
/// - A SCSI disk holds its disk in its `block` directory
///   (`0:0:0:0/block/sda`).
/// - An NVM Express controller holds its namespaces' disks as its children
///   (`nvme0/nvme0n1`), beside their character devices (`ng0n1`). When its
///   namespaces are multipath (shared across controllers), it holds only
///   their hidden per-path devices (`nvme0c0n1`), and the disks are in its
///   subsystem's directory (`nvme-subsys0/nvme0n1`), which lists the
///   controller by its name (`DEVNAME` in its `uevent`).
///
/// Empty for a chip on any other device, or when the device lists none.
///
/// # Errors
///
/// Why the device's directory, or its subsystem's, could not be listed.
pub(crate) fn disks_of(
    dir: &Path,
    parent: &ChipParent,
    subsystems: &Path,
) -> Result<Vec<String>, Unavailable> {
    match parent {
        ChipParent::Nvme => {
            let controller = dir.join("device");
            let disks = disks_in(&controller)?;
            if !disks.is_empty() {
                return Ok(disks);
            }
            match subsystem_of(&controller, subsystems)? {
                Some(subsystem) => disks_in(&subsystem),
                None => Ok(disks),
            }
        }
        ChipParent::Scsi { kind: Some(0) } => disks_in(&dir.join("device/block")),
        _ => Ok(Vec::new()),
    }
}

/// The disks among the entries of `holder`: those with a request queue
/// that are not hidden.
fn disks_in(holder: &Path) -> Result<Vec<String>, Unavailable> {
    let mut disks = sysfs::list_dir(holder).map_err(|error| Unavailable::from(&error))?;
    disks.retain(|name| {
        let disk = holder.join(name);
        sysfs::exists(&disk.join("queue")) == Ok(true)
            && sysfs::read_text(&disk.join("hidden"))
                .is_none_or(|hidden| hidden.is_ok_and(|hidden| hidden.trim() == "0"))
    });
    Ok(disks)
}

/// The directory of the NVM Express subsystem in `subsystems` that lists
/// `controller`, when its name can be read and one does.
fn subsystem_of(controller: &Path, subsystems: &Path) -> Result<Option<PathBuf>, Unavailable> {
    let Some(Ok(uevent)) = sysfs::read_text(&controller.join("uevent")) else {
        return Ok(None);
    };
    let Some(name) = uevent
        .lines()
        .find_map(|line| line.strip_prefix("DEVNAME="))
    else {
        return Ok(None);
    };
    for subsystem in sysfs::list_dir(subsystems).map_err(|error| Unavailable::from(&error))? {
        let subsystem = subsystems.join(subsystem);
        if sysfs::exists(&subsystem.join(name))? {
            return Ok(Some(subsystem));
        }
    }
    Ok(None)
}

/// A `0x`-prefixed hexadecimal number, as sysfs writes PCI ids and classes.
fn parse_hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}
