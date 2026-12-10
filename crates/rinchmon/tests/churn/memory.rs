//! The memory gauges: free, available and cached memory.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use super::files::rewrite;
use super::{Mover, Random};

/// The gauges in `/proc/meminfo` that move.
const GAUGES: [&str; 3] = ["MemFree", "MemAvailable", "Cached"];

/// Gives the memory gauges new values each sample, each within a tenth
/// either way of what the fixture captured and never above the total, so
/// they wander without drifting however long a test runs.
pub(crate) struct Memory {
    total: u64,
    captured: Vec<(&'static str, u64)>,
}

impl Memory {
    /// The gauges as the copy at `root` has them; none if it has no
    /// `/proc/meminfo`.
    pub(crate) fn capture(root: &Path) -> io::Result<Self> {
        let text = match fs::read_to_string(root.join("proc/meminfo")) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let mut total = u64::MAX;
        let mut captured = Vec::new();
        for line in text.lines() {
            let Some((name, value)) = kilobytes(line) else {
                continue;
            };
            if name == "MemTotal" {
                total = value;
            } else if let Some(gauge) = GAUGES.iter().find(|gauge| **gauge == name) {
                captured.push((*gauge, value));
            }
        }
        Ok(Self { total, captured })
    }
}

impl Mover for Memory {
    fn step(&mut self, root: &Path, random: &mut Random) -> io::Result<()> {
        if self.captured.is_empty() {
            return Ok(());
        }
        rewrite(&root.join("proc/meminfo"), random, |random, line, out| {
            let Some((name, _)) = line.split_once(':') else {
                return Ok(false);
            };
            let Some((name, base)) = self.captured.iter().find(|(gauge, _)| *gauge == name) else {
                return Ok(false);
            };
            let wander = base / 10;
            let value = (base - wander)
                .saturating_add(random.below(2 * wander + 1))
                .min(self.total);
            write!(out, "{name}: {value} kB")?;
            Ok(true)
        })
    }
}

/// A `/proc/meminfo` line's name and value in kB, if it has both.
fn kilobytes(line: &str) -> Option<(&str, u64)> {
    let (name, rest) = line.split_once(':')?;
    let value = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some((name, value))
}
