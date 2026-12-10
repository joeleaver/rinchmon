//! Swap devices from `/proc/swaps`.

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::parse;
use crate::source::Source;

/// What a swap area lives on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SwapKind {
    /// A block device: a disk partition, or a zram device.
    #[default]
    Partition,
    /// A file on a filesystem.
    File,
}

/// One swap area in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwapDevice {
    /// The device or file, such as `/dev/zram0` or `/swapfile`.
    pub path: String,
    /// What it lives on.
    pub kind: SwapKind,
    /// Its size, in bytes.
    pub size: u64,
    /// How much of it holds swapped-out pages, in bytes.
    pub used: u64,
    /// Its priority: higher is used first, and areas of equal priority are
    /// used in turn.
    pub priority: i32,
}

/// Parses `/proc/swaps` into `into`, one entry per swap area in the kernel's
/// order.
///
/// Entries already in `into` are reused, keeping their path's storage, so
/// parsing the same areas again allocates nothing. When parsing fails,
/// `into` is left partly updated and should not be used.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when a field is missing or malformed.
pub fn parse_swaps(text: &str, into: &mut Vec<SwapDevice>) -> Result<(), ParseError> {
    let mut count = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let Some(path) = fields.next() else { continue };
        if number == 1 && path == "Filename" {
            continue;
        }
        if count == into.len() {
            into.push(SwapDevice::default());
        }
        let device = &mut into[count];
        unescape_into(path, &mut device.path)
            .ok_or_else(|| ParseError::new(number, format!("bad escape in {path:?}")))?;
        device.kind = match fields.next() {
            Some("partition") => SwapKind::Partition,
            Some("file") => SwapKind::File,
            Some(other) => {
                return Err(ParseError::new(number, format!("unknown type {other:?}")));
            }
            None => return Err(ParseError::new(number, "`type` is missing")),
        };
        device.size = kib(fields.next(), number, "size")?;
        device.used = kib(fields.next(), number, "used")?;
        let priority = fields
            .next()
            .ok_or_else(|| ParseError::new(number, "`priority` is missing"))?;
        device.priority = priority.parse().map_err(|_| {
            ParseError::new(number, format!("`priority` is not a number: {priority:?}"))
        })?;
        count += 1;
    }
    into.truncate(count);
    Ok(())
}

fn kib(field: Option<&str>, line: usize, name: &str) -> Result<u64, ParseError> {
    parse::counter(field, line, name)?
        .checked_mul(1024)
        .ok_or_else(|| ParseError::new(line, format!("`{name}` is too large")))
}

/// Writes `field` into `out` with the kernel's octal escapes (`\040` for a
/// space) decoded. `None` when an escape is malformed or is not ASCII, which
/// the kernel never writes: it escapes only space, tab, newline and `\`.
fn unescape_into(field: &str, out: &mut String) -> Option<()> {
    out.clear();
    let mut rest = field;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let digits = rest.get(at + 1..at + 4)?;
        if !digits.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            return None;
        }
        let code = u8::from_str_radix(digits, 8).ok().filter(u8::is_ascii)?;
        out.push(char::from(code));
        rest = &rest[at + 4..];
    }
    out.push_str(rest);
    Some(())
}

/// Reads `/proc/swaps` again on each [`sample`](Self::sample), reusing its
/// buffers, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct SwapsReader {
    file: ParsedFile<Vec<SwapDevice>>,
}

impl SwapsReader {
    /// A reader of `source`'s `proc/swaps`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("swaps")),
        }
    }

    /// Reads and parses the file now: every swap area in use, none when
    /// swap is off.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&[SwapDevice], ProbeError> {
        self.file.sample(parse_swaps).map(Vec::as_slice)
    }
}

#[cfg(test)]
#[path = "swap_tests.rs"]
mod tests;
