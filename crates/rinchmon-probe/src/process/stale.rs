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
//!
//! Two rules keep the figures shown fresh when processes come and go
//! quickly. A process is first read once it has run for
//! [`MemoryPlan::wait`]: most short-lived ones (a compiler, a shell's
//! pipeline) end before then, and reading them would cost the reads of
//! those that stay. And a share of each sample's reads,
//! [`MemoryPlan::reread_percent`], goes to processes read before whose
//! figure has moved or aged, so that a stream of new processes cannot keep
//! the figures already shown from being read again.
//!
//! The processes on screen as rows of their own are read again sooner
//! ([`MemoryPlan::shown_max_age`]) and before the rest. One whose read
//! failed waits the full [`MemoryPlan::max_age`] all the same: trying it
//! again sooner would fail again, at the cost of a read.

use std::time::{Duration, Instant};

use super::Process;

/// When a process's proportional memory is out of date, and how many to
/// read in one sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPlan {
    /// The most processes read in one sample.
    pub per_sample: usize,
    /// The resident memory read through in a sample, on average: what a
    /// read costs grows with the memory it walks. The most out of date
    /// process is read whenever the samples before have paid for theirs,
    /// however big it is; a read bigger than this is paid for by the
    /// samples after it, which read nothing until it is.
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
    /// A process that started while sampling is first read once it has
    /// been seen this long. One already running at the first sample is
    /// read at once.
    pub wait: Duration,
    /// A process on screen is read again this soon, or when it has moved
    /// (as [`moved_bytes`](Self::moved_bytes) and
    /// [`moved_percent`](Self::moved_percent) say), whichever comes first,
    /// and before any other is read again. One whose last read failed
    /// waits [`max_age`](Self::max_age), as it does off screen.
    pub shown_max_age: Duration,
    /// The share of [`per_sample`](Self::per_sample), in hundredths and
    /// rounded up, kept for processes read before whose figure has moved
    /// or aged, whenever there are any. What they leave goes to processes
    /// not yet read, and what those leave to them.
    pub reread_percent: usize,
}

impl Default for MemoryPlan {
    /// Up to eight a sample, about 512 MiB of them, half kept for
    /// reading again; out of date after moving 4 MiB or 5 %, or after ten
    /// seconds on screen and five minutes off it; a new process read
    /// after ten seconds (one slow cycle of the sampler's). Reading those
    /// off screen after a minute rather than five cost a tenth of a
    /// percent of a core more on a desktop of about 730 user processes
    /// (2026-12-10, ten minutes at one sample a second), for ages of 48 s
    /// at the median rather than 210 s; those on screen are the ones
    /// looked at.
    fn default() -> Self {
        Self {
            per_sample: 8,
            bytes_per_sample: 512 << 20,
            moved_bytes: 4 << 20,
            moved_percent: 5,
            max_age: Duration::from_secs(300),
            wait: Duration::from_secs(10),
            shown_max_age: Duration::from_secs(10),
            reread_percent: 50,
        }
    }
}

/// How out of date a process's proportional memory is, and whether it is
/// on screen. Opaque: [`stale_memory`] keeps these in its scratch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Staleness {
    kind: Kind,
    shown: bool,
}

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

/// The resident memory the next calls of [`stale_memory`] may read
/// through, for re-reads and first reads apart, so that a big read of one
/// kind cannot hold up the other. Kept between calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryCredit {
    rereads: i64,
    first_reads: i64,
}

