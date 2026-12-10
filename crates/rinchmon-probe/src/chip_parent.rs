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
    /// A thermal zone, with its `type` when it could be read: the thermal
    /// core makes a hwmon chip of the zones of each type, as a child of the
    /// first of them (`drivers/thermal/thermal_hwmon.c`), and names the chip
    /// after the type with `-` made `_` (`cpu-thermal` is `cpu_thermal`).
    ThermalZone {
        /// The zone's `type`.
        kind: Option<String>,
    },
    /// A device on another bus or class, named as sysfs names it (`i2c`,
    /// `platform`, `acpi`).
    Other(String),
}

/// The PCI base class of display controllers (`0x03`, in the PCI-SIG's
/// *PCI Code and ID Assignment Specification*): GPUs, discrete and
/// integrated alike.
const PCI_DISPLAY: u32 = 0x03;

impl ChipParent {
    /// Whether the chip is on a display controller, a GPU: a PCI function
    /// whose base class is `0x03`.
    #[must_use]
    pub fn is_display(&self) -> bool {
        matches!(self, Self::Pci { class: Some(class) } if class >> 16 == PCI_DISPLAY)
    }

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
            "thermal" => Self::ThermalZone {
                kind: sysfs::read_text(&device.join("type")).and_then(Result::ok),
            },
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
/// which partitions and character devices lack) that is not hidden. The
/// kernel hides the per-path devices of a multipath namespace
/// (`nvme0c0n1`), which cannot be opened, and says so in the disk's
/// `hidden` attribute (`Documentation/ABI/stable/sysfs-block`). That
/// attribute dates from Linux 4.15, the release that brought NVM Express
/// multipath and its hidden paths, though its documentation is from 2023;
/// a disk without one is on an older kernel, where no disk is hidden. A
/// disk whose `hidden` cannot be read is left out, since it may be a path.
///
/// - A SCSI disk holds its disk in its `block` directory
///   (`0:0:0:0/block/sda`).
/// - An NVM Express controller holds the disks of its namespaces that are
///   not multipath as its children (`nvme0/nvme0n1`), beside their
///   character devices (`ng0n1`) and the hidden paths of those that are.
///   A multipath namespace's disk is a child of the controller's NVM
///   subsystem instead (`nvme-subsys0/nvme0n1`), which the kernel adds
///   there and nowhere else (`nvme_mpath_set_live` in
///   `drivers/nvme/host/multipath.c`), so a subsystem holds no paths. The
///   drive's disks are both sets: whether a namespace is multipath depends
///   on the `nvme_core` `multipath` parameters, the subsystem's controller
///   capabilities and the namespace, so one controller may have disks in
///   both places. A subsystem is one NVM subsystem, a drive or a fabrics
///   target, so its disks are all on the chip's drive. Until a multipath
///   namespace has a usable path, it has no disk anywhere.
///
/// The subsystem is the one that lists the controller among its children,
/// under the controller's device name: the kernel names that link with
/// the controller's `dev_name` (`nvme_init_subsystem` in
/// `drivers/nvme/host/core.c`), which its `uevent` gives as `DEVNAME`, as
/// the `nvme` class gives controllers no other device node name.
///
/// Empty for a chip on any other device, or when the device lists none.
///
/// # Errors
///
/// Why the device's directory, its `uevent`, or the subsystems could not
/// be read.
pub(crate) fn disks_of(
    dir: &Path,
    parent: &ChipParent,
    subsystems: &Path,
) -> Result<Vec<String>, Unavailable> {
    match parent {
        ChipParent::Nvme => {
            let controller = dir.join("device");
            let mut disks = match subsystem_of(&controller, subsystems)? {
                Some(subsystem) => disks_in(&subsystem)?,
                None => Vec::new(),
            };
            disks.extend(disks_in(&controller)?);
            disks.sort_unstable();
            disks.dedup();
            Ok(disks)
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
                .is_none_or(|hidden| hidden.is_ok_and(|hidden| hidden == "0"))
    });
    Ok(disks)
}

/// The directory of the NVM Express subsystem in `subsystems` that lists
/// `controller`, or `None` when the controller's `uevent` has no device
/// name or no subsystem lists it.
///
/// A subsystem that cannot be probed is passed over; its error is returned
/// only if no other subsystem lists the controller, since it may be the
/// one that does.
fn subsystem_of(controller: &Path, subsystems: &Path) -> Result<Option<PathBuf>, Unavailable> {
    let uevent = match sysfs::read_text(&controller.join("uevent")) {
        None => return Ok(None),
        Some(uevent) => uevent?,
    };
    let Some(name) = uevent
        .lines()
        .find_map(|line| line.strip_prefix("DEVNAME="))
    else {
        return Ok(None);
    };
    let mut unprobed = None;
    for subsystem in sysfs::list_dir(subsystems).map_err(|error| Unavailable::from(&error))? {
        let subsystem = subsystems.join(subsystem);
        match sysfs::exists(&subsystem.join(name)) {
            Ok(true) => return Ok(Some(subsystem)),
            Ok(false) => {}
            Err(why) => {
                unprobed.get_or_insert(why);
            }
        }
    }
    unprobed.map_or(Ok(None), Err)
}

/// A `0x`-prefixed hexadecimal number, as sysfs writes PCI ids and classes.
fn parse_hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}
