//! Block devices from `/proc/diskstats`, told apart and described through
//! `/sys/class/block`: I/O counters, and from two samples, rates and
//! utilisation.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::handle::Handle;
use crate::identity::{Identity, mark_shared};
use crate::partition::{self, Partition};
use crate::place::DeviceTree;
use crate::rate::{per_second, share_of};
use crate::source::Source;
use crate::sysfs;

/// The size of the sectors `/proc/diskstats` and a device's `size` count
/// in, whatever the device's own block size.
const SECTOR_BYTES: u64 = 512;

/// A block device's I/O counters since it appeared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiskCounters {
    /// Reads completed.
    pub reads: u64,
    /// Bytes read.
    pub read_bytes: u64,
    /// Milliseconds spent on reads, added up over every read.
    pub read_ms: u64,
    /// Writes completed.
    pub writes: u64,
    /// Bytes written.
    pub written_bytes: u64,
    /// Milliseconds spent on writes, added up over every write.
    pub write_ms: u64,
    /// Requests in flight now.
    pub in_flight: u64,
    /// Milliseconds during which at least one request was in flight.
    pub io_ms: u64,
    /// Milliseconds of I/O weighted by the requests in flight: its growth
    /// over an interval, divided by the interval, is the average queue
    /// depth.
    pub weighted_io_ms: u64,
}

impl DiskCounters {
    /// What the device did between `earlier` and `self`, taken `interval`
    /// apart.
    ///
    /// A counter that went backwards (the device was removed and added
    /// again) is read as no activity, and with no time between the two
    /// everything is zero.
    #[must_use]
    pub fn rates_since(&self, earlier: &DiskCounters, interval: Duration) -> DiskRates {
        let busy_ms = self.io_ms.saturating_sub(earlier.io_ms);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a queue depth needs no more than f32's precision"
        )]
        let queue_depth =
            (per_second(self.weighted_io_ms, earlier.weighted_io_ms, interval) / 1000.0) as f32;
        DiskRates {
            read_bytes_per_sec: per_second(self.read_bytes, earlier.read_bytes, interval),
            written_bytes_per_sec: per_second(self.written_bytes, earlier.written_bytes, interval),
            reads_per_sec: per_second(self.reads, earlier.reads, interval),
            writes_per_sec: per_second(self.writes, earlier.writes, interval),
            utilisation: share_of(busy_ms, interval),
            queue_depth,
        }
    }
}

/// What a block device did over an interval.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskRates {
    /// Bytes read a second.
    pub read_bytes_per_sec: f64,
    /// Bytes written a second.
    pub written_bytes_per_sec: f64,
    /// Reads completed a second.
    pub reads_per_sec: f64,
    /// Writes completed a second.
    pub writes_per_sec: f64,
    /// The share of the interval the device had I/O in flight, from 0 to 1.
    /// A device that serves many requests at once (an NVM Express drive) can be
    /// at 1 well below its limits.
    pub utilisation: f32,
    /// The average number of requests in flight.
    pub queue_depth: f32,
}

/// One line of `/proc/diskstats`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskStat {
    /// The device's major number.
    pub major: u32,
    /// The device's minor number.
    pub minor: u32,
    /// The kernel's name for it (`nvme0n1`, `sda2`, `loop3`).
    pub name: String,
    /// Its counters.
    pub counters: DiskCounters,
}

impl DiskStat {
    /// Whether `other` is the same device: same name and numbers.
    fn same_device(&self, other: &DiskStat) -> bool {
        self.major == other.major && self.minor == other.minor && self.name == other.name
    }
}

