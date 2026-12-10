//! zram devices, compressed block devices in RAM, from
//! `/sys/block/zram*/mm_stat`.

use std::io::ErrorKind;
use std::path::PathBuf;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::parse;
use crate::source::Source;

/// How much one zram device holds and what it costs, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZramStats {
    /// What the data stored would take uncompressed (`orig_data_size`).
    pub original: u64,
    /// What it takes compressed (`compr_data_size`).
    pub compressed: u64,
    /// RAM the device uses, the allocator's overhead included
    /// (`mem_used_total`). This is what zram costs.
    pub memory_used: u64,
}

impl ZramStats {
    /// How many times smaller the data is in RAM than it would be
    /// uncompressed: `original / memory_used`. `None` while the device holds
    /// nothing.
    #[must_use]
    pub fn ratio(&self) -> Option<f64> {
        if self.memory_used == 0 {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a ratio needs no more than f64's 53 bits of precision"
        )]
        let ratio = self.original as f64 / self.memory_used as f64;
        Some(ratio)
    }
}

/// One zram device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZramDevice {
    /// Its name under `/sys/block`, such as `zram0`.
    pub name: String,
    /// What it holds, or why its `mm_stat` could not be read. One device
    /// failing leaves the others.
    pub stats: Result<ZramStats, Unavailable>,
}

/// Parses a zram device's `mm_stat` into `into`.
///
/// The file is one line of counters; the probe uses the first three, so the
/// ones later kernels add are skipped.
///
/// # Errors
///
/// A [`ParseError`] when one of the first three counters is missing or
/// malformed.
pub fn parse_mm_stat(text: &str, into: &mut ZramStats) -> Result<(), ParseError> {
    let mut fields = text.split_ascii_whitespace();
    let mut next = |name| parse::counter(fields.next(), 1, name);
    *into = ZramStats {
        original: next("orig_data_size")?,
        compressed: next("compr_data_size")?,
        memory_used: next("mem_used_total")?,
    };
    Ok(())
}

/// Reads every zram device's `mm_stat` on each [`sample`](Self::sample),
/// reusing its buffers.
///
/// The devices are found by listing `/sys/block` on the first sample, again
/// when one of them has gone, and whenever [`rescan`](Self::rescan) is
/// called; between those a sample reads only the devices already known, so
/// a steady sample allocates nothing. Listing a directory allocates, so a
/// device added later is seen at the next `rescan`, not by itself.
#[derive(Debug)]
pub struct ZramReader {
    block: PathBuf,
    scanned: bool,
    paths: Vec<PathBuf>,
    devices: Vec<ZramDevice>,
    buf: String,
}

impl ZramReader {
    /// A reader of the zram devices under `source`'s `sys/block`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            block: source.sys_path("block"),
            scanned: false,
            paths: Vec::new(),
            devices: Vec::new(),
            buf: String::new(),
        }
    }

    /// Lists `/sys/block` again for zram devices, in natural order (`zram2`
    /// before `zram10`).
    /// No `/sys/block` at all is read as no devices.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the directory cannot be listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.scanned = true;
        self.paths.clear();
        self.devices.clear();
        for name in crate::sysfs::list_dir(&self.block)? {
            if !is_zram(&name) {
                continue;
            }
            self.paths.push(self.block.join(&name).join("mm_stat"));
            self.devices.push(ZramDevice {
                name,
                stats: Err(Unavailable::Unreadable(ErrorKind::NotFound)),
            });
        }
        Ok(())
    }

    /// Reads every known device's `mm_stat` now, listing the devices first
    /// if this is the first sample or one of them has gone. A device whose
    /// file cannot be read or parsed is kept, its stats [`Unavailable`].
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/sys/block` exists but cannot be listed.
    pub fn sample(&mut self) -> Result<&[ZramDevice], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        if self.read_all() {
            self.rescan()?;
            self.read_all();
        }
        Ok(&self.devices)
    }

    /// Reads every device's stats; `true` when one of the devices has gone.
    fn read_all(&mut self) -> bool {
        let mut gone = false;
        for (path, device) in self.paths.iter().zip(&mut self.devices) {
            let stats = match Source::read_raw(path, &mut self.buf) {
                Ok(()) => {
                    let mut stats = ZramStats::default();
                    parse_mm_stat(&self.buf, &mut stats)
                        .map(|()| stats)
                        .map_err(|error| Unavailable::from(&error))
                }
                Err(error) => Err(Unavailable::from(&error)),
            };
            // A missing `mm_stat` in a device that is still there (a kernel
            // before 4.1 has none) is only unavailable; a missing device
            // directory means the device was removed.
            gone |= stats == Err(Unavailable::Unreadable(ErrorKind::NotFound))
                && path.parent().is_some_and(|dir| !dir.exists());
            device.stats = stats;
        }
        gone
    }
}

/// Whether a block device's name is `zram<N>`.
fn is_zram(name: &str) -> bool {
    name.strip_prefix("zram")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
#[path = "zram_tests.rs"]
mod tests;
