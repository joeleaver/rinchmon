//! Mounted filesystems from `/proc/self/mountinfo`, one per device, and how
//! full each is, from `statvfs`.
//!
//! A mount is listed when it is a filesystem of a block device or a ZFS
//! pool; [`MountsReader::sample`] gives the rules. They are written in
//! terms the kernel defines, with no list of filesystem types: pseudo
//! filesystems (`proc`, `tmpfs`, `overlay`) and network filesystems (NFS,
//! SMB, `sshfs`) have neither a block device's numbers nor a `/dev/` path
//! for a source, so they drop out on their own. That
//! matters for network filesystems: their `statvfs` can block for as long
//! as the server is unreachable.

use std::path::{Path, PathBuf};

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::mountinfo::{self, Fields, Node};
use crate::source::Source;

/// How much of a filesystem is used, from `statvfs`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MountUsage {
    /// The filesystem's size.
    pub total_bytes: u64,
    /// Bytes not in use, those kept back for root included.
    pub free_bytes: u64,
    /// Bytes an unprivileged user can still write: `free_bytes` less what
    /// is kept back for root.
    pub available_bytes: u64,
}

impl MountUsage {
    /// The usage `statvfs` reports: `blocks`, `free` and `available`
    /// counted in fragments of `fragment_bytes` (`f_frsize`).
    #[must_use]
    pub fn from_blocks(fragment_bytes: u64, blocks: u64, free: u64, available: u64) -> Self {
        Self {
            total_bytes: blocks.saturating_mul(fragment_bytes),
            free_bytes: free.saturating_mul(fragment_bytes),
            available_bytes: available.saturating_mul(fragment_bytes),
        }
    }

    /// Bytes in use: the size less the free bytes.
    #[must_use]
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }
}

/// What a listed mount is a filesystem of: the key that makes each device
/// one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountDevice {
    /// A block device, by its numbers: the mount table's own (the
    /// filesystem's `st_dev`) when they name a real device, or else, as for
    /// btrfs, whose `st_dev` is an anonymous one, those of the device node
    /// its source resolves to.
    Block {
        /// The device's major number.
        major: u32,
        /// The device's minor number.
        minor: u32,
    },
    /// A ZFS pool, by name: the datasets of a pool share its space.
    ZfsPool(String),
    /// A device the mount table gives no numbers for (an anonymous one, as
    /// btrfs reports) and whose source path does not resolve here, as in a
    /// container without the host's devices: its source, unescaped. Two
    /// paths to one device are then two rows, as nothing says they are one.
    Unresolved(String),
}

/// A mounted filesystem, and how full it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Where it is mounted (`/`, `/mnt/data`), with the kernel's escapes
    /// undone. Bytes that are not UTF-8 read as U+FFFD.
    pub mount_point: String,
    /// What is mounted, as the mount point is: the device path
    /// (`/dev/nvme0n1p2`, `/dev/mapper/vg-root`) or the ZFS dataset
    /// (`rpool/ROOT/ubuntu`). The path need not name a node that exists:
    /// a root mounted without an initramfs is `/dev/root`.
    pub source: String,
    /// The filesystem type (`xfs`, `btrfs`, `zfs`).
    pub fs_type: String,
    /// The device or pool this is a filesystem of.
    pub device: MountDevice,
    /// Whether the mount or its filesystem is read-only (an ext4 remounted
    /// read-only after an error is).
    pub read_only: bool,
    /// How full it is: [`Unavailable`] when `statvfs` failed for it alone.
    pub usage: Result<MountUsage, Unavailable>,
    /// The mount point's bytes, unescaped.
    point: Vec<u8>,
    /// For a ZFS pool or an unresolved device, its name's bytes,
    /// unescaped.
    key: Vec<u8>,
    /// Whether a line of this sample chose it.
    seen: bool,
    /// The mount point under the reader's [`Source`].
    path: PathBuf,
}

