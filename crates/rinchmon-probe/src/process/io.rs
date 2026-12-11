//! A process's storage I/O, from `/proc/<pid>/io`.
//!
//! The kernel counts, per process, the bytes it caused to be read from and
//! written to storage (`read_bytes`, `write_bytes`), as against those it
//! passed through `read` and `write` calls (`rchar`, `wchar`), which count
//! pipes, sockets and reads served from the page cache too. The storage
//! counts are the ones the Disks card adds up across the machine, so a
//! process's are what it contributes there. `write_bytes` counts a page
//! when the process dirties it, so a write is counted before it reaches
//! the disk, and a file truncated before then is counted in
//! `cancelled_write_bytes` as well (Documentation/filesystems/proc.rst,
//! "/proc/<pid>/io").
//!
//! The file is readable only by the process's owner (and with the
//! `CAP_SYS_PTRACE` capability): another user's process has no I/O to
//! show without privilege.

use crate::error::ParseError;
use crate::parse::counter;

/// What a process caused to be read from and written to storage, since it
/// started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IoCounters {
    /// Bytes it caused to be fetched from storage.
    pub read_bytes: u64,
    /// Bytes it caused to be sent to storage, counted when it dirtied
    /// them, less those it cancelled by truncating them before they were
    /// written (`cancelled_write_bytes`).
    pub write_bytes: u64,
}

/// Parses `/proc/<pid>/io`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when `read_bytes` or `write_bytes` is
/// missing, or a line the probe uses is not a count.
pub fn parse_io(text: &str) -> Result<IoCounters, ParseError> {
    let mut read = None;
    let mut written = None;
    let mut cancelled = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "read_bytes" => &mut read,
            "write_bytes" => &mut written,
            "cancelled_write_bytes" => {
                cancelled = counter(Some(value.trim()), number, key)?;
                continue;
            }
            _ => continue,
        };
        *slot = Some(counter(Some(value.trim()), number, key)?);
    }
    let missing = |name: &str| ParseError::new(1, format!("no `{name}` line"));
    Ok(IoCounters {
        read_bytes: read.ok_or_else(|| missing("read_bytes"))?,
        write_bytes: written
            .ok_or_else(|| missing("write_bytes"))?
            .saturating_sub(cancelled),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a 6.x kernel writes it.
    const IO: &str = "rchar: 323934931\nwchar: 323929600\nsyscr: 632687\nsyscw: 632675\n\
                      read_bytes: 1974272\nwrite_bytes: 322560\ncancelled_write_bytes: 4096\n";

    #[test]
    fn storage_bytes_less_the_cancelled_writes() {
        assert_eq!(
            parse_io(IO),
            Ok(IoCounters {
                read_bytes: 1_974_272,
                write_bytes: 318_464,
            })
        );
    }

    #[test]
    fn a_missing_or_malformed_count_is_an_error() {
        assert!(parse_io("rchar: 1\n").is_err());
        assert!(parse_io("read_bytes: x\nwrite_bytes: 1\n").is_err());
        // Without the cancelled count (a kernel that does not write it),
        // nothing is taken off.
        assert_eq!(
            parse_io("read_bytes: 5\nwrite_bytes: 7\n").map(|io| io.write_bytes),
            Ok(7)
        );
    }
}
