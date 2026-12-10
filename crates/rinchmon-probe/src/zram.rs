//! zram devices, compressed block devices in RAM, from
//! `/sys/block/zram*/mm_stat`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{ParseError, ProbeError};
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZramDevice {
    /// Its name under `/sys/block`, such as `zram0`.
    pub name: String,
    /// What it holds.
    pub stats: ZramStats,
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

    /// Lists `/sys/block` again for zram devices, in the kernel's numbering.
    /// No `/sys/block` at all is read as no devices.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the directory cannot be listed.
    pub fn rescan(&mut self) -> Result<(), ProbeError> {
        self.scanned = true;
        self.paths.clear();
        self.devices.clear();
        let read_error = |source| ProbeError::Read {
            path: self.block.clone(),
            source,
        };
        let entries = match std::fs::read_dir(&self.block) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(read_error(error)),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(read_error)?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Some(id) = zram_id(&name) {
                found.push((id, name));
            }
        }
        found.sort_unstable();
        for (_, name) in found {
            self.paths.push(self.block.join(&name).join("mm_stat"));
            self.devices.push(ZramDevice {
                name,
                stats: ZramStats::default(),
            });
        }
        Ok(())
    }

    /// Reads every known device's `mm_stat` now, listing the devices first
    /// if this is the first sample or one of them has gone.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the directory cannot be listed or a file
    /// cannot be read, and [`ProbeError::Parse`] when a file's contents are
    /// not what the kernel writes.
    pub fn sample(&mut self) -> Result<&[ZramDevice], ProbeError> {
        if !self.scanned {
            self.rescan()?;
        }
        match self.read_all() {
            Err(ProbeError::Read { source, .. }) if source.kind() == ErrorKind::NotFound => {
                self.rescan()?;
                self.read_all()?;
            }
            other => other?,
        }
        Ok(&self.devices)
    }

    fn read_all(&mut self) -> Result<(), ProbeError> {
        for (path, device) in self.paths.iter().zip(&mut self.devices) {
            read_mm_stat(path, &mut self.buf, &mut device.stats)?;
        }
        Ok(())
    }
}

fn read_mm_stat(path: &Path, buf: &mut String, into: &mut ZramStats) -> Result<(), ProbeError> {
    Source::read_into(path, buf)?;
    parse_mm_stat(buf, into).map_err(|source| ProbeError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// The number of a block device named `zram<N>`.
fn zram_id(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("zram")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
#[path = "zram_tests.rs"]
mod tests;