/// How the reader finds the block device a mount's source names.
#[derive(Debug)]
enum Lookup {
    /// `stat` the source's path under the [`Source`]: a block special file
    /// gives its device numbers.
    Stat,
    /// Sources and the device numbers they resolve to, as tests give them.
    #[cfg(test)]
    Table(Vec<(&'static str, u32, u32)>),
}

/// Reads the mounted filesystems and their usage on each
/// [`sample`](Self::sample), reusing its buffers, so a steady sample
/// allocates nothing.
#[derive(Debug)]
pub struct MountsReader {
    source: Source,
    file: PathBuf,
    text: Vec<u8>,
    nodes: Vec<Node>,
    /// A device path, unescaped, or a `sysfs` path, and the same path
    /// under `source`.
    device_bytes: Vec<u8>,
    device_path: PathBuf,
    lookup: Lookup,
    mounts: Vec<Mount>,
}

impl MountsReader {
    /// A reader of `source`'s `proc/self/mountinfo`, finding devices and
    /// taking usage under `source`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self::with_lookup(source, Lookup::Stat)
    }

    fn with_lookup(source: &Source, lookup: Lookup) -> Self {
        Self {
            source: source.clone(),
            file: source.proc_path("self/mountinfo"),
            text: Vec::new(),
            nodes: Vec::new(),
            device_bytes: Vec::new(),
            device_path: PathBuf::new(),
            lookup,
            mounts: Vec::new(),
        }
    }

    /// Reads the mount table, then each listed filesystem's usage, sorted
    /// by mount point.
    ///
    /// The rules:
    ///
    /// 1. A mount whose device (the table's `major:minor`, its `st_dev`)
    ///    has a major other than 0 is a block device's filesystem: it is
    ///    listed, keyed by those numbers, whatever its source says. So a
    ///    root mounted as `/dev/root`, which no device node names, and a
    ///    container's `/dev/vda1`, which it has no node for, are listed.
    /// 2. A major of 0 is an anonymous device, which pseudo filesystems,
    ///    btrfs and ZFS report. A ZFS dataset is listed, keyed by its pool,
    ///    the part of its source before the first `/`. Any other is listed
    ///    only when its source is a path under `/dev/`, so pseudo
    ///    filesystems (`proc`, `tmpfs`, `overlay`), which name themselves,
    ///    and network filesystems drop out. It is keyed by the block device
    ///    that path resolves to (following links such as
    ///    `/dev/disk/by-uuid/…`), or by the path itself when it does not
    ///    resolve to one, as in a container without the host's devices.
    /// 3. A mount hidden under another is left out: a path to it would
    ///    reach the other.
    /// 4. A read-only mount of a loop device is left out: a loop device
    ///    (one with a `loop` directory under `/sys/dev/block/<major>:<minor>`)
    ///    is a file posing as a disk, so its bytes are already counted on
    ///    the filesystem that holds that file, and a read-only image (a
    ///    squashfs snap, a mounted ISO) is always full, so its usage says
    ///    nothing. Whether it is read-only comes from the mount's own
    ///    options in the mount table, not the loop device's flag. A
    ///    writable loop mount (a disk image a VM or container writes to)
    ///    stays listed: how full it is matters. A device that rule 2 could
    ///    not resolve has no numbers to check, and stays.
    /// 5. One row per key, so btrfs subvolumes and bind mounts of one
    ///    device are one row. It is named by the shortest of its mount
    ///    points (`/` before `/home`), the first in byte order of those as
    ///    short, and its usage is taken there.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the mount table cannot be read, and
    /// [`ProbeError::Parse`] when a line lacks a field the kernel writes.
    /// A filesystem whose usage alone cannot be read has an
    /// [`Unavailable`] usage.
    pub fn sample(&mut self) -> Result<&[Mount], ProbeError> {
        Source::read_bytes_into(&self.file, &mut self.text)?;
        if let Err(source) = self.choose() {
            return Err(ProbeError::Parse {
                path: self.file.clone(),
                source,
            });
        }
        for mount in &mut self.mounts {
            self.source.path_into(&mount.point, &mut mount.path);
            mount.usage = usage_at(&mount.path);
        }
        Ok(&self.mounts)
    }

    /// Chooses the listed mounts, one per device, reusing the entries of
    /// the last sample for the same devices.
    fn choose(&mut self) -> Result<(), ParseError> {
        mountinfo::index(&self.text, &mut self.nodes)?;
        for mount in &mut self.mounts {
            mount.seen = false;
        }
        for index in 0..self.nodes.len() {
            let text = std::mem::take(&mut self.text);
            let chosen = self.consider(&text, index);
            self.text = text;
            chosen?;
        }
        self.mounts.retain(|m| m.seen);
        self.mounts.sort_unstable_by(|a, b| a.point.cmp(&b.point));
        Ok(())
    }

    /// Takes the mount on line `index` into the list if it is listed,
    /// visible, and names its device better than the one there.
    fn consider(&mut self, text: &[u8], index: usize) -> Result<(), ParseError> {
        let fields = self.nodes[index].fields(text)?;
        let Some(found) = self.device_of(&fields) else {
            return Ok(());
        };
        let existing = self.mounts.iter().position(|m| same_device(m, found));
        let better = existing.is_none_or(|at| {
            let kept = &self.mounts[at];
            !kept.seen || precedes(fields.point, &kept.point)
        });
        if !better || mountinfo::hidden(text, &self.nodes, index) {
            return Ok(());
        }
        let at = existing.unwrap_or_else(|| {
            self.mounts.push(new_mount());
            self.mounts.len() - 1
        });
        fill(&mut self.mounts[at], &fields, found);
        Ok(())
    }

    /// What a line is a filesystem of, when it is listed.
    fn device_of<'a>(&mut self, fields: &Fields<'a>) -> Option<Found<'a>> {
        let (major, minor) = match fields.device {
            (0, _) => {
                if fields.fs_type == b"zfs" {
                    let pool = fields.source.split(|&b| b == b'/').next()?;
                    return (!pool.is_empty()).then_some(Found::Pool(pool));
                }
                if !fields.source.starts_with(b"/dev/") {
                    return None;
                }
                match self.resolve(fields.source) {
                    Resolved::Block(major, minor) => (major, minor),
                    Resolved::Other => return None,
                    Resolved::Missing => return Some(Found::Unresolved(fields.source)),
                }
            }
            numbers => numbers,
        };
        if fields.read_only && self.is_loop_device(major, minor) {
            return None;
        }
        Some(Found::Block { major, minor })
    }

    /// What escaped path `source` resolves to under the [`Source`].
    fn resolve(&mut self, source: &[u8]) -> Resolved {
        mountinfo::replace_unescaped(&mut self.device_bytes, source);
        match &self.lookup {
            Lookup::Stat => {
                self.source
                    .path_into(&self.device_bytes, &mut self.device_path);
                block_device_at(&self.device_path)
            }
            #[cfg(test)]
            Lookup::Table(table) => table
                .iter()
                .find(|(name, ..)| name.as_bytes() == self.device_bytes.as_slice())
                .map_or(Resolved::Missing, |&(_, major, minor)| {
                    Resolved::Block(major, minor)
                }),
        }
    }

    /// Whether the block device `major:minor` is a loop device: the kernel
    /// gives each one a `loop` directory in its `sysfs` entry.
    fn is_loop_device(&mut self, major: u32, minor: u32) -> bool {
        use std::io::Write as _;
        self.device_bytes.clear();
        // Writing into a `Vec` does not fail.
        if write!(self.device_bytes, "/sys/dev/block/{major}:{minor}/loop").is_err() {
            return false;
        }
        self.source
            .path_into(&self.device_bytes, &mut self.device_path);
        rustix::fs::stat(&self.device_path).is_ok_and(|stat| {
            rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Directory
        })
    }
}

