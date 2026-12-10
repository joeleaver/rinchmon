//! The system's counters and gauges: CPU time, network and disk traffic,
//! free memory and pressure stalls.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use super::files::rewrite;
use super::{Mover, Random};

/// Moves `/proc/stat`, `/proc/net/dev`, `/proc/diskstats`, `/proc/meminfo`
/// and `/proc/pressure/*` on by a sample.
pub(crate) struct Counters;

impl Mover for Counters {
    fn step(&mut self, root: &Path, random: &mut Random) -> io::Result<()> {
        rewrite(&root.join("proc/stat"), random, |random, line, out| {
            let mut fields = line.split_ascii_whitespace();
            let Some(name) = fields.next() else {
                return Ok(false);
            };
            if name.starts_with("cpu") {
                // user, nice, system, idle, iowait: busy and idle shares that
                // differ from sample to sample.
                let busy = random.below(100);
                let adds = [busy, 0, busy / 3, 100 - busy, random.below(5)];
                write!(out, "{name}")?;
                for (index, field) in fields.enumerate() {
                    let value: u64 = field.parse().unwrap_or(0);
                    write!(out, " {}", value + adds.get(index).copied().unwrap_or(0))?;
                }
                return Ok(true);
            }
            if name == "procs_running" || name == "procs_blocked" {
                write!(out, "{name} {}", random.below(40))?;
                return Ok(true);
            }
            Ok(false)
        })?;
        // Received and sent bytes: the 1st and 9th numbers after the name.
        rewrite(&root.join("proc/net/dev"), random, |random, line, out| {
            let Some((name, counts)) = line.split_once(':') else {
                return Ok(false);
            };
            write!(out, "{name}:")?;
            for (index, field) in counts.split_ascii_whitespace().enumerate() {
                let value: u64 = field.parse().unwrap_or(0);
                let add = if index == 0 || index == 8 {
                    random.below(5_000_000)
                } else {
                    0
                };
                write!(out, " {}", value + add)?;
            }
            Ok(true)
        })?;
        // Sectors read and written: the 6th and 10th fields.
        rewrite(&root.join("proc/diskstats"), random, |random, line, out| {
            for (index, field) in line.split_ascii_whitespace().enumerate() {
                let add = if index == 5 || index == 9 {
                    random.below(20_000)
                } else {
                    0
                };
                match field.parse::<u64>() {
                    Ok(value) if add > 0 => write!(out, " {}", value + add)?,
                    _ => write!(out, " {field}")?,
                }
            }
            Ok(true)
        })?;
        rewrite(&root.join("proc/meminfo"), random, |random, line, out| {
            let Some((name, rest)) = line.split_once(':') else {
                return Ok(false);
            };
            if !matches!(name, "MemFree" | "MemAvailable" | "Cached") {
                return Ok(false);
            }
            let value: u64 = rest
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse()
                .unwrap_or(0);
            // Within a tenth either way of the captured value.
            let wander = value / 10;
            write!(
                out,
                "{name}: {} kB",
                value - wander + random.below(2 * wander + 1)
            )?;
            Ok(true)
        })?;
        for kind in ["cpu", "memory", "io"] {
            rewrite(
                &root.join(format!("proc/pressure/{kind}")),
                random,
                |random, line, out| {
                    let Some((head, total)) = line.rsplit_once("total=") else {
                        return Ok(false);
                    };
                    let total: u64 = total.trim().parse().unwrap_or(0);
                    write!(out, "{head}total={}", total + random.below(80_000))?;
                    Ok(true)
                },
            )?;
        }
        Ok(())
    }
}
