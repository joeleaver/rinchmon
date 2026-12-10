//! Mounted filesystems from `/proc/self/mountinfo`, and how full each is,
//! from `statvfs`.
//!
//! Only filesystems on a block device are listed, each device once; see
//! [`parse_mountinfo`] for the rules.

use std::path::PathBuf;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::file::ParsedFile;
use crate::parse;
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

    /// Bytes in use.
    #[must_use]
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }

    /// The share in use, from 0 to 1, as `df` gives it: used bytes out of
    /// those a user could have, so a filesystem whose only free space is
    /// kept back for root reads as full. An empty filesystem is 0.
    #[must_use]
    pub fn used_share(&self) -> f32 {
        let used = self.used_bytes();
        let usable = used.saturating_add(self.available_bytes);
        if usable == 0 {
            return 0.0;
        }
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "a share from 0 to 1 needs no more than f32's precision"
        )]
        let share = (used as f64 / usable as f64) as f32;
        share
    }
}

/// A mounted filesystem, and how full it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Where it is mounted (`/`, `/mnt/data`), with the kernel's escapes
    /// undone.
    pub mount_point: String,
    /// The device it is on (`/dev/nvme0n1p2`), with escapes undone.
    pub source: String,
    /// The filesystem type (`xfs`, `btrfs`, `vfat`).
    pub fs_type: String,
    /// The device numbers `mountinfo` gives. On btrfs these are an
    /// anonymous number per subvolume, not the block device's.
    pub major: u32,
    /// See [`major`](Self::major).
    pub minor: u32,
    /// Whether this mount is read-only.
    pub read_only: bool,
    /// How full it is: [`Unavailable`] when `statvfs` failed for it alone.
    pub usage: Result<MountUsage, Unavailable>,
    /// Whether this mount shows the filesystem's own root rather than a
    /// directory inside it (a bind mount or a btrfs subvolume).
    at_fs_root: bool,
    /// The mount point under the reader's [`Source`], kept to `statvfs`
    /// without building a path on every sample.
    path: PathBuf,
}

/// The fields of one `mountinfo` line, still escaped.
struct Line<'a> {
    major: u32,
    minor: u32,
    fs_root: &'a str,
    mount_point: &'a str,
    read_only: bool,
    fs_type: &'a str,
    source: &'a str,
}

/// Whether a mount of `fs_type` from `source` is a filesystem the probe
/// lists: one on a block device (its source a path under `/dev/`), and not
/// a read-only package image (`squashfs`, which snaps and live media mount
/// and which always reads as full).
///
/// This leaves out what is held in memory (`tmpfs`, `devtmpfs`, `ramfs`),
/// what the kernel makes up (`proc`, `sysfs`, `cgroup2` and the like),
/// overlays (containers), FUSE filesystems without a device (portals,
/// `lxcfs`, `sshfs`) and network filesystems (NFS, SMB), whose `statvfs`
/// can block for as long as the server is unreachable.
#[must_use]
pub fn is_listed(fs_type: &str, source: &str) -> bool {
    source.starts_with("/dev/") && fs_type != "squashfs"
}

/// Parses `/proc/self/mountinfo` into `into`, reusing its entries and their
/// strings, and leaving each entry's [`usage`](Mount::usage) as it was.
///
/// The rules, in order:
///
/// 1. Only mounts [`is_listed`] accepts.
/// 2. A mount that a later line mounts over (the same mount point) is
///    hidden, and left out.
/// 3. Each device once: of the mounts with the same source (bind mounts,
///    btrfs subvolumes, snapshots), the first that shows the filesystem's
///    own root is kept, or the first of them if none does.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a line lacks a field or its
/// device numbers are not numbers.
pub fn parse_mountinfo(text: &str, into: &mut Vec<Mount>) -> Result<(), ParseError> {
    let mut count = 0;
    let mut rest = text;
    let mut number = 0;
    while let Some(line) = next_line(&mut rest) {
        number += 1;
        if line.is_empty() {
            continue;
        }
        let line = split_line(line, number)?;
        if !is_listed(line.fs_type, line.source) || mounted_over(rest, line.mount_point) {
            continue;
        }
        let same_device = into[..count]
            .iter()
            .position(|kept| unescaped(line.source).eq(kept.source.chars()));
        let slot = match same_device {
            Some(index) if line.fs_root == "/" && !into[index].at_fs_root => index,
            Some(_) => continue,
            None => {
                count += 1;
                count - 1
            }
        };
        if let Some(entry) = into.get_mut(slot) {
            fill(entry, &line);
        } else {
            let mut entry = Mount {
                mount_point: String::new(),
                source: String::new(),
                fs_type: String::new(),
                major: 0,
                minor: 0,
                read_only: false,
                usage: Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)),
                at_fs_root: false,
                path: PathBuf::new(),
            };
            fill(&mut entry, &line);
            into.push(entry);
        }
    }
    into.truncate(count);
    Ok(())
}