/// The device a line names, before it is written into a [`Mount`].
#[derive(Debug, Clone, Copy)]
enum Found<'a> {
    Block {
        major: u32,
        minor: u32,
    },
    Pool(&'a [u8]),
    /// The escaped source of an anonymous device whose path does not
    /// resolve.
    Unresolved(&'a [u8]),
}

fn same_device(mount: &Mount, found: Found<'_>) -> bool {
    match (&mount.device, found) {
        (MountDevice::Block { major, minor }, Found::Block { major: m, minor: n }) => {
            *major == m && *minor == n
        }
        (MountDevice::ZfsPool(_), Found::Pool(name))
        | (MountDevice::Unresolved(_), Found::Unresolved(name)) => {
            mountinfo::unescaped(name).eq(mount.key.iter().copied())
        }
        _ => false,
    }
}

/// Whether escaped mount point `point` names a device better than `kept`
/// (unescaped): shorter, or as short and first in byte order.
fn precedes(point: &[u8], kept: &[u8]) -> bool {
    let length = mountinfo::unescaped(point).count();
    length < kept.len()
        || (length == kept.len() && mountinfo::unescaped(point).lt(kept.iter().copied()))
}

fn new_mount() -> Mount {
    Mount {
        mount_point: String::new(),
        source: String::new(),
        fs_type: String::new(),
        device: MountDevice::Block { major: 0, minor: 0 },
        read_only: false,
        usage: Ok(MountUsage::default()),
        point: Vec::new(),
        key: Vec::new(),
        seen: false,
        path: PathBuf::new(),
    }
}

/// Writes a line into `mount`, reusing its buffers.
fn fill(mount: &mut Mount, fields: &Fields<'_>, found: Found<'_>) {
    mountinfo::replace_unescaped(&mut mount.point, fields.point);
    mountinfo::replace_lossy(&mut mount.mount_point, &mount.point);
    // `key` is the scratch buffer for the other fields, then holds the
    // pool's or unresolved device's name (or nothing).
    let mut bytes = std::mem::take(&mut mount.key);
    mountinfo::replace_unescaped(&mut bytes, fields.source);
    mountinfo::replace_lossy(&mut mount.source, &bytes);
    mountinfo::replace_unescaped(&mut bytes, fields.fs_type);
    mountinfo::replace_lossy(&mut mount.fs_type, &bytes);
    match found {
        Found::Block { major, minor } => {
            mount.device = MountDevice::Block { major, minor };
            bytes.clear();
        }
        Found::Pool(name) => {
            mountinfo::replace_unescaped(&mut bytes, name);
            set_named(&mut mount.device, MountDevice::ZfsPool, &bytes);
        }
        Found::Unresolved(name) => {
            mountinfo::replace_unescaped(&mut bytes, name);
            set_named(&mut mount.device, MountDevice::Unresolved, &bytes);
        }
    }
    mount.key = bytes;
    mount.read_only = fields.read_only;
    mount.seen = true;
}

/// What a device path resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolved {
    /// A block special file, with its numbers.
    Block(u32, u32),
    /// Something else: a character device, a file, a directory.
    Other,
    /// Nothing that can be reached: no such path, a dangling link, or one
    /// this process may not look at.
    Missing,
}

