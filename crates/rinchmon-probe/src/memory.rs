//! Memory from `/proc/meminfo`: how much there is, where it went, and the page
//! cache broken down. Every amount is in bytes.

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::source::Source;

/// What `/proc/meminfo` says at one moment, in bytes.
///
/// The kernel's names are given beside each field. Every field that is not an
/// `Option` is written by every kernel the probe supports (Linux 3.14 or
/// later, the first with `MemAvailable`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemInfo {
    /// Usable RAM: physical memory less what the kernel reserved at boot
    /// (`MemTotal`).
    pub total: u64,
    /// RAM holding nothing at all (`MemFree`).
    pub free: u64,
    /// The kernel's estimate of how much could be handed to programs without
    /// swapping: free memory plus the cache and slab it can drop
    /// (`MemAvailable`).
    pub available: u64,
    /// Block-device metadata cached outside any file (`Buffers`).
    pub buffers: u64,
    /// The page cache: file contents held in RAM, shared memory included,
    /// swap cache not (`Cached`).
    pub cached: u64,
    /// Pages swapped out and read back in that also still sit in swap, so
    /// dropping them costs no write (`SwapCached`).
    pub swap_cached: u64,
    /// Recently used anonymous and file pages, the last to be reclaimed
    /// (`Active`).
    pub active: u64,
    /// Less recently used anonymous and file pages, the first to be reclaimed
    /// (`Inactive`).
    pub inactive: u64,
    /// Recently used anonymous memory (`Active(anon)`).
    pub active_anon: u64,
    /// Less recently used anonymous memory (`Inactive(anon)`).
    pub inactive_anon: u64,
    /// Recently used page cache (`Active(file)`).
    pub active_file: u64,
    /// Less recently used page cache (`Inactive(file)`).
    pub inactive_file: u64,
    /// Page cache changed in memory and not yet written back (`Dirty`).
    pub dirty: u64,
    /// Page cache being written back now (`Writeback`).
    pub writeback: u64,
    /// Anonymous memory mapped into processes: heaps, stacks, private
    /// copies (`AnonPages`).
    pub anon_pages: u64,
    /// Files mapped into processes, such as libraries (`Mapped`).
    pub mapped: u64,
    /// Shared memory and tmpfs, counted in `cached` too (`Shmem`).
    pub shmem: u64,
    /// The kernel's own object caches (`Slab`).
    pub slab: u64,
    /// The part of `slab` the kernel can free under pressure
    /// (`SReclaimable`).
    pub slab_reclaimable: u64,
    /// The part of `slab` it cannot (`SUnreclaim`).
    pub slab_unreclaimable: u64,
    /// The kernel stacks of every thread (`KernelStack`).
    pub kernel_stack: u64,
    /// Page tables mapping processes' memory (`PageTables`).
    pub page_tables: u64,
    /// Swap space on every device (`SwapTotal`).
    pub swap_total: u64,
    /// Swap space unused (`SwapFree`).
    pub swap_free: u64,
    /// The compressed swap cache, on kernels built with zswap.
    pub zswap: Option<Zswap>,
    /// The huge page pool, on kernels built with hugetlbfs.
    pub huge_pages: Option<HugePages>,
}

impl MemInfo {
    /// RAM in use: everything that is neither free nor cheaply reclaimable,
    /// that is `total` less `available`.
    #[must_use]
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// Swap space in use.
    #[must_use]
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

/// zswap, the compressed cache in front of swap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Zswap {
    /// RAM the compressed pool takes (`Zswap`).
    pub pool: u64,
    /// What the pages in it took before compression (`Zswapped`).
    pub stored: u64,
}

/// The pool of explicitly reserved huge pages (hugetlbfs). Transparent huge
/// pages are not part of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HugePages {
    /// Pages in the pool (`HugePages_Total`).
    pub total: u64,
    /// Pages not allocated (`HugePages_Free`).
    pub free: u64,
    /// Pages promised to a mapping but not yet faulted in
    /// (`HugePages_Rsvd`).
    pub reserved: u64,
    /// Pages above the pool's set size (`HugePages_Surp`).
    pub surplus: u64,
    /// The size of one page, in bytes (`Hugepagesize`).
    pub page_size: u64,
}

/// The keys the probe reads, in the order of the slots `parse_meminfo` fills.
const KEYS: [&str; 31] = [
    "MemTotal",
    "MemFree",
    "MemAvailable",
    "Buffers",
    "Cached",
    "SwapCached",
    "Active",
    "Inactive",
    "Active(anon)",
    "Inactive(anon)",
    "Active(file)",
    "Inactive(file)",
    "Dirty",
    "Writeback",
    "AnonPages",
    "Mapped",
    "Shmem",
    "Slab",
    "SReclaimable",
    "SUnreclaim",
    "KernelStack",
    "PageTables",
    "SwapTotal",
    "SwapFree",
    "Zswap",
    "Zswapped",
    "HugePages_Total",
    "HugePages_Free",
    "HugePages_Rsvd",
    "HugePages_Surp",
    "Hugepagesize",
];