/// Takes the next line off `rest`, without its newline.
fn next_line<'a>(rest: &mut &'a str) -> Option<&'a str> {
    if rest.is_empty() {
        return None;
    }
    let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
    *rest = after;
    Some(line)
}

/// Whether a line of `rest` mounts something on `mount_point` (escaped).
fn mounted_over(rest: &str, mount_point: &str) -> bool {
    rest.lines()
        .any(|line| line.split_ascii_whitespace().nth(4) == Some(mount_point))
}

/// Splits a line: `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3
/// /dev/root rw,errors=continue`, with any number of optional fields before
/// the `-`.
fn split_line(line: &str, number: usize) -> Result<Line<'_>, ParseError> {
    let mut fields = line.split_ascii_whitespace();
    let mut next = |name: &str| {
        fields
            .next()
            .ok_or_else(|| ParseError::new(number, format!("`{name}` is missing")))
    };
    next("mount id")?;
    next("parent id")?;
    let device = next("major:minor")?;
    let fs_root = next("root")?;
    let mount_point = next("mount point")?;
    let options = next("mount options")?;
    while next("-")? != "-" {}
    let fs_type = next("filesystem type")?;
    let source = next("source")?;
    let (major, minor) = device
        .split_once(':')
        .ok_or_else(|| ParseError::new(number, format!("expected `major:minor`: {device:?}")))?;
    let device_number = |field: &str, name: &str| {
        let value = parse::counter(Some(field), number, name)?;
        u32::try_from(value).map_err(|_| ParseError::new(number, format!("`{name}` is too large")))
    };
    Ok(Line {
        major: device_number(major, "major")?,
        minor: device_number(minor, "minor")?,
        fs_root,
        mount_point,
        read_only: options.split(',').any(|option| option == "ro"),
        fs_type,
        source,
    })
}

/// Writes `line` into `entry`, reusing its strings.
fn fill(entry: &mut Mount, line: &Line<'_>) {
    replace_unescaped(&mut entry.mount_point, line.mount_point);
    replace_unescaped(&mut entry.source, line.source);
    replace_unescaped(&mut entry.fs_type, line.fs_type);
    entry.major = line.major;
    entry.minor = line.minor;
    entry.read_only = line.read_only;
    entry.at_fs_root = line.fs_root == "/";
}

fn replace_unescaped(into: &mut String, field: &str) {
    into.clear();
    into.extend(unescaped(field));
}

/// `field` with the kernel's octal escapes undone: it writes a space, tab,
/// newline or backslash in a path as `\040`, `\011`, `\012` or `\134`. A
/// backslash not followed by three octal digits of an ASCII character is
/// kept as it is.
fn unescaped(field: &str) -> impl Iterator<Item = char> + '_ {
    let mut rest = field;
    std::iter::from_fn(move || {
        let mut chars = rest.chars();
        let first = chars.next()?;
        if first == '\\'
            && let Some(code) = rest.get(1..4)
            && let Ok(byte) = u8::from_str_radix(code, 8)
            && byte.is_ascii()
            && code.bytes().all(|b| b.is_ascii_digit())
        {
            rest = &rest[4..];
            return Some(char::from(byte));
        }
        rest = chars.as_str();
        Some(first)
    })
}

/// Reads the mounted filesystems and their usage on each
/// [`sample`](Self::sample), reusing its buffers, so a steady sample
/// allocates nothing.
#[derive(Debug)]
pub struct MountsReader {
    source: Source,
    file: ParsedFile<Vec<Mount>>,
}

impl MountsReader {
    /// A reader of `source`'s `proc/self/mountinfo`, taking each mount's
    /// usage at its mount point under `source`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            source: source.clone(),
            file: ParsedFile::new(source.proc_path("self/mountinfo")),
        }
    }

    /// Reads the mount table, then each listed filesystem's usage.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the mount table cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel
    /// writes. A filesystem whose usage alone cannot be read has an
    /// [`Unavailable`] usage.
    pub fn sample(&mut self) -> Result<&[Mount], ProbeError> {
        self.file.sample(parse_mountinfo)?;
        let mounts = self.file.value_mut();
        for mount in mounts.iter_mut() {
            self.source.path_into(&mount.mount_point, &mut mount.path);
            mount.usage = usage_at(&mount.path);
        }
        Ok(mounts)
    }
}

fn usage_at(path: &std::path::Path) -> Result<MountUsage, Unavailable> {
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
