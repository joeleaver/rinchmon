//! Small parsers the collectors share.

use std::time::Duration;

use crate::error::ParseError;

/// Parses `field` as a count, naming `name` and `line` when it is absent or
/// not a count.
pub(crate) fn counter(field: Option<&str>, line: usize, name: &str) -> Result<u64, ParseError> {
    let field = field.ok_or_else(|| ParseError::new(line, format!("`{name}` is missing")))?;
    field
        .parse()
        .map_err(|_| ParseError::new(line, format!("`{name}` is not a count: {field:?}")))
}

/// Parses a non-negative decimal number of seconds such as `32071.72`
/// exactly, without going through a float.
///
/// At most nine fractional digits are kept (nanoseconds); more are an error,
/// since the kernel never writes them.
pub(crate) fn seconds(field: &str) -> Option<Duration> {
    let (whole, fraction) = field.split_once('.').unwrap_or((field, ""));
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if fraction.len() > 9 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = whole.parse().ok()?;
    let mut nanos = 0_u32;
    for (place, digit) in fraction.bytes().enumerate() {
        let scale = 10_u32.pow(8 - u32::try_from(place).ok()?);
        nanos += u32::from(digit - b'0') * scale;
    }
    Some(Duration::new(secs, nanos))
}

/// A size written as `   1234 kB`, in bytes.
pub(crate) fn kibibytes(value: &str, line: usize, name: &str) -> Result<u64, ParseError> {
    let mut fields = value.split_ascii_whitespace();
    let count = counter(fields.next(), line, name)?;
    match fields.next() {
        Some("kB") => Ok(count.saturating_mul(1024)),
        _ => Err(ParseError::new(line, format!("`{name}` is not in kB"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_names_what_is_wrong() {
        assert_eq!(counter(Some("42"), 3, "x"), Ok(42));
        assert_eq!(
            counter(None, 3, "x"),
            Err(ParseError::new(3, "`x` is missing"))
        );
        assert_eq!(
            counter(Some("-1"), 4, "x"),
            Err(ParseError::new(4, "`x` is not a count: \"-1\""))
        );
    }

    #[test]
    fn seconds_are_exact() {
        assert_eq!(
            seconds("32071.72"),
            Some(Duration::new(32_071, 720_000_000))
        );
        assert_eq!(seconds("5"), Some(Duration::from_secs(5)));
        assert_eq!(seconds("0.000000001"), Some(Duration::from_nanos(1)));
        assert_eq!(seconds("1."), Some(Duration::from_secs(1)));
    }

    #[test]
    fn seconds_reject_what_the_kernel_never_writes() {
        for bad in ["", ".5", "-1.0", "1.2.3", "1.0000000001", "1e3", " 1"] {
            assert_eq!(seconds(bad), None, "{bad:?}");
        }
    }
}