/// Parses `/proc/meminfo` into `into`.
///
/// Keys the probe does not use are skipped, so newer kernels with more keys
/// parse. Amounts in `kB` are turned into bytes; the huge page counts have no
/// unit and are kept as counts.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a key the probe uses is malformed
/// or has a unit other than `kB`, or when a key every kernel writes is
/// absent (named with line 1). Of an optional group (zswap, huge pages),
/// either every key or none must be present.
pub fn parse_meminfo(text: &str, into: &mut MemInfo) -> Result<(), ParseError> {
    let mut values = [None; KEYS.len()];
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let Some((key, rest)) = line.split_once(':') else {
            if line.trim().is_empty() {
                continue;
            }
            return Err(ParseError::new(number, format!("no `:` in {line:?}")));
        };
        let Some(slot) = KEYS.iter().position(|known| *known == key) else {
            continue;
        };
        values[slot] = Some(parse_amount(rest, number, key)?);
    }
    let get = |key: &str| KEYS.iter().position(|k| *k == key).and_then(|i| values[i]);
    let required =
        |key: &str| get(key).ok_or_else(|| ParseError::new(1, format!("`{key}` is missing")));
    *into = MemInfo {
        total: required("MemTotal")?,
        free: required("MemFree")?,
        available: required("MemAvailable")?,
        buffers: required("Buffers")?,
        cached: required("Cached")?,
        swap_cached: required("SwapCached")?,
        active: required("Active")?,
        inactive: required("Inactive")?,
        active_anon: required("Active(anon)")?,
        inactive_anon: required("Inactive(anon)")?,
        active_file: required("Active(file)")?,
        inactive_file: required("Inactive(file)")?,
        dirty: required("Dirty")?,
        writeback: required("Writeback")?,
        anon_pages: required("AnonPages")?,
        mapped: required("Mapped")?,
        shmem: required("Shmem")?,
        slab: required("Slab")?,
        slab_reclaimable: required("SReclaimable")?,
        slab_unreclaimable: required("SUnreclaim")?,
        kernel_stack: required("KernelStack")?,
        page_tables: required("PageTables")?,
        swap_total: required("SwapTotal")?,
        swap_free: required("SwapFree")?,
        zswap: group(&["Zswap", "Zswapped"], get)?.map(|[pool, stored]| Zswap { pool, stored }),
        huge_pages: group(
            &[
                "HugePages_Total",
                "HugePages_Free",
                "HugePages_Rsvd",
                "HugePages_Surp",
                "Hugepagesize",
            ],
            get,
        )?
        .map(|[total, free, reserved, surplus, page_size]| HugePages {
            total,
            free,
            reserved,
            surplus,
            page_size,
        }),
    };
    Ok(())
}

/// The values of `keys`, when all are present; `None` when none are.
fn group<const N: usize>(
    keys: &[&str; N],
    get: impl Fn(&str) -> Option<u64>,
) -> Result<Option<[u64; N]>, ParseError> {
    let values = keys.map(&get);
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut out = [0; N];
    for ((slot, value), key) in out.iter_mut().zip(values).zip(keys) {
        *slot = value.ok_or_else(|| {
            ParseError::new(1, format!("`{key}` is missing beside `{}`", keys[0]))
        })?;
    }
    Ok(Some(out))
}

/// Parses `   123 kB` into bytes, or a bare `   123` as it is.
fn parse_amount(rest: &str, line: usize, key: &str) -> Result<u64, ParseError> {
    let mut fields = rest.split_ascii_whitespace();
    let amount = crate::parse::counter(fields.next(), line, key)?;
    match (fields.next(), fields.next()) {
        (None, None) => Ok(amount),
        (Some("kB"), None) => amount
            .checked_mul(1024)
            .ok_or_else(|| ParseError::new(line, format!("`{key}` is too large: {amount} kB"))),
        _ => Err(ParseError::new(
            line,
            format!("`{key}` has an unknown unit: {:?}", rest.trim()),
        )),
    }
}

/// Reads `/proc/meminfo` again on each [`sample`](Self::sample), reusing its
/// buffer, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct MemInfoReader {
    file: ParsedFile<MemInfo>,
}

impl MemInfoReader {
    /// A reader of `source`'s `proc/meminfo`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("meminfo")),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&MemInfo, ProbeError> {
        self.file.sample(parse_meminfo)
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
