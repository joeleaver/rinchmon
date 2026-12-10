//! Paging counters from `/proc/vmstat`: faults, swapping, disk paging,
//! reclaim and OOM kills, the counters that explain memory pressure.

use std::time::Duration;

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::parse;
use crate::rate::per_second;
use crate::source::Source;

/// Paging counters since boot.
///
/// Reading it needs a kernel built with `CONFIG_VM_EVENT_COUNTERS`, as every
/// distribution's is: without it the event counters are not written at all.
///
/// Counts of pages are in the kernel's page size (4 KiB on x86-64), which
/// `/proc/vmstat` does not state; amounts read from and written to disk are
/// in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VmStat {
    /// Page faults of every kind (`pgfault`).
    pub faults: u64,
    /// Faults that had to wait for a read from disk or swap
    /// (`pgmajfault`). Included in `faults`.
    pub major_faults: u64,
    /// Pages read back in from swap (`pswpin`).
    pub swapped_in: u64,
    /// Pages written out to swap (`pswpout`).
    pub swapped_out: u64,
    /// Bytes read from block devices, by the page cache and swap
    /// (`pgpgin`, which the kernel gives in KiB).
    pub paged_in: u64,
    /// Bytes written to block devices (`pgpgout`, in KiB).
    pub paged_out: u64,
    /// Page reclaim, on Linux 4.8 or later, which count it per node.
    pub reclaim: Option<Reclaim>,
    /// Processes the out-of-memory killer killed (`oom_kill`), on Linux 4.13
    /// or later.
    pub oom_kills: Option<u64>,
}

/// Page reclaim since boot, in pages. kswapd reclaims in the background;
/// direct reclaim is done by a program that is made to wait for memory, so
/// it is the one that stalls. Reclaim by khugepaged and proactive reclaim
/// (`memory.reclaim`), which newer kernels count apart, are not included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reclaim {
    /// Pages kswapd looked at (`pgscan_kswapd`).
    pub scanned_kswapd: u64,
    /// Pages looked at in direct reclaim (`pgscan_direct`).
    pub scanned_direct: u64,
    /// Pages kswapd freed (`pgsteal_kswapd`).
    pub stolen_kswapd: u64,
    /// Pages freed in direct reclaim (`pgsteal_direct`).
    pub stolen_direct: u64,
}

impl VmStat {
    /// How fast each counter grew between `earlier` and `self`, taken
    /// `interval` apart.
    ///
    /// A counter that went backwards is read as no growth, and a zero
    /// interval gives zero rates. Reclaim and OOM kills are given only when
    /// both samples have them.
    #[must_use]
    pub fn rates_since(&self, earlier: &VmStat, interval: Duration) -> VmRates {
        let rate = |later, before| per_second(later, before, interval);
        let major = self.major_faults.saturating_sub(earlier.major_faults);
        let all = self.faults.saturating_sub(earlier.faults);
        VmRates {
            minor_faults: per_second(all.saturating_sub(major), 0, interval),
            major_faults: per_second(major, 0, interval),
            swapped_in: rate(self.swapped_in, earlier.swapped_in),
            swapped_out: rate(self.swapped_out, earlier.swapped_out),
            paged_in: rate(self.paged_in, earlier.paged_in),
            paged_out: rate(self.paged_out, earlier.paged_out),
            reclaim: self
                .reclaim
                .zip(earlier.reclaim)
                .map(|(now, then)| ReclaimRates {
                    scanned_kswapd: rate(now.scanned_kswapd, then.scanned_kswapd),
                    scanned_direct: rate(now.scanned_direct, then.scanned_direct),
                    stolen_kswapd: rate(now.stolen_kswapd, then.stolen_kswapd),
                    stolen_direct: rate(now.stolen_direct, then.stolen_direct),
                }),
            oom_kills: self
                .oom_kills
                .zip(earlier.oom_kills)
                .map(|(now, then)| now.saturating_sub(then)),
        }
    }
}