/// Parses `/proc/diskstats` into `into`, reusing its entries and their
/// names.
///
/// Fields past the eleventh (discards and flushes, on newer kernels) are
/// not used.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a line has fewer than the
/// fourteen fields every kernel since 2.6.25 writes, or a field the probe
/// uses is not a number.
pub fn parse_diskstats(text: &str, into: &mut Vec<DiskStat>) -> Result<(), ParseError> {
    let mut count = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let Some(major) = fields.next() else { continue };
        let major = parse_field(Some(major), number, "major")?;
        let minor = parse_field(fields.next(), number, "minor")?;
        let name = fields
            .next()
            .ok_or_else(|| ParseError::new(number, "the device name is missing"))?;
        let counters = parse_counters(fields, number)?;
        if let Some(entry) = into.get_mut(count) {
            if entry.name != name {
                entry.name.clear();
                entry.name.push_str(name);
            }
            entry.major = major;
            entry.minor = minor;
            entry.counters = counters;
        } else {
            into.push(DiskStat {
                major,
                minor,
                name: name.to_owned(),
                counters,
            });
        }
        count += 1;
    }
    into.truncate(count);
    Ok(())
}

fn parse_counters<'a>(
    mut fields: impl Iterator<Item = &'a str>,
    line: usize,
) -> Result<DiskCounters, ParseError> {
    let mut next = |name| parse_field::<u64>(fields.next(), line, name);
    let reads = next("reads")?;
    next("reads merged")?;
    let read_sectors = next("sectors read")?;
    let read_ms = next("read time")?;
    let writes = next("writes")?;
    next("writes merged")?;
    let written_sectors = next("sectors written")?;
    let write_ms = next("write time")?;
    let in_flight = next("in flight")?;
    let io_ms = next("I/O time")?;
    let weighted_io_ms = next("weighted I/O time")?;
    Ok(DiskCounters {
        reads,
        read_bytes: read_sectors.saturating_mul(SECTOR_BYTES),
        read_ms,
        writes,
        written_bytes: written_sectors.saturating_mul(SECTOR_BYTES),
        write_ms,
        in_flight,
        io_ms,
        weighted_io_ms,
    })
}

fn parse_field<T: std::str::FromStr>(
    field: Option<&str>,
    line: usize,
    name: &str,
) -> Result<T, ParseError> {
    let field = field.ok_or_else(|| ParseError::new(line, format!("`{name}` is missing")))?;
    field
        .parse()
        .map_err(|_| ParseError::new(line, format!("`{name}` is not a number: {field:?}")))
}

/// What sort of block device a line of `/proc/diskstats` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiskKind {
    /// A whole disk backed by hardware: an NVM Express namespace, a SATA or USB
    /// disk, an SD card.
    Disk,
    /// A partition of a disk (or of a virtual device). Its I/O is counted
    /// in its disk's as well.
    Partition,
    /// A device the kernel makes in software: loop, ram, zram, device
    /// mapper (LVM, LUKS), md RAID. Its I/O usually reaches a real disk
    /// too, where it is counted again.
    Virtual,
    /// A disk the kernel hides (`hidden` is 1, `Documentation/ABI/stable/
    /// sysfs-block`): one path to an NVM Express namespace under native
    /// multipath (`nvme0c0n1`), which cannot be opened. `/proc/diskstats`
    /// still lists it (`diskstats_show` in `block/genhd.c` skips no hidden
    /// disk, where `/proc/partitions` does), but its I/O is the multipath
    /// disk's (`nvme0n1`), the one the user sees.
    Hidden,
}

