//! The load average from `/proc/loadavg`, and the time since boot from
//! `/proc/uptime`.

use std::time::Duration;

use crate::error::{ParseError, ProbeError};
use crate::file::ParsedFile;
use crate::parse;
use crate::source::Source;

/// What `/proc/loadavg` says at one moment.
///
/// Linux's load counts threads that are runnable or in uninterruptible sleep
/// (usually waiting for disk), averaged with exponential decay.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoadAvg {
    /// Over about the last minute.
    pub one: f32,
    /// Over about the last five minutes.
    pub five: f32,
    /// Over about the last fifteen minutes.
    pub fifteen: f32,
    /// Threads runnable now.
    pub runnable: u32,
    /// Threads that exist now.
    pub threads: u32,
    /// The process id handed out last.
    pub last_pid: u32,
}

/// Parses `/proc/loadavg` (`0.52 0.58 0.59 2/1234 56789`) into `into`.
///
/// # Errors
///
/// A [`ParseError`] when a field is missing or malformed.
pub fn parse_loadavg(text: &str, into: &mut LoadAvg) -> Result<(), ParseError> {
    let mut fields = text.split_ascii_whitespace();
    let mut average = |name: &str| {
        let field = fields
            .next()
            .ok_or_else(|| ParseError::new(1, format!("`{name}` is missing")))?;
        field
            .parse::<f32>()
            .ok()
            .filter(|load| load.is_finite() && *load >= 0.0)
            .ok_or_else(|| ParseError::new(1, format!("`{name}` is not a load: {field:?}")))
    };
    let one = average("one")?;
    let five = average("five")?;
    let fifteen = average("fifteen")?;
    let tasks = fields
        .next()
        .ok_or_else(|| ParseError::new(1, "`runnable/threads` is missing"))?;
    let (runnable, threads) = tasks
        .split_once('/')
        .ok_or_else(|| ParseError::new(1, format!("expected `runnable/threads`: {tasks:?}")))?;
    let count = |field: &str, name: &str| {
        let value = parse::counter(Some(field), 1, name)?;
        u32::try_from(value).map_err(|_| ParseError::new(1, format!("`{name}` is too large")))
    };
    let runnable = count(runnable, "runnable")?;
    let threads = count(threads, "threads")?;
    let last_pid = fields
        .next()
        .ok_or_else(|| ParseError::new(1, "`last_pid` is missing"))?;
    let last_pid = count(last_pid, "last_pid")?;
    *into = LoadAvg {
        one,
        five,
        fifteen,
        runnable,
        threads,
        last_pid,
    };
    Ok(())
}

/// What `/proc/uptime` says at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Uptime {
    /// Time since boot, time spent suspended included.
    pub since_boot: Duration,
    /// Time the CPUs have spent idle, added over every CPU, so it can be
    /// many times `since_boot`.
    pub idle: Duration,
}

/// Parses `/proc/uptime` (`32071.72 749512.19`) into `into`.
///
/// # Errors
///
/// A [`ParseError`] when a field is missing or is not a number of seconds.
pub fn parse_uptime(text: &str, into: &mut Uptime) -> Result<(), ParseError> {
    let mut fields = text.split_ascii_whitespace();
    let mut next = |name: &str| {
        let field = fields
            .next()
            .ok_or_else(|| ParseError::new(1, format!("`{name}` is missing")))?;
        parse::seconds(field)
            .ok_or_else(|| ParseError::new(1, format!("`{name}` is not seconds: {field:?}")))
    };
    *into = Uptime {
        since_boot: next("uptime")?,
        idle: next("idle")?,
    };
    Ok(())
}

/// Reads `/proc/loadavg` again on each [`sample`](Self::sample), reusing its
/// buffer, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct LoadAvgReader {
    file: ParsedFile<LoadAvg>,
}

impl LoadAvgReader {
    /// A reader of `source`'s `proc/loadavg`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("loadavg")),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&LoadAvg, ProbeError> {
        self.file.sample(parse_loadavg)
    }
}

/// Reads `/proc/uptime` again on each [`sample`](Self::sample), reusing its
/// buffer, so a steady sample allocates nothing.
#[derive(Debug)]
pub struct UptimeReader {
    file: ParsedFile<Uptime>,
}

impl UptimeReader {
    /// A reader of `source`'s `proc/uptime`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            file: ParsedFile::new(source.proc_path("uptime")),
        }
    }

    /// Reads and parses the file now.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when its contents are not what the kernel writes.
    pub fn sample(&mut self) -> Result<&Uptime, ProbeError> {
        self.file.sample(parse_uptime)
    }
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;