/// Makes `device` the `variant` named `bytes`, reusing its name's buffer
/// when it is that variant already.
fn set_named(device: &mut MountDevice, variant: fn(String) -> MountDevice, bytes: &[u8]) {
    let mut name = match std::mem::replace(device, MountDevice::Block { major: 0, minor: 0 }) {
        MountDevice::ZfsPool(name) | MountDevice::Unresolved(name) => name,
        MountDevice::Block { .. } => String::new(),
    };
    mountinfo::replace_lossy(&mut name, bytes);
    *device = variant(name);
}

/// What `path` resolves to, following links.
fn block_device_at(path: &Path) -> Resolved {
    let Ok(stat) = rustix::fs::stat(path) else {
        return Resolved::Missing;
    };
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::BlockDevice {
        Resolved::Block(
            rustix::fs::major(stat.st_rdev),
            rustix::fs::minor(stat.st_rdev),
        )
    } else {
        Resolved::Other
    }
}

fn usage_at(path: &Path) -> Result<MountUsage, Unavailable> {
    let stats = rustix::fs::statvfs(path)
        .map_err(|errno| Unavailable::from(&std::io::Error::from(errno)))?;
    Ok(MountUsage::from_blocks(
        stats.f_frsize,
        stats.f_blocks,
        stats.f_bfree,
        stats.f_bavail,
    ))
}

#[cfg(test)]
#[path = "mounts_tests.rs"]
mod tests;