/// How fast the paging counters grew over an interval, per second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VmRates {
    /// Faults served without waiting for disk, per second.
    pub minor_faults: f64,
    /// Faults that waited for disk or swap, per second.
    pub major_faults: f64,
    /// Pages read in from swap, per second.
    pub swapped_in: f64,
    /// Pages written out to swap, per second.
    pub swapped_out: f64,
    /// Bytes read from block devices, per second.
    pub paged_in: f64,
    /// Bytes written to block devices, per second.
    pub paged_out: f64,
    /// Page reclaim, when both samples had it.
    pub reclaim: Option<ReclaimRates>,
    /// Processes the OOM killer killed during the interval (a count, not a
    /// rate), when both samples had it.
    pub oom_kills: Option<u64>,
}

/// Page reclaim over an interval, in pages per second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReclaimRates {
    /// Pages kswapd looked at.
    pub scanned_kswapd: f64,
    /// Pages looked at in direct reclaim.
    pub scanned_direct: f64,
    /// Pages kswapd freed.
    pub stolen_kswapd: f64,
    /// Pages freed in direct reclaim.
    pub stolen_direct: f64,
}

/// The keys the probe reads, in the order of the slots `parse_vmstat` fills.
const KEYS: [&str; 11] = [
    "pgfault",
    "pgmajfault",
    "pswpin",
    "pswpout",
    "pgpgin",
    "pgpgout",
    "pgscan_kswapd",
    "pgscan_direct",
    "pgsteal_kswapd",
    "pgsteal_direct",
    "oom_kill",
];

/// Parses `/proc/vmstat` into `into`.
///
/// Counters the probe does not use are skipped.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a counter the probe uses is not a
/// count, or when one every supported kernel writes is absent (named with
/// line 1). The four reclaim counters must be all present or all absent.
pub fn parse_vmstat(text: &str, into: &mut VmStat) -> Result<(), ParseError> {
    let mut values = [None; KEYS.len()];
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let Some(key) = fields.next() else { continue };
        let Some(slot) = KEYS.iter().position(|known| *known == key) else {
            continue;
        };
        values[slot] = Some(parse::counter(fields.next(), number, key)?);
    }
    let get = |key: &str| KEYS.iter().position(|k| *k == key).and_then(|i| values[i]);
    let required =
        |key: &str| get(key).ok_or_else(|| ParseError::new(1, format!("`{key}` is missing")));
    let kib = |key: &str| {
        required(key)?
            .checked_mul(1024)
            .ok_or_else(|| ParseError::new(1, format!("`{key}` is too large")))
    };
    let reclaim_keys = [
        "pgscan_kswapd",
        "pgscan_direct",
        "pgsteal_kswapd",
        "pgsteal_direct",
    ];
    let reclaim = if reclaim_keys.iter().all(|key| get(key).is_none()) {
        None
    } else {
        Some(Reclaim {
            scanned_kswapd: required("pgscan_kswapd")?,
            scanned_direct: required("pgscan_direct")?,
            stolen_kswapd: required("pgsteal_kswapd")?,
            stolen_direct: required("pgsteal_direct")?,
        })
    };
    *into = VmStat {
        faults: required("pgfault")?,
        major_faults: required("pgmajfault")?,
        swapped_in: required("pswpin")?,
        swapped_out: required("pswpout")?,
        paged_in: kib("pgpgin")?,
        paged_out: kib("pgpgout")?,
        reclaim,
        oom_kills: get("oom_kill"),
    };
    Ok(())
}

/// Reads `/proc/vmstat` again on each [`sample`](Self::sample), reusing its
/// buffer, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct VmStatReader {
    file: ParsedFile<VmStat>,
}

impl VmStatReader {
    /// A reader of `source`'s `proc/vmstat`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("vmstat")),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&VmStat, ProbeError> {
        self.file.sample(parse_vmstat)
    }
}

#[cfg(test)]
#[path = "vmstat_tests.rs"]
mod tests;
