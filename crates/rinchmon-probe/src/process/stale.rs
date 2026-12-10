//! Which processes' proportional memory to read again: what a monitor reads
//! of `smaps_rollup` when reading every process's costs too much.
//!
//! Reading `smaps_rollup` makes the kernel walk every mapping of the
//! process: on a desktop, a third of a millisecond for a small process and
//! up to 12 ms for a large browser or Electron one, about 290 ms for all
//! of them. Rather than every few seconds, a process's is read again when
//! it has not been read yet, when its resident memory (from `stat`, read
//! every sample) has moved since, or when the last read is old; a few
//! processes a sample, the most out of date first.

use std::time::{Duration, Instant};

use super::Process;

/// When a process's proportional memory is out of date, and how many to
/// read in one sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPlan {
    /// The most processes read in one sample.
    pub per_sample: usize,
    /// The resident memory read through in one sample, about: what a read
    /// costs grows with the memory it walks. What a sample leaves unspent
    /// carries over, so a process bigger than this is read once enough
    /// has gathered, in its turn, and the others wait behind it.
    pub bytes_per_sample: u64,
    /// Resident memory moving by this many bytes since the last read makes
    /// it out of date…
    pub moved_bytes: u64,
    /// …or by this many hundredths of what it was, whichever is more.
    pub moved_percent: u64,
    /// A read this old is out of date however little moved; so is one that
    /// failed (another user's process, which needs privilege), so that it
    /// is not tried on every sample.
    pub max_age: Duration,
}

impl Default for MemoryPlan {
    /// Up to eight a sample, about 128 MiB of them; out of date after
    /// moving 4 MiB or 5 %, or after five minutes.
    fn default() -> Self {
        Self {
            per_sample: 8,
            bytes_per_sample: 128 << 20,
            moved_bytes: 4 << 20,
            moved_percent: 5,
            max_age: Duration::from_secs(300),
        }
    }
}

/// How out of date a process's proportional memory is: the larger, the
/// sooner it is read. Opaque: [`stale_memory`] keeps these in its scratch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Staleness(Kind);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// Read long ago, or the read failed long ago; by its age in
    /// milliseconds.
    Old(u64),
    /// Its resident memory moved since; by how many bytes.
    Moved(u64),
    /// Never read; by its resident memory, so the biggest come first.
    Unread(u64),
}

/// Puts in `out` the pids of up to `plan.per_sample` processes of
/// `processes` whose proportional memory is out of date at `at`, the most
/// out of date first, as far as `credit` covers their resident memory.
/// `credit` gains `plan.bytes_per_sample` on each call and keeps what is
/// not spent, up to what the most out of date process needs. `scratch` is
/// kept between calls so that a steady sample allocates nothing. Kernel
/// threads have no memory and are left out.
pub fn stale_memory(
    processes: &[Process],
    at: Instant,
    plan: &MemoryPlan,
    credit: &mut u64,
    scratch: &mut Vec<(Staleness, u32, u64)>,
    out: &mut Vec<u32>,
) {
    scratch.clear();
    scratch.extend(processes.iter().filter_map(|process| {
        staleness_of(process, at, plan)
            .map(|staleness| (staleness, process.pid(), process.resident()))
    }));
    let most_first = |&(staleness, ..): &(Staleness, u32, u64)| std::cmp::Reverse(staleness);
    if scratch.len() > plan.per_sample {
        scratch.select_nth_unstable_by_key(plan.per_sample, most_first);
        scratch.truncate(plan.per_sample);
    }
    scratch.sort_unstable_by_key(most_first);
    let needed = scratch.first().map_or(0, |&(.., resident)| resident);
    *credit = credit
        .saturating_add(plan.bytes_per_sample)
        .min(plan.bytes_per_sample.max(needed));
    out.clear();
    for &(_, pid, resident) in scratch.iter() {
        if resident > *credit {
            break;
        }
        *credit -= resident;
        out.push(pid);
    }
}

/// How out of date `process`'s proportional memory is at `at`; `None` when
/// it is not.
fn staleness_of(process: &Process, at: Instant, plan: &MemoryPlan) -> Option<Staleness> {
    if process.stat().kernel_thread {
        return None;
    }
    let resident = process.resident();
    let Some((read_at, detail)) = process.memory() else {
        return Some(Staleness(Kind::Unread(resident)));
    };
    if let Ok(detail) = detail {
        let moved = resident.abs_diff(detail.rss);
        let allowed = plan.moved_bytes.max(detail.rss / 100 * plan.moved_percent);
        if moved > allowed {
            return Some(Staleness(Kind::Moved(moved)));
        }
    }
    let age = at.saturating_duration_since(read_at);
    (age >= plan.max_age).then(|| {
        Staleness(Kind::Old(
            u64::try_from(age.as_millis()).unwrap_or(u64::MAX),
        ))
    })
}

#[cfg(test)]
#[path = "stale_tests.rs"]
mod tests;
