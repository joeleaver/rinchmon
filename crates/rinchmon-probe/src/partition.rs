//! A partition and the whole disk it is on: what names a partition across
//! reboots is its disk's identity and its number on that disk, never its
//! kernel name, which follows the order disks are found in.

use std::path::Path;

use crate::disk::{Disk, DiskKind};
use crate::error::Unavailable;
use crate::identity::Identity;
use crate::sysfs;

/// Where a partition is: its number, and the disk it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    /// Its number on its disk: the `partition` attribute of its
    /// `/sys/class/block` entry (`part_partition_show` in
    /// `block/partitions/core.c`, the partition's `bd_partno`). That is
    /// its entry in the partition table written on the disk, so it is the
    /// same on every boot and on any machine the disk is moved to.
    pub number: Result<u32, Unavailable>,
    /// The disk it is on, as it was at the last scan of the devices:
    /// `None` when its entry does not say which, or that disk is not
    /// listed.
    pub disk: Option<WholeDisk>,
}

/// The disk a partition is on, as the partition keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeDisk {
    /// The kernel's name for it (`nvme0n1`).
    pub name: String,
    /// What sort of device it is.
    pub kind: Result<DiskKind, Unavailable>,
    /// Its identity.
    pub identity: Identity,
}

impl Partition {
    /// The partition at `block`, its `/sys/class/block` entry; the disk it
    /// is on is found by [`link`] at the next scan.
    pub(crate) fn read(block: &Path) -> Self {
        Self {
            number: sysfs::read_value::<u32>(&block.join("partition"), &mut String::new()),
            disk: None,
        }
    }
}

/// Gives each partition among `disks` the disk it is on, as that disk is
/// now. A partition is a directory of its disk's entry, `/sys/block/
/// <disk>/<partition>` (`Documentation/ABI/stable/sysfs-block`; its device
/// is the disk's child, `add_partition` in `block/partitions/core.c`), so
/// its disk is the whole disk listed in `block_dir` that has it. Run at
/// each scan of the devices, after their identities are settled, so a
/// partition never keeps an old copy; it allocates, as a scan does.
pub(crate) fn link(disks: &mut [Disk], block_dir: &Path) {
    for at in 0..disks.len() {
        if disks[at].partition.is_none() {
            continue;
        }
        let own = sysfs_name(&disks[at].stat.name);
        let whole = disks
            .iter()
            .filter(|disk| disk.partition.is_none())
            .find(|disk| {
                block_dir
                    .join(sysfs_name(&disk.stat.name))
                    .join(&own)
                    .is_dir()
            })
            .map(|disk| WholeDisk {
                name: disk.stat.name.clone(),
                kind: disk.kind,
                identity: disk.identity.clone(),
            });
        if let Some(partition) = disks[at].partition.as_mut() {
            partition.disk = whole;
        }
    }
}

/// A block device's name as sysfs writes it: a `/` (`cciss/c0d0`) is a
/// `!` there.
pub(crate) fn sysfs_name(name: &str) -> String {
    name.replace('/', "!")
}
