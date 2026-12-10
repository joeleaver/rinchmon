//! Pressure stall information from `/proc/pressure/{cpu,memory,io}`: how much
//! of the time work was held up waiting for a resource.

use std::io::ErrorKind;
use std::time::Duration;

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::source::Source;

/// How much one kind of stall held work up.
///
/// The averages are the kernel's running averages over the last 10, 60 and
/// 300 seconds, as a share of the time from 0 to 1 (the kernel writes them as
/// percentages).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stall {
    /// Over the last 10 seconds.
    pub avg10: f32,
    /// Over the last 60 seconds.
    pub avg60: f32,
    /// Over the last 300 seconds.
    pub avg300: f32,
    /// All the time stalled since boot.
    pub total: Duration,
}

impl Stall {
    /// The share of the `interval` between `earlier` and `self` that was
    /// stalled, from 0 to 1.
    ///
    /// The interval is measured by the caller and the total by the kernel,
    /// so a stall over the whole interval can come out a little above 1; it
    /// is given as 1. A total that went backwards, or a zero interval, gives
    /// 0.
    #[must_use]
    pub fn share_since(&self, earlier: &Stall, interval: Duration) -> f32 {
        if interval.is_zero() {
            return 0.0;
        }
        let stalled = self.total.saturating_sub(earlier.total);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a share from 0 to 1 needs no more than f32's precision"
        )]
        let share = (stalled.as_secs_f64() / interval.as_secs_f64()).min(1.0) as f32;
        share
    }
}

/// The stalls on one resource.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResourcePressure {
    /// Time at least one task was stalled on the resource.
    pub some: Stall,
    /// Time every non-idle task was stalled on it at once, so nothing ran.
    /// Absent for CPU before Linux 5.13; at the system level the kernel
    /// writes zeros for CPU, since some task always runs.
    pub full: Option<Stall>,
}

/// The stalls on CPU, memory and I/O at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SystemPressure {
    /// Waiting for a CPU.
    pub cpu: ResourcePressure,
    /// Waiting for memory: reclaim, swap-in, refaults of the page cache.
    pub memory: ResourcePressure,
    /// Waiting for block I/O.
    pub io: ResourcePressure,
}

/// Parses one `/proc/pressure/*` file into `into`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the `some` line is absent, a line
/// is neither `some` nor `full`, or a field is missing or malformed.
pub fn parse_pressure(text: &str, into: &mut ResourcePressure) -> Result<(), ParseError> {
    let mut some = None;
    let mut full = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let mut fields = line.split_ascii_whitespace();
        let slot = match fields.next() {
            None => continue,
            Some("some") => &mut some,
            Some("full") => &mut full,
            Some(other) => {
                return Err(ParseError::new(number, format!("unknown line {other:?}")));
            }
        };
        let mut next = |name: &str| {
            let field = fields
                .next()
                .ok_or_else(|| ParseError::new(number, format!("`{name}` is missing")))?;
            field
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
                .ok_or_else(|| ParseError::new(number, format!("expected `{name}=`: {field:?}")))
        };
        let avg = |value: &str, name: &str| {
            value
                .parse::<f32>()
                .ok()
                .filter(|percent| (0.0..=100.0).contains(percent))
                .map(|percent| percent / 100.0)
                .ok_or_else(|| {
                    ParseError::new(number, format!("`{name}` is not a percentage: {value:?}"))
                })
        };
        let avg10 = avg(next("avg10")?, "avg10")?;
        let avg60 = avg(next("avg60")?, "avg60")?;
        let avg300 = avg(next("avg300")?, "avg300")?;
        let micros = crate::parse::counter(Some(next("total")?), number, "total")?;
        *slot = Some(Stall {
            avg10,
            avg60,
            avg300,
            total: Duration::from_micros(micros),
        });
    }
    let some = some.ok_or_else(|| ParseError::new(1, "no `some` line"))?;
    *into = ResourcePressure { some, full };
    Ok(())
}

/// Reads `/proc/pressure/{cpu,memory,io}` again on each
/// [`sample`](Self::sample), reusing its buffers, so a steady sample
/// allocates nothing.
#[derive(Debug)]
pub struct PressureReader {
    cpu: ParsedFile<ResourcePressure>,
    memory: ParsedFile<ResourcePressure>,
    io: ParsedFile<ResourcePressure>,
    pressure: SystemPressure,
}

impl PressureReader {
    /// A reader of `source`'s `proc/pressure/`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        let file = |name| ParsedFile::new(source.proc_path("pressure").join(name));
        Self {
            cpu: file("cpu"),
            memory: file("memory"),
            io: file("io"),
            pressure: SystemPressure::default(),
        }
    }

    /// Reads and parses the three files now.
    ///
    /// Gives `None` when this kernel does not report pressure: it was built
    /// without PSI, or PSI is switched off (`psi=0`, or built off by default).
    /// Kernels from 5.13 then have no `/proc/pressure`; older ones keep the
    /// files but refuse to read them with `EOPNOTSUPP`.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when a file cannot be read for any other reason,
    /// or when `cpu` exists and `memory` or `io` does not, and
    /// [`ProbeError::Parse`] when a file's contents are not what the kernel
    /// writes.
    pub fn sample(&mut self) -> Result<Option<&SystemPressure>, ProbeError> {
        let cpu = match self.cpu.sample(parse_pressure) {
            Ok(cpu) => *cpu,
            Err(ProbeError::Read { source, .. }) if means_no_psi(&source) => return Ok(None),
            Err(error) => return Err(error),
        };
        self.pressure = SystemPressure {
            cpu,
            memory: *self.memory.sample(parse_pressure)?,
            io: *self.io.sample(parse_pressure)?,
        };
        Ok(Some(&self.pressure))
    }
}

/// Whether reading `/proc/pressure/cpu` failed because the kernel does not
/// report pressure, rather than for some other reason.
fn means_no_psi(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::Unsupported)
}

#[cfg(test)]
#[path = "pressure_tests.rs"]
mod tests;
