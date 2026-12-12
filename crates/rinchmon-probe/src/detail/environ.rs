//! A process's environment, from `/proc/<pid>/environ`: the variables it
//! started with, `NAME=value` each, separated by NULs (`proc(5)`). A
//! process that changes its environment later changes its own copy, which
//! the file does not show.

use super::text::{Span, Texts, cut_at};

/// The most variables an [`Environment`] keeps, by name.
pub const VARIABLES_KEPT: usize = 500;

/// The most bytes of a value kept: a variable can hold a whole script.
pub const VALUE_KEPT: usize = 2048;

/// One variable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Variable {
    /// Its name, in the [`Environment`]'s text.
    pub name: Span,
    /// Its value, in the [`Environment`]'s text, cut at [`VALUE_KEPT`].
    pub value: Span,
    /// Whether the value was cut.
    pub cut: bool,
}

/// A process's environment, in order of name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    /// The variables, at most [`VARIABLES_KEPT`]: the first by name.
    pub variables: Vec<Variable>,
    /// How many there were, kept or not.
    pub count: usize,
    /// Their names and values.
    pub texts: Texts,
    /// Where each entry is in the bytes read, while reading.
    entries: Vec<(usize, usize)>,
}

impl Environment {
    /// Replaces what it holds with the variables of `environ`, the bytes
    /// of `/proc/<pid>/environ`, keeping its buffers. Bytes that are not
    /// UTF-8 are written as U+FFFD; an entry with no `=` is a name with an
    /// empty value.
    pub fn parse(&mut self, environ: &[u8]) {
        self.variables.clear();
        self.texts.clear();
        self.entries.clear();
        let mut start = 0;
        for end in environ
            .iter()
            .enumerate()
            .filter_map(|(at, &b)| (b == 0).then_some(at))
            .chain(std::iter::once(environ.len()))
        {
            if end > start {
                self.entries.push((start, end));
            }
            start = end + 1;
        }
        self.count = self.entries.len();
        let split = |(start, end): (usize, usize)| {
            let entry = &environ[start..end];
            let at = entry.iter().position(|&b| b == b'=').unwrap_or(entry.len());
            (&entry[..at], entry.get(at + 1..).unwrap_or_default())
        };
        self.entries
            .sort_unstable_by(|&a, &b| split(a).cmp(&split(b)));
        for &entry in self.entries.iter().take(VARIABLES_KEPT) {
            let (name, value) = split(entry);
            let (value, cut) = cut_at(value, VALUE_KEPT);
            let name = self.texts.push_lossy(name);
            let value = self.texts.push_lossy(value);
            self.variables.push(Variable { name, value, cut });
        }
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(environment: &Environment) -> Vec<(&str, &str)> {
        environment
            .variables
            .iter()
            .map(|v| {
                (
                    environment.texts.get(v.name),
                    environment.texts.get(v.value),
                )
            })
            .collect()
    }

    #[test]
    fn variables_are_sorted_by_name() {
        let mut environment = Environment::default();
        environment.parse(b"PATH=/usr/bin:/bin\0HOME=/home/a\0EMPTY=\0LANG=C.UTF-8\0");
        assert_eq!(environment.count, 4);
        assert_eq!(
            pairs(&environment),
            [
                ("EMPTY", ""),
                ("HOME", "/home/a"),
                ("LANG", "C.UTF-8"),
                ("PATH", "/usr/bin:/bin")
            ]
        );
    }

    #[test]
    fn a_value_may_hold_equals_signs_and_odd_bytes() {
        let mut environment = Environment::default();
        environment.parse(b"OPTS=a=b=c\0BAD=\xff\0NOEQUALS\0");
        assert_eq!(
            pairs(&environment),
            [("BAD", "\u{fffd}"), ("NOEQUALS", ""), ("OPTS", "a=b=c")]
        );
    }

    #[test]
    fn an_empty_environment_has_no_variables() {
        // A kernel thread's, or a process that ran with none (`env -i`).
        let mut environment = Environment::default();
        environment.parse(b"");
        assert_eq!(environment.count, 0);
        assert_eq!(environment.variables, []);
    }

    #[test]
    fn long_values_and_many_variables_are_cut() {
        let mut environ = Vec::new();
        for index in (0..VARIABLES_KEPT + 20).rev() {
            environ.extend_from_slice(format!("V{index:04}=x\0").as_bytes());
        }
        environ.extend_from_slice(b"A=");
        environ.extend(std::iter::repeat_n(b'y', VALUE_KEPT + 10));
        environ.push(0);
        let mut environment = Environment::default();
        environment.parse(&environ);
        assert_eq!(environment.count, VARIABLES_KEPT + 21);
        assert_eq!(environment.variables.len(), VARIABLES_KEPT);
        let first = environment.variables[0];
        assert_eq!(environment.texts.get(first.name), "A");
        assert_eq!(environment.texts.get(first.value).len(), VALUE_KEPT);
        assert!(first.cut);
        let last = environment.variables[VARIABLES_KEPT - 1];
        assert_eq!(environment.texts.get(last.name), "V0498");
        assert!(!last.cut);
    }
}
