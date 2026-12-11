//! An app's cgroup: the kernel's own accounting of its memory, pressure and
//! CPU, which counts what its processes' files cannot (the page cache it
//! filled, the kernel memory it caused).

use std::fmt::Write as _;
use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use crate::error::{ParseError, Unavailable};
use crate::parse::counter;
use crate::pressure::{ResourcePressure, parse_pressure};
use crate::source::Source;

/// What `memory.stat` says, in bytes. A field the kernel does not write
/// (an older kernel, or a feature not built in) is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CgroupMemory {
    /// Anonymous memory: heaps, stacks, private mappings (`anon`).
    pub anon: Option<u64>,
    /// The page cache: files read and written, and mapped (`file`).
    pub file: Option<u64>,
    /// The part of the page cache mapped into processes with `mmap()`,
    /// shared memory included (`file_mapped`).
    pub file_mapped: Option<u64>,
    /// Memory the kernel holds for it: page tables, stacks, slab
    /// (`kernel`, from Linux 5.18).
    pub kernel: Option<u64>,
    /// Shared memory and tmpfs (`shmem`).
    pub shmem: Option<u64>,
    /// Network buffers (`sock`).
    pub sock: Option<u64>,
    /// Compressed swap held in RAM by zswap (`zswap`).
    pub zswap: Option<u64>,
    /// The parts of [`kernel`](Self::kernel), which older kernels write
    /// without it: kernel stacks (`kernel_stack`), page tables
    /// (`pagetables`), per-CPU data (`percpu`), `vmalloc` and the slab
    /// (`slab`), summed.
    pub kernel_parts: Option<u64>,
}

impl CgroupMemory {
    /// The page cache no process maps (`file` less `file_mapped`): the
    /// files read and written through the cgroup, and unmapped tmpfs. The
    /// mapped part is in its processes' own memory already (their
    /// proportional set), so this is the cache charged beyond it. `None`
    /// without `file`; all of `file` without `file_mapped`.
    #[must_use]
    pub fn unmapped_file(&self) -> Option<u64> {
        self.file
            .map(|file| file.saturating_sub(self.file_mapped.unwrap_or(0)))
    }

    /// The kernel's memory charged to the cgroup: `kernel`, or on a kernel
    /// older than 5.18 the sum of its parts, and the network buffers its
    /// sockets hold (`sock`), which are charged apart from it. The kernel's
    /// cgroup v2 documentation (`Documentation/admin-guide/cgroup-v2.rst`,
    /// `memory.stat`) defines `kernel` as "total kernel memory, including
    /// (`kernel_stack`, `pagetables`, `percpu`, `vmalloc`, `slab`) in addition to
    /// other kernel memory use cases", and lists `sock` beside it.
    /// `None` when it writes none of them.
    #[must_use]
    pub fn kernel_memory(&self) -> Option<u64> {
        let kernel = self.kernel.or(self.kernel_parts);
        match (kernel, self.sock) {
            (None, None) => None,
            (kernel, sock) => Some(kernel.unwrap_or(0).saturating_add(sock.unwrap_or(0))),
        }
    }
}

/// Parses `memory.stat`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a field the probe uses is not a
/// number.
pub fn parse_memory_stat(text: &str) -> Result<CgroupMemory, ParseError> {
    let mut memory = CgroupMemory::default();
    for (index, line) in text.lines().enumerate() {
        let mut fields = line.split_ascii_whitespace();
        let slot = match fields.next() {
            Some("anon") => &mut memory.anon,
            Some("file") => &mut memory.file,
            Some("file_mapped") => &mut memory.file_mapped,
            Some("kernel") => &mut memory.kernel,
            Some("shmem") => &mut memory.shmem,
            Some("sock") => &mut memory.sock,
            Some("zswap") => &mut memory.zswap,
            Some("kernel_stack" | "pagetables" | "percpu" | "vmalloc" | "slab") => {
                let part = counter(fields.next(), index + 1, "value")?;
                memory.kernel_parts = Some(memory.kernel_parts.unwrap_or(0).saturating_add(part));
                continue;
            }
            _ => continue,
        };
        *slot = Some(counter(fields.next(), index + 1, "value")?);
    }
    Ok(memory)
}

