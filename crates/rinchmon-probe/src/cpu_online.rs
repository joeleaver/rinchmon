//! How many CPUs are online now, from `/sys/devices/system/cpu/online`.

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::source::Source;

/// Parses a CPU list (`0-31`, `0,2-5,7`), as the kernel writes it in
/// `/sys/devices/system/cpu/online`, into the number of CPUs it names.
///
/// # Errors
///
/// A [`ParseError`] when the list is empty, a CPU number is not a number,
/// a range runs backwards, or the ranges are not in ascending order without
/// overlap, as the kernel writes them.
pub fn parse_cpu_count(text: &str, into: &mut u32) -> Result<(), ParseError> {
    let list = text.strip_suffix('\n').unwrap_or(text);
    if list.is_empty() {
        return Err(ParseError::new(1, "the CPU list is empty"));
    }
    let mut count = 0_u32;
    let mut next_free = 0_u32;
    for range in list.split(',') {
        let (low, high) = range.split_once('-').unwrap_or((range, range));
        let low = cpu(low)?;
        let high = cpu(high)?;
        if high < low {
            return Err(ParseError::new(1, format!("{range:?} runs backwards")));
        }
        if low < next_free {
            return Err(ParseError::new(1, format!("{range:?} is out of order")));
        }
        next_free = high.saturating_add(1);
        count = (high - low)
            .checked_add(1)
            .and_then(|cpus| count.checked_add(cpus))
            .ok_or_else(|| ParseError::new(1, "too many CPUs"))?;
    }
    *into = count;
    Ok(())
}

fn cpu(field: &str) -> Result<u32, ParseError> {
    field
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| field.parse().ok())
        .flatten()
        .ok_or_else(|| ParseError::new(1, format!("{field:?} is not a CPU number")))
}

/// Reads the number of online CPUs again on each [`sample`](Self::sample),
/// reusing its buffer, so a steady sample allocates nothing. CPUs can be
/// taken offline and brought back while the system runs, so the count is
/// not read only once.
#[derive(Debug)]
pub struct OnlineCpusReader {
    file: ParsedFile<u32>,
}

impl OnlineCpusReader {
    /// A reader of `source`'s `sys/devices/system/cpu/online`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.sys_path("devices/system/cpu/online")),
        }
    }

    /// Reads and parses the file now: the number of CPUs online.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not a CPU list.
    pub fn sample(&mut self) -> Result<u32, ProbeError> {
        self.file.sample(parse_cpu_count).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{desktop, fixture, scratch, write};

    fn count(text: &str) -> Result<u32, ParseError> {
        let mut count = 0;
        parse_cpu_count(text, &mut count).map(|()| count)
    }

    #[test]
    fn reads_real_cpu_lists() {
        assert_eq!(OnlineCpusReader::new(&desktop()).sample().unwrap(), 32);
        assert_eq!(
            OnlineCpusReader::new(&fixture("two-cpus"))
                .sample()
                .unwrap(),
            2
        );
    }

    #[test]
    fn lists_with_gaps_count_each_cpu() {
        assert_eq!(count("0\n"), Ok(1));
        assert_eq!(count("0-3,6,8-11\n"), Ok(9));
        assert_eq!(count("1-2"), Ok(2));
    }

    #[test]
    fn malformed_lists_are_errors() {
        let cases = [
            ("\n", "the CPU list is empty"),
            ("0-x\n", "\"x\" is not a CPU number"),
            ("+1\n", "\"+1\" is not a CPU number"),
            ("0,,2\n", "\"\" is not a CPU number"),
            ("3-1\n", "\"3-1\" runs backwards"),
            ("0-3,2-5\n", "\"2-5\" is out of order"),
            ("0-4294967295\n", "too many CPUs"),
        ];
        for (text, message) in cases {
            assert_eq!(count(text), Err(ParseError::new(1, message)), "{text:?}");
        }
    }

    #[test]
    fn a_cpu_taken_offline_is_read_again() {
        let (dir, source) = scratch();
        write(&dir, "sys/devices/system/cpu/online", "0-3\n");
        let mut reader = OnlineCpusReader::new(&source);
        assert_eq!(reader.sample().unwrap(), 4);
        write(&dir, "sys/devices/system/cpu/online", "0-2\n");
        assert_eq!(reader.sample().unwrap(), 3);
    }
}
