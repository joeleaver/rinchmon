//! A process's resource limits, from `/proc/<pid>/limits`: the soft and
//! hard limit of each resource `getrlimit(2)` names.

use std::fmt;

use super::text::{Span, Texts};
use crate::error::ParseError;

/// A limit's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bound {
    /// No limit (`unlimited`, `RLIM_INFINITY`).
    Unlimited,
    /// A number, in the limit's units.
    Value(u64),
}

impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unlimited => f.write_str("unlimited"),
            Self::Value(value) => write!(f, "{value}"),
        }
    }
}

/// One resource's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Limit {
    /// What it limits (`Max open files`), in the [`Limits`]' text.
    pub name: Span,
    /// The limit in force, which the process may raise up to the hard one.
    pub soft: Bound,
    /// The ceiling only a privileged process may raise.
    pub hard: Bound,
    /// Its units (`files`, `bytes`), in the [`Limits`]' text; empty for a
    /// limit with none (a priority).
    pub units: Span,
}

/// A process's limits, in the kernel's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// The limits.
    pub limits: Vec<Limit>,
    /// Their names and units.
    pub texts: Texts,
}

impl Limits {
    /// Replaces what it holds with the limits of `text`, the contents of
    /// `/proc/<pid>/limits`, keeping its buffers.
    ///
    /// The kernel writes a header, then one line a limit, in columns 25,
    /// 20, 20 and 10 wide (`fs/proc/base.c`, `proc_pid_limits`). A name
    /// holds spaces; the values and units do not, so each line is split
    /// where the header's `Soft Limit` starts, and the rest by spaces.
    ///
    /// # Errors
    ///
    /// A [`ParseError`] naming the line, when the header is missing or a
    /// value is not `unlimited` or a number. What it held is then cleared.
    pub fn parse(&mut self, text: &str) -> Result<(), ParseError> {
        self.limits.clear();
        self.texts.clear();
        let parsed = self.parse_lines(text);
        if parsed.is_err() {
            self.limits.clear();
            self.texts.clear();
        }
        parsed
    }

    fn parse_lines(&mut self, text: &str) -> Result<(), ParseError> {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default();
        let soft_at = header
            .find("Soft Limit")
            .filter(|_| header.starts_with("Limit"))
            .ok_or_else(|| ParseError::new(1, "no `Limit … Soft Limit` header"))?;
        for (index, line) in lines.enumerate() {
            let number = index + 2;
            if line.trim().is_empty() {
                continue;
            }
            let (name, rest) = line
                .split_at_checked(soft_at)
                .ok_or_else(|| ParseError::new(number, "a limit's line is too short"))?;
            let mut fields = rest.split_ascii_whitespace();
            let soft = bound(fields.next(), number)?;
            let hard = bound(fields.next(), number)?;
            let units = fields.next().unwrap_or_default();
            let name = self.texts.push(name.trim_end());
            let units = self.texts.push(units);
            self.limits.push(Limit {
                name,
                soft,
                hard,
                units,
            });
        }
        Ok(())
    }
}

/// A value as the file writes it.
fn bound(field: Option<&str>, line: usize) -> Result<Bound, ParseError> {
    match field {
        Some("unlimited") => Ok(Bound::Unlimited),
        Some(number) => number
            .parse()
            .map(Bound::Value)
            .map_err(|_| ParseError::new(line, format!("a limit is not a number: {number:?}"))),
        None => Err(ParseError::new(line, "a limit is missing")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fixture;

    #[test]
    fn reads_every_limit_of_a_captured_file() {
        let path = fixture("detail-own-process").proc_path("1700532/limits");
        let text = std::fs::read_to_string(path).unwrap();
        let mut limits = Limits::default();
        limits.parse(&text).unwrap();
        assert_eq!(limits.limits.len(), 16);
        let find = |wanted: &str| {
            *limits
                .limits
                .iter()
                .find(|limit| limits.texts.get(limit.name) == wanted)
                .unwrap()
        };
        let files = find("Max open files");
        assert_eq!(files.soft, Bound::Value(524_288));
        assert_eq!(limits.texts.get(files.units), "files");
        let stack = find("Max stack size");
        assert_eq!(stack.soft, Bound::Value(8_388_608));
        assert_eq!(stack.hard, Bound::Unlimited);
        // A priority has no units.
        assert_eq!(limits.texts.get(find("Max nice priority").units), "");
    }

    #[test]
    fn a_file_without_its_header_is_malformed() {
        let mut limits = Limits::default();
        let error = limits.parse("Max cpu time   unlimited\n").unwrap_err();
        assert_eq!(error.line, 1);
        assert_eq!(limits.limits, []);
    }

    #[test]
    fn a_value_that_is_not_a_number_is_malformed() {
        let text = format!(
            "{:<25} {:<20} {:<20} {:<10}\n{:<25} {:<20} {:<20} {:<10}\n",
            "Limit", "Soft Limit", "Hard Limit", "Units", "Max open files", "lots", "1024", "files"
        );
        let mut limits = Limits::default();
        assert_eq!(limits.parse(&text).unwrap_err().line, 2);
        assert_eq!(limits.limits, []);
    }
}
