//! The probe's errors.

use std::path::PathBuf;

/// Why a collector could not take a sample.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    /// A file could not be opened or read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// What the system said.
        #[source]
        source: std::io::Error,
    },
    /// A file was read but its contents were not what the kernel writes.
    #[error("cannot parse {path}: {source}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// What was wrong with it.
        #[source]
        source: ParseError,
    },
}

/// What was wrong with a file's contents: the 1-based line and a description.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct ParseError {
    /// The 1-based line the problem is on.
    pub line: usize,
    /// What is wrong there.
    pub message: String,
}

impl ParseError {
    /// A problem on the 1-based `line`.
    #[must_use]
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

/// Why one item of a sample has no value, when the item can fail on its own
/// (one zram device, one pressure file) without failing the whole sample.
///
/// It is `Copy` and holds no path or message, so an item that keeps failing
/// costs no allocation on each sample; the reader that owns the item knows
/// its path. A value the hardware simply does not report is an `Option`
/// instead: that is not a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unavailable {
    /// The file could not be opened or read. A missing file is
    /// [`NotFound`](std::io::ErrorKind::NotFound): the device went away, or
    /// the kernel does not provide it.
    #[error("cannot be read: {0}")]
    Unreadable(std::io::ErrorKind),
    /// The file was read, but its contents were not what the kernel writes.
    #[error("malformed at line {line}")]
    Malformed {
        /// The 1-based line the problem is on.
        line: usize,
    },
}

impl From<&std::io::Error> for Unavailable {
    fn from(error: &std::io::Error) -> Self {
        Self::Unreadable(error.kind())
    }
}

impl From<&ParseError> for Unavailable {
    fn from(error: &ParseError) -> Self {
        Self::Malformed { line: error.line }
    }
}

impl From<&ProbeError> for Unavailable {
    fn from(error: &ProbeError) -> Self {
        match error {
            ProbeError::Read { source, .. } => source.into(),
            ProbeError::Parse { source, .. } => source.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn failures_become_unavailable() {
        let missing = Error::from(ErrorKind::NotFound);
        assert_eq!(
            Unavailable::from(&missing),
            Unavailable::Unreadable(ErrorKind::NotFound)
        );
        let parse = ParseError::new(3, "bad");
        assert_eq!(
            Unavailable::from(&parse),
            Unavailable::Malformed { line: 3 }
        );
        let read = ProbeError::Read {
            path: PathBuf::from("/x"),
            source: Error::from(ErrorKind::PermissionDenied),
        };
        assert_eq!(
            Unavailable::from(&read),
            Unavailable::Unreadable(ErrorKind::PermissionDenied)
        );
        let parsed = ProbeError::Parse {
            path: PathBuf::from("/x"),
            source: parse,
        };
        assert_eq!(
            Unavailable::from(&parsed),
            Unavailable::Malformed { line: 3 }
        );
    }
}
