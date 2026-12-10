//! Reading sysfs: one value per attribute file, and directories listed once
//! when a collector discovers its devices.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::str::FromStr;

use crate::error::{ParseError, ProbeError};

/// Reads the attribute at `path` into `buf`, replacing what `buf` held.
///
/// Returns `false` when the file cannot be read. In sysfs that is how an
/// attribute says it has no value now: the file is absent on this device or
/// driver, the device went away between two reads, or the driver refused
/// the read (`ENODATA`, `EBUSY`, `EPERM`). Callers report that as "not
/// available" rather than failing the whole sample. No error is built, so
/// a failed read allocates nothing.
pub(crate) fn read_attr(path: &Path, buf: &mut String) -> bool {
    buf.clear();
    File::open(path)
        .and_then(|mut file| file.read_to_string(buf))
        .is_ok()
}

/// Parses an attribute's contents, ignoring the trailing newline.
///
/// # Errors
///
/// [`ProbeError::Parse`] naming `path` when the contents are not a `T`.
pub(crate) fn parse_attr<T: FromStr>(path: &Path, text: &str) -> Result<T, ProbeError> {
    let value = text.trim();
    value.parse().map_err(|_| ProbeError::Parse {
        path: path.to_path_buf(),
        source: ParseError::new(1, format!("not a number: {value:?}")),
    })
}

/// Reads and parses the attribute at `path`: `None` when it cannot be read
/// (see [`read_attr`]).
///
/// # Errors
///
/// [`ProbeError::Parse`] when the file was read but is not a `T`.
pub(crate) fn read_value<T: FromStr>(
    path: &Path,
    buf: &mut String,
) -> Result<Option<T>, ProbeError> {
    if read_attr(path, buf) {
        parse_attr(path, buf).map(Some)
    } else {
        Ok(None)
    }
}

/// Reads a text attribute, trimmed: `None` when it cannot be read or holds
/// only whitespace. Used at discovery, so it allocates.
pub(crate) fn read_text(path: &Path) -> Option<String> {
    let mut buf = String::new();
    if !read_attr(path, &mut buf) {
        return None;
    }
    let text = buf.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Whether the device whose `power/runtime_status` is at `path` is runtime
/// suspended.
///
/// Reading most attributes of a suspended device makes the driver wake it
/// (a sleeping discrete GPU would power up once a second to be watched), so
/// collectors check this first and leave a suspended device alone. A device
/// without runtime power management has no such file, or says
/// `unsupported`: it is never suspended. A device that suspends between
/// this check and the reads after it is woken once; only the driver could
/// close that gap.
pub(crate) fn is_suspended(path: &Path, buf: &mut String) -> bool {
    read_attr(path, buf) && buf.trim() == "suspended"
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
    let read_error = |source| ProbeError::Read {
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
mod tests {
    use super::*;

    #[test]
    fn natural_order_compares_trailing_numbers() {
        let mut names = vec!["hwmon10", "hwmon2", "card1", "hwmon1", "version"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["card1", "hwmon1", "hwmon2", "hwmon10", "version"]);
    }

    #[test]
    fn an_unreadable_attribute_has_no_value() {
        let dir = tempfile::tempdir().unwrap();
        let mut buf = String::from("stale");
        let value: Option<u64> = read_value(&dir.path().join("absent"), &mut buf).unwrap();
        assert_eq!(value, None);
    }

    #[test]
    fn a_garbled_attribute_is_a_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("size");
        std::fs::write(&path, "twelve\n").unwrap();
        let error = read_value::<u64>(&path, &mut String::new()).unwrap_err();
        assert!(matches!(error, ProbeError::Parse { path: p, .. } if p == path));
    }

    #[test]
    fn a_missing_directory_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            list_dir(&dir.path().join("absent")).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn runtime_status_says_whether_a_device_sleeps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime_status");
        let mut buf = String::new();
        assert!(!is_suspended(&path, &mut buf), "no file: never suspended");
        std::fs::write(&path, "suspended\n").unwrap();
        assert!(is_suspended(&path, &mut buf));
        std::fs::write(&path, "active\n").unwrap();
        assert!(!is_suspended(&path, &mut buf));
    }
}