/// Puts in `out` the pids of up to `plan.per_sample` processes of
/// `processes` whose proportional memory is out of date at `at`, while
/// `credit` lasts: those read before, up to their share
/// ([`MemoryPlan::reread_percent`]) or more when too few are unread, then
/// those not read yet, each the most out of date first.
///
/// The two kinds share `plan.bytes_per_sample` a call in the proportion of
/// the reads chosen of each, the whole of it going to one kind when none
/// of the other is chosen. Each kind's credit gains its part on each call,
/// up to that much, and each read takes its process's resident memory from
/// it, going below zero for a read bigger than what is left: a debt that
/// kind's next calls pay before it reads again. So no read waits on
/// another's, a big read of one kind holds up only that kind, and the
/// memory read through averages `bytes_per_sample` a call at most.
/// `scratch` is kept between calls so that a steady sample allocates
/// nothing. Kernel threads have no memory and are left out.
pub fn stale_memory(
    processes: &[Box<Process>],
    on_screen: &[u32],
    at: Instant,
    plan: &MemoryPlan,
    credit: &mut MemoryCredit,
    scratch: &mut Vec<(Staleness, u32, u64)>,
    out: &mut Vec<u32>,
) {
    scratch.clear();
    scratch.extend(processes.iter().filter_map(|process| {
        let shown = on_screen.binary_search(&process.pid()).is_ok();
        staleness_of(process, shown, at, plan)
            .map(|staleness| (staleness, process.pid(), process.resident()))
    }));
    // Those read before, those on screen first, then the unread, each the
    // most out of date first.
    let order = |&(Staleness { kind, shown }, ..): &(Staleness, u32, u64)| {
        (
            matches!(kind, Kind::Unread(_)),
            !shown,
            std::cmp::Reverse(kind),
        )
    };
    scratch.sort_unstable_by_key(order);
    let rereads =
        scratch.partition_point(|&(Staleness { kind, .. }, ..)| !matches!(kind, Kind::Unread(_)));
    let unread = scratch.len() - rereads;
    let kept = (plan.per_sample * plan.reread_percent.min(100)).div_ceil(100);
    let reread = rereads.min(kept.max(plan.per_sample.saturating_sub(unread)));
    let first_read = unread.min(plan.per_sample - reread);
    scratch.drain(reread..rereads);
    scratch.truncate(reread + first_read);

    // The bytes split as the chosen reads do: all to one kind when the
    // other has none.
    let bytes = i64::try_from(plan.bytes_per_sample).unwrap_or(i64::MAX);
    let kept_bytes = match (reread, first_read) {
        (0, _) => 0,
        (_, 0) => bytes,
        _ => {
            let share = i128::from(bytes) * i128::try_from(reread).unwrap_or(i128::MAX)
                / i128::try_from(reread + first_read).unwrap_or(i128::MAX);
            i64::try_from(share).unwrap_or(bytes).min(bytes)
        }
    };
    let gain = |credit: &mut i64, by: i64| *credit = credit.saturating_add(by).min(by);
    gain(&mut credit.rereads, kept_bytes);
    gain(&mut credit.first_reads, bytes - kept_bytes);
    out.clear();
    // Room for the most a call reads, once, so that a steady call does not
    // grow it.
    out.reserve(plan.per_sample);
    let (again, first) = scratch.split_at(reread);
    for (chosen, credit) in [
        (again, &mut credit.rereads),
        (first, &mut credit.first_reads),
    ] {
        for &(_, pid, resident) in chosen {
            if *credit <= 0 {
                break;
            }
            *credit = credit.saturating_sub(i64::try_from(resident).unwrap_or(i64::MAX));
            out.push(pid);
        }
    }
}

/// How out of date `process`'s proportional memory is at `at`, as one on
/// screen when `shown`; `None` when it is not.
fn staleness_of(
    process: &Process,
    shown: bool,
    at: Instant,
    plan: &MemoryPlan,
) -> Option<Staleness> {
    let stale = |kind| Some(Staleness { kind, shown });
    if process.stat().kernel_thread {
        return None;
    }
    let resident = process.resident();
    let Some((read_at, detail)) = process.memory() else {
        let waited = process
            .appeared()
            .is_none_or(|appeared| at.saturating_duration_since(appeared) >= plan.wait);
        return if waited {
            stale(Kind::Unread(resident))
        } else {
            None
        };
    };
    // Only a read that worked is read again for moving: a failed one
    // waits to be old.
    if detail.is_ok() {
        // Against `stat`'s figure at the read, not the read's `Rss`: the
        // two are counted differently (see `Process::resident_when_read`).
        let then = process.resident_when_read;
        let moved = resident.abs_diff(then);
        let allowed = plan.moved_bytes.max(then / 100 * plan.moved_percent);
        if moved > allowed {
            return stale(Kind::Moved(moved));
        }
    }
    let age = at.saturating_duration_since(read_at);
    // A failed read is tried again no sooner on screen than off it.
    let max_age = if shown && detail.is_ok() {
        plan.shown_max_age
    } else {
        plan.max_age
    };
    if age < max_age {
        return None;
    }
    stale(Kind::Old(
        u64::try_from(age.as_millis()).unwrap_or(u64::MAX),
    ))
}

#[cfg(test)]
#[path = "stale_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "stale_turns_tests.rs"]
mod turns_tests;
