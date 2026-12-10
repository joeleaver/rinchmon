//! The machine's name, from `/proc/sys/kernel/hostname`.

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::source::Source;

/// Parses `/proc/sys/kernel/hostname` (`desktop\n`) into `into`, replacing
/// what it held and reusing its buffer.
///
/// # Errors
///
/// A [`ParseError`] when the file holds no name, or more than one line.
pub fn parse_hostname(text: &str, into: &mut String) -> Result<(), ParseError> {
    let name = text.strip_suffix('\n').unwrap_or(text);
    if name.is_empty() {
        return Err(ParseError::new(1, "the host name is empty"));
    }
    if name.contains('\n') {
        return Err(ParseError::new(2, "the host name is more than one line"));
    }
    into.clear();
    into.push_str(name);
    Ok(())
}

/// What the kernel writes while no host name is set, early in boot or in a
/// bare container.
const UNSET: &str = "(none)";

/// Reads the host name again on each [`sample`](Self::sample), reusing its
/// buffers, so a steady sample allocates nothing. The name can change while
/// the system runs (`hostnamectl hostname`), so it is not read only once.
#[derive(Debug)]
pub struct HostnameReader {
    file: ParsedFile<String>,
}

impl HostnameReader {
    /// A reader of `source`'s `proc/sys/kernel/hostname`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("sys/kernel/hostname")),
        }
    }

    /// Reads and parses the file now: the host name, or `None` while none
    /// is set (the kernel writes `(none)` then).
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when it holds no name.
    pub fn sample(&mut self) -> Result<Option<&str>, ProbeError> {
        let name = self.file.sample(parse_hostname)?;
        Ok((name != UNSET).then_some(name.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{desktop, scratch, write};

    fn hostname(text: &str) -> Result<String, ParseError> {
        let mut name = String::new();
        parse_hostname(text, &mut name).map(|()| name)
    }

    #[test]
    fn reads_a_real_hostname() {
        let mut reader = HostnameReader::new(&desktop());
        assert_eq!(reader.sample().unwrap(), Some("desktop"));
    }

    #[test]
    fn the_newline_is_not_part_of_the_name() {
        assert_eq!(hostname("box.example.org\n").unwrap(), "box.example.org");
        assert_eq!(hostname("box").unwrap(), "box");
    }

    #[test]
    fn an_empty_or_multi_line_file_is_an_error() {
        assert_eq!(
            hostname("\n"),
            Err(ParseError::new(1, "the host name is empty"))
        );
        assert_eq!(
            hostname(""),
            Err(ParseError::new(1, "the host name is empty"))
        );
        assert_eq!(
            hostname("a\nb\n"),
            Err(ParseError::new(2, "the host name is more than one line"))
        );
    }

    #[test]
    fn a_renamed_host_is_read_again() {
        let (dir, source) = scratch();
        write(&dir, "proc/sys/kernel/hostname", "before\n");
        let mut reader = HostnameReader::new(&source);
        assert_eq!(reader.sample().unwrap(), Some("before"));
        write(&dir, "proc/sys/kernel/hostname", "after\n");
        assert_eq!(reader.sample().unwrap(), Some("after"));
        write(&dir, "proc/sys/kernel/hostname", "(none)\n");
        assert_eq!(reader.sample().unwrap(), None);
    }

    #[test]
    fn a_missing_file_is_a_read_error() {
        let (_dir, source) = scratch();
        let mut reader = HostnameReader::new(&source);
        assert!(matches!(reader.sample(), Err(ProbeError::Read { .. })));
    }
}