/// What `cpu.stat` says of the CPU its processes used, in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CgroupCpu {
    /// All of it (`usage_usec`).
    pub usage_usec: u64,
    /// Running their own code (`user_usec`).
    pub user_usec: u64,
    /// In the kernel on their behalf (`system_usec`).
    pub system_usec: u64,
}

/// Parses `cpu.stat`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when `usage_usec` is missing or a
/// field the probe uses is not a number.
pub fn parse_cpu_stat(text: &str) -> Result<CgroupCpu, ParseError> {
    let mut cpu = CgroupCpu::default();
    let mut saw_usage = false;
    for (index, line) in text.lines().enumerate() {
        let mut fields = line.split_ascii_whitespace();
        let slot = match fields.next() {
            Some("usage_usec") => {
                saw_usage = true;
                &mut cpu.usage_usec
            }
            Some("user_usec") => &mut cpu.user_usec,
            Some("system_usec") => &mut cpu.system_usec,
            _ => continue,
        };
        *slot = counter(fields.next(), index + 1, "value")?;
    }
    if saw_usage {
        Ok(cpu)
    } else {
        Err(ParseError::new(1, "no `usage_usec` line"))
    }
}

/// Which of a unit's cgroup files an update of the apps reads again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CgroupReads {
    /// Only those of apps that appeared since the last update.
    New,
    /// Every unit's use: its memory, swap, pressures and CPU, but not the
    /// breakdown of its memory (`memory.stat`, the largest file), which
    /// keeps what it last read.
    Usage,
    /// Every unit's files, `memory.stat` too.
    All,
}

/// An app's cgroup at the last sample. Each file is read on its own, so one
/// that cannot be read leaves the others: `memory.swap.current` is missing
/// when the kernel has no swap accounting, `memory.pressure` without PSI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CgroupStats {
    /// All the memory charged to it (`memory.current`), in bytes: its
    /// processes' memory, the page cache it filled, and the kernel's.
    pub memory: Result<u64, Unavailable>,
    /// Its memory swapped out (`memory.swap.current`), in bytes.
    pub swap: Result<u64, Unavailable>,
    /// The breakdown of [`memory`](Self::memory) (`memory.stat`).
    pub memory_stat: Result<CgroupMemory, Unavailable>,
    /// How much its processes stalled waiting for memory
    /// (`memory.pressure`).
    pub memory_pressure: Result<ResourcePressure, Unavailable>,
    /// How much its processes stalled waiting for a CPU (`cpu.pressure`):
    /// the app's waiting, without reading each of its threads.
    pub cpu_pressure: Result<ResourcePressure, Unavailable>,
    /// The CPU its processes used (`cpu.stat`).
    pub cpu: Result<CgroupCpu, Unavailable>,
    /// [`cpu`](Self::cpu) over the interval since the sample before, as
    /// threads' worth: `None` until two samples have read it.
    pub cpu_using: Option<f32>,
}

impl Default for CgroupStats {
    /// Nothing read yet.
    fn default() -> Self {
        let missing = Unavailable::Unreadable(std::io::ErrorKind::NotFound);
        Self {
            memory: Err(missing),
            swap: Err(missing),
            memory_stat: Err(missing),
            memory_pressure: Err(missing),
            cpu_pressure: Err(missing),
            cpu: Err(missing),
            cpu_using: None,
        }
    }
}

/// Where the cgroup v2 hierarchy is mounted, from the text of
/// `/proc/mounts` (`fstab(5)`'s fields: device, mount point, type, …): the
/// first mount of type `cgroup2`, its mount point unescaped (`\040` is a
/// space). Systems differ: `/sys/fs/cgroup` when it is the only hierarchy,
/// `/sys/fs/cgroup/unified` on a "hybrid" system, none with cgroup v1
/// alone. It is read when the tracker is made: a hierarchy mounted later
/// is not seen.
#[must_use]
pub fn cgroup2_mount(mounts: &str) -> Option<String> {
    mounts.lines().find_map(|line| {
        let mut fields = line.split_ascii_whitespace();
        let mount_point = fields.nth(1)?;
        (fields.next()? == "cgroup2").then(|| unescape_mount(mount_point))
    })
}

