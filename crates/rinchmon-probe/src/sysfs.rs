//! Reading sysfs: one value per attribute file, and directories listed once
//! when a collector discovers its devices.

use std::cmp::Ordering;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::str::FromStr;

use crate::error::{ProbeError, Unavailable};
use crate::source::Source;

/// What a single-value attribute holds when it is not what the kernel
/// writes: attribute files are one line.
const MALFORMED: Unavailable = Unavailable::Malformed { line: 1 };

/// Reads the attribute at `path` into `buf`, replacing what `buf` held.
/// Contents that are not UTF-8 were read but are not what the kernel
/// writes, so they are [`Unavailable::Malformed`]. A failure allocates
/// nothing.
pub(crate) fn read_attr(path: &Path, buf: &mut String) -> Result<(), Unavailable> {
    Source::read_raw(path, buf).map_err(|error| match error.kind() {
        ErrorKind::InvalidData => MALFORMED,
        _ => Unavailable::from(&error),
    })
}

/// Reads and parses the attribute at `path`, a file the item has.
pub(crate) fn read_value<T: FromStr>(path: &Path, buf: &mut String) -> Result<T, Unavailable> {
    read_attr(path, buf)?;
    buf.trim().parse().map_err(|_| MALFORMED)
}

/// Reads and parses the attribute at `path`, a file not every driver
/// writes: `None` when it is missing.
pub(crate) fn read_optional<T: FromStr>(
    path: &Path,
    buf: &mut String,
) -> Option<Result<T, Unavailable>> {
    match read_value(path, buf) {
        Err(Unavailable::Unreadable(ErrorKind::NotFound)) => None,
        value => Some(value),
    }
}

/// Reads a text attribute while describing an item, trimmed: `None` when
/// the file is missing or holds only whitespace. Allocates.
pub(crate) fn read_text(path: &Path) -> Option<Result<String, Unavailable>> {
    let mut buf = String::new();
    match read_attr(path, &mut buf) {
        Ok(()) => {
            let text = buf.trim();
            (!text.is_empty()).then(|| Ok(text.to_owned()))
        }
        Err(Unavailable::Unreadable(ErrorKind::NotFound)) => None,
        Err(error) => Some(Err(error)),
    }
}

/// Whether `path` exists, while describing an item.
pub(crate) fn exists(path: &Path) -> Result<bool, Unavailable> {
    path.try_exists().map_err(|error| Unavailable::from(&error))
}

/// Whether an entry's `device` link, `link`, is there, whether or not it
/// leads anywhere. The kernel makes the link for a class device backed by
/// a device in the device tree (`device_add_class_symlinks` in
/// `drivers/base/core.c`), and not for one it makes in software (`wg0`,
/// `loop0`), so a link that is missing means the latter. One that is
/// there but leads nowhere is not one the kernel made: reading where it
/// leads then fails, and that is an error, not a device made in software.
pub(crate) fn has_device_link(link: &Path) -> Result<bool, Unavailable> {
    match std::fs::symlink_metadata(link) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Unavailable::from(&error)),
    }
}

/// Whether the device whose `power/runtime_status` is at `path` is runtime
/// suspended now.
///
/// Reading most attributes of a suspended device makes the driver wake it
/// (a sleeping discrete GPU would power up once a second to be watched), so
/// collectors check this first and leave a suspended device alone, and a
/// device whose state cannot be read too. A device without runtime power
/// management has no such file, or says `unsupported`: it is never
/// suspended. A device that suspends between this check and the reads
/// after it is woken once; only the driver could close that gap.
pub(crate) fn is_suspended(path: &Path, buf: &mut String) -> Result<bool, Unavailable> {
    match read_attr(path, buf) {
        Ok(()) => Ok(buf.trim() == "suspended"),
        Err(Unavailable::Unreadable(ErrorKind::NotFound)) => Ok(false),
        Err(error) => Err(error),
    }
}

/// The names in the directory at `path`, in natural order (`hwmon2` before
/// `hwmon10`). A missing directory has no entries: a system without the
/// class has no such devices. Names that are not UTF-8 are skipped; the
/// kernel does not make them for the classes the probe reads.
///
/// # Errors
///
/// [`ProbeError::Read`] when the directory exists but cannot be listed.
pub(crate) fn list_dir(path: &Path) -> Result<Vec<String>, ProbeError> {
    let read_error = |source: io::Error| ProbeError::Read {
        path: path.to_path_buf(),
        source,
    };
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(read_error(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        if let Ok(name) = entry.map_err(read_error)?.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort_by(|a, b| natural_cmp(a, b));
    Ok(names)
}

/// Orders names by their stem, then by the number they end in, so `card2`
/// comes before `card10`.
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a_stem, a_number) = split_number(a);
    let (b_stem, b_number) = split_number(b);
    a_stem
        .cmp(b_stem)
        .then(a_number.cmp(&b_number))
        .then(a.cmp(b))
}

/// A name's stem and the number it ends in, if it ends in one that fits.
fn split_number(name: &str) -> (&str, Option<u64>) {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (stem, name[stem.len()..].parse().ok())
}

#[cfg(test)]
#[path = "sysfs_tests.rs"]
mod tests;