/// A block device: what it is, and its counters.
///
/// What comes from its own `/sys/class/block` entry can fail on its own:
/// such a field is an [`Unavailable`], and the device's line of
/// `/proc/diskstats` and its other fields are as usual. Its kind and model
/// are read once, when it appears, and kept even when that read failed:
/// reading them again on every sample would allocate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// Its line of `/proc/diskstats`.
    pub stat: DiskStat,
    /// What sort of device it is, found when it appeared.
    pub kind: Result<DiskKind, Unavailable>,
    /// The model the hardware reports, found when it appeared: `None` for a
    /// device that is not a [`DiskKind::Disk`] or does not report one.
    pub model: Option<Result<String, Unavailable>>,
    /// Its size in bytes at the last sample (an empty loop device is 0).
    pub size_bytes: Result<u64, Unavailable>,
    /// What tells it apart from every other disk, found when it appeared:
    /// for a [`DiskKind::Disk`], the id it carries and its place in the
    /// device tree, and which of them another disk present has too: it is
    /// told apart by the strongest one of its own ([`Identity::tier`]).
    /// Others have neither, and are told apart by their name.
    pub identity: Identity,
    /// For a [`DiskKind::Partition`], its number and the disk it is on,
    /// which name it across reboots; `None` for any other device.
    pub partition: Option<Partition>,
    /// The probe's handle for it, given when it appeared, and again when
    /// it was found to be another drive: what follows it while it stays.
    pub handle: Handle,
}