/// Undoes the octal escapes (`\040`) the kernel writes in mount points.
fn unescape_mount(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let code = rest
            .get(at + 1..at + 4)
            .filter(|octal| octal.bytes().all(|b| matches!(b, b'0'..=b'7')))
            .and_then(|octal| u8::from_str_radix(octal, 8).ok())
            .filter(u8::is_ascii);
        if let Some(code) = code {
            out.push(char::from(code));
            rest = &rest[at + 4..];
        } else {
            out.push('\\');
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Parses a cgroup's `<resource>.pressure`, as the system-wide files are.
fn pressure(text: &str) -> Result<ResourcePressure, ParseError> {
    let mut pressure = ResourcePressure::default();
    parse_pressure(text, &mut pressure).map(|()| pressure)
}

/// Reads the files of cgroups into one kept buffer.
#[derive(Debug)]
pub(super) struct CgroupFiles {
    /// The cgroup v2 hierarchy's mount under the source's root, as text;
    /// `None` on a system without one.
    root: Option<String>,
    path: String,
    buf: String,
}

impl CgroupFiles {
    /// Finds the cgroup v2 hierarchy in `source`'s `/proc/mounts`.
    pub(super) fn new(source: &Source) -> Self {
        let mounts = std::fs::read_to_string(source.proc_path("mounts")).unwrap_or_default();
        let root = cgroup2_mount(&mounts).map(|mount| {
            source
                .host_path(mount)
                .to_string_lossy()
                .trim_end_matches('/')
                .to_owned()
        });
        Self {
            root,
            path: String::new(),
            buf: String::new(),
        }
    }

    /// Whether there is a cgroup v2 hierarchy, whose cgroups have their own
    /// accounting, to read.
    pub(super) fn has_hierarchy(&self) -> bool {
        self.root.is_some()
    }

    /// Reads the cgroup at `cgroup` (a path such as `/system.slice/x.service`)
    /// into `stats`, `at` being the caller's clock, taking its CPU against
    /// the last read's; its `memory.stat` only with `memory_stat`.
    pub(super) fn read(
        &mut self,
        cgroup: &str,
        stats: &mut CgroupStats,
        last_cpu: &mut Option<(Instant, u64)>,
        at: Instant,
        memory_stat: bool,
    ) {
        stats.memory = self.value(cgroup, "memory.current");
        stats.swap = self.value(cgroup, "memory.swap.current");
        if memory_stat {
            stats.memory_stat = self.parsed(cgroup, "memory.stat", parse_memory_stat);
        }
        stats.memory_pressure = self.parsed(cgroup, "memory.pressure", pressure);
        stats.cpu_pressure = self.parsed(cgroup, "cpu.pressure", pressure);
        stats.cpu = self.parsed(cgroup, "cpu.stat", parse_cpu_stat);
        stats.cpu_using = None;
        match stats.cpu {
            Ok(cpu) => {
                if let Some((then, earlier)) = *last_cpu {
                    stats.cpu_using = Some(threads(cpu.usage_usec, earlier, at - then));
                }
                *last_cpu = Some((at, cpu.usage_usec));
            }
            Err(_) => *last_cpu = None,
        }
    }

    fn read_file(&mut self, cgroup: &str, name: &str) -> Result<(), Unavailable> {
        let Some(root) = &self.root else {
            return Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
        };
        self.path.clear();
        let _ = write!(self.path, "{root}{cgroup}/{name}");
        Source::read_raw(Path::new(&self.path), &mut self.buf).map_err(|e| Unavailable::from(&e))
    }

    fn value<T: FromStr>(&mut self, cgroup: &str, name: &str) -> Result<T, Unavailable> {
        self.read_file(cgroup, name)?;
        self.buf
            .trim()
            .parse()
            .map_err(|_| Unavailable::Malformed { line: 1 })
    }

    fn parsed<T>(
        &mut self,
        cgroup: &str,
        name: &str,
        parse: impl FnOnce(&str) -> Result<T, ParseError>,
    ) -> Result<T, Unavailable> {
        self.read_file(cgroup, name)?;
        parse(&self.buf).map_err(|error| Unavailable::from(&error))
    }
}

/// Microseconds of CPU between two readings, as threads' worth of
/// `interval`.
fn threads(now: u64, earlier: u64, interval: Duration) -> f32 {
    if interval.is_zero() {
        return 0.0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a number of threads needs no more than f32's precision"
    )]
    let threads = (Duration::from_micros(now.saturating_sub(earlier)).as_secs_f64()
        / interval.as_secs_f64()) as f32;
    threads
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cgroup2_mount_wherever_it_is() {
        let unified = "sysfs /sys sysfs rw 0 0\ncgroup2 /sys/fs/cgroup cgroup2 rw,nsdelegate 0 0\n";
        assert_eq!(cgroup2_mount(unified).as_deref(), Some("/sys/fs/cgroup"));
        let hybrid = "tmpfs /sys/fs/cgroup tmpfs ro 0 0\n\
                      cgroup2 /sys/fs/cgroup/unified cgroup2 rw 0 0\n\
                      cgroup /sys/fs/cgroup/systemd cgroup rw,name=systemd 0 0\n";
        assert_eq!(
            cgroup2_mount(hybrid).as_deref(),
            Some("/sys/fs/cgroup/unified")
        );
        let legacy = "cgroup /sys/fs/cgroup/memory cgroup rw,memory 0 0\n";
        assert_eq!(cgroup2_mount(legacy), None);
        assert_eq!(cgroup2_mount(""), None);
        let escaped = "none /mnt/cg\\040two cgroup2 rw 0 0\n";
        assert_eq!(cgroup2_mount(escaped).as_deref(), Some("/mnt/cg two"));
        assert_eq!(unescape_mount("a\\9b"), "a\\9b", "not an escape");
        assert_eq!(unescape_mount("a\\+12"), "a\\+12", "a sign is not a digit");
    }

    #[test]
    fn memory_stat_keeps_what_it_knows() {
        let text = "anon 1024\nfile 2048\nkernel 64\nkernel_stack 8\nshmem 0\nfile_mapped 512\n\
                    sock 0\n";
        let memory = parse_memory_stat(text).unwrap();
        assert_eq!(memory.anon, Some(1024));
        assert_eq!(
            memory.unmapped_file(),
            Some(2048 - 512),
            "the mapped part is the processes'"
        );
        assert_eq!(memory.kernel, Some(64));
        assert_eq!(memory.zswap, None);
        assert_eq!(memory.kernel_memory(), Some(64), "`kernel`, with no `sock`");
        assert_eq!(
            parse_memory_stat(text.replace("sock 0", "sock 16").as_str())
                .unwrap()
                .kernel_memory(),
            Some(80),
            "network buffers are charged apart from `kernel`"
        );
        // Linux 5.17 has no `kernel` line: its parts stand for it.
        let older = "anon 1024\nfile 2048\nkernel_stack 8\npagetables 16\npercpu 4\n\
                     sock 2\nvmalloc 0\nslab 32\nslab_reclaimable 20\n";
        let memory = parse_memory_stat(older).unwrap();
        assert_eq!(memory.kernel, None);
        assert_eq!(memory.kernel_memory(), Some(8 + 16 + 4 + 32 + 2));
        assert_eq!(
            memory.unmapped_file(),
            Some(2048),
            "no `file_mapped`: all of it"
        );
        assert_eq!(parse_memory_stat("anon 1\n").unwrap().kernel_memory(), None);
        assert_eq!(
            parse_memory_stat("anon lots\n"),
            Err(ParseError::new(1, "`value` is not a count: \"lots\""))
        );
    }

    #[test]
    fn cpu_stat_needs_its_usage() {
        let text = "usage_usec 500\nuser_usec 300\nsystem_usec 200\nnr_periods 0\n";
        assert_eq!(
            parse_cpu_stat(text),
            Ok(CgroupCpu {
                usage_usec: 500,
                user_usec: 300,
                system_usec: 200
            })
        );
        assert!(parse_cpu_stat("nr_periods 0\n").is_err());
    }

    #[test]
    fn cpu_is_threads_worth() {
        assert!((threads(3_000_000, 1_000_000, Duration::from_secs(4)) - 0.5).abs() < 1e-6);
        assert!(threads(1, 2, Duration::from_secs(1)).abs() < f32::EPSILON);
    }
}