impl Disk {
    /// What a device is and its model, from its `/sys/class/block` entry.
    ///
    /// A partition has a `partition` attribute, and a hidden disk a
    /// `hidden` of 1 (Linux 6.4; before it, nothing says so). A whole
    /// device backed by hardware links to that hardware as `device`; one
    /// the kernel makes in software has no such link.
    fn describe(block: &Path, stat: DiskStat, tree: &DeviceTree) -> Self {
        let hidden = || match sysfs::read_optional::<u8>(&block.join("hidden"), &mut String::new())
        {
            Some(Ok(hidden)) => Ok(hidden == 1),
            None => Ok(false),
            Some(Err(why)) => Err(why),
        };
        let kind = match sysfs::exists(&block.join("partition")) {
            Ok(true) => Ok(DiskKind::Partition),
            Ok(false) => match hidden() {
                Ok(true) => Ok(DiskKind::Hidden),
                Ok(false) => match sysfs::has_device_link(&block.join("device")) {
                    Ok(true) => Ok(DiskKind::Disk),
                    Ok(false) => Ok(DiskKind::Virtual),
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        let model = if kind == Ok(DiskKind::Disk) {
            sysfs::read_text(&block.join("device/model"))
                .or_else(|| sysfs::read_text(&block.join("device/name")))
        } else {
            None
        };
        let identity = if kind == Ok(DiskKind::Disk) {
            let model = model.as_ref().and_then(|model| model.as_deref().ok());
            Identity::of_disk(block, model, tree)
        } else {
            Identity::default()
        };
        let partition = (kind == Ok(DiskKind::Partition)).then(|| Partition::read(block));
        Self {
            stat,
            kind,
            model,
            identity,
            partition,
            handle: Handle::next(),
            size_bytes: Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)),
        }
    }
}

/// Reads `/proc/diskstats` again on each [`sample`](Self::sample), with each
/// device's kind, model and size.
///
/// A device's kind and model are looked up once, when it first appears;
/// its size is read on every sample, since a loop device's changes when a
/// file is attached. While the set of devices stays the same, a sample
/// reuses every buffer and allocates nothing.
#[derive(Debug)]
pub struct DiskReader {
    path: PathBuf,
    block_dir: PathBuf,
    tree: DeviceTree,
    buf: String,
    stats: Vec<DiskStat>,
    disks: Vec<Disk>,
    /// Each disk's attributes read on every sample, in the same order as
    /// `disks`.
    paths: Vec<DiskPaths>,
    /// How many times the list has changed: see [`generation`](Self::generation).
    generation: u64,
}

/// A disk's `/sys/class/block` entry and the attributes read from it on
/// every sample.
#[derive(Debug)]
struct DiskPaths {
    /// The entry.
    block: PathBuf,
    /// Its `size`.
    size: PathBuf,
    /// Its `diskseq` (Linux 5.15): a number the kernel never gives two
    /// disks, so a new drive under an old name and numbers (another USB
    /// stick in the same port) is seen as new. It is the only way the
    /// kernel defines to see that, so it is read on every sample, into the
    /// reader's buffer: the read allocates nothing.
    diskseq: PathBuf,
    /// The `diskseq` it had when it was described: `None` when it has
    /// none, or it has not been read.
    seq: Option<u64>,
}

impl DiskPaths {
    fn new(block: PathBuf) -> Self {
        Self {
            size: block.join("size"),
            diskseq: block.join("diskseq"),
            block,
            seq: None,
        }
    }
}

impl DiskReader {
    /// A reader of `source`'s `proc/diskstats` and `sys/class/block`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            path: source.proc_path("diskstats"),
            block_dir: source.sys_path("class/block"),
            tree: DeviceTree::new(source.sys_path("devices")),
            buf: String::new(),
            stats: Vec::new(),
            disks: Vec::new(),
            paths: Vec::new(),
            generation: 0,
        }
    }

    /// How many times the list of disks has changed: a device came or
    /// went, or one was found to be another drive (a new `diskseq`) and
    /// described again. While it stays the same, each disk is at the same
    /// place in the list and is the same device it was.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The disks, as the last [`sample`](Self::sample) left them.
    #[must_use]
    pub fn disks(&self) -> &[Disk] {
        &self.disks
    }

    /// Reads every block device now, in the order the kernel lists them.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/proc/diskstats` cannot be read, and
    /// [`ProbeError::Parse`] when it is not what the kernel writes. A
    /// device whose size cannot be read or parsed has it
    /// [`Unavailable`]; the rest are read as usual.
    pub fn sample(&mut self) -> Result<&[Disk], ProbeError> {
        Source::read_into(&self.path, &mut self.buf)?;
        parse_diskstats(&self.buf, &mut self.stats).map_err(|source| ProbeError::Parse {
            path: self.path.clone(),
            source,
        })?;
        let unchanged = self.disks.len() == self.stats.len()
            && self
                .disks
                .iter()
                .zip(&self.stats)
                .all(|(disk, stat)| disk.stat.same_device(stat));
        let mut described = !unchanged;
        if unchanged {
            for (disk, stat) in self.disks.iter_mut().zip(&self.stats) {
                disk.stat.counters = stat.counters;
            }
        } else {
            self.rebuild();
        }
        for (disk, paths) in self.disks.iter_mut().zip(&mut self.paths) {
            if let Some(Ok(seq)) = sysfs::read_optional::<u64>(&paths.diskseq, &mut self.buf) {
                if paths.seq.is_some_and(|known| known != seq) {
                    *disk = Disk::describe(&paths.block, disk.stat.clone(), &self.tree);
                    described = true;
                }
                paths.seq = Some(seq);
            }
            disk.size_bytes = sysfs::read_value::<u64>(&paths.size, &mut self.buf)
                .map(|sectors| sectors.saturating_mul(SECTOR_BYTES));
        }
        if described {
            self.generation += 1;
            mark_shared(
                &mut self.disks,
                |disk| &disk.identity,
                |disk| &mut disk.identity,
            );
            partition::link(&mut self.disks, &self.block_dir);
        }
        Ok(&self.disks)
    }

    /// Lines the disks up with the devices just parsed, keeping what is
    /// known of devices still present and describing new ones.
    fn rebuild(&mut self) {
        let mut known = std::mem::take(&mut self.disks);
        let mut known_paths = std::mem::take(&mut self.paths);
        for stat in &self.stats {
            if let Some(at) = known.iter().position(|disk| disk.stat.same_device(stat)) {
                let mut disk = known.swap_remove(at);
                disk.stat.counters = stat.counters;
                self.disks.push(disk);
                self.paths.push(known_paths.swap_remove(at));
            } else {
                // A name with `/` (`cciss/c0d0`) has `!` in its place in sysfs.
                let block = self.block_dir.join(partition::sysfs_name(&stat.name));
                self.disks
                    .push(Disk::describe(&block, stat.clone(), &self.tree));
                self.paths.push(DiskPaths::new(block));
            }
        }
    }
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
