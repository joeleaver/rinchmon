//! Every process, read on each sample by a plan that keeps the cost down,
//! and grouped into apps.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::apps::{App, AppTracker, CgroupReads, Node};
use crate::error::Unavailable;
use crate::process::{
    Ended, HistoryShape, MemoryCredit, MemoryPlan, Part, Process, ProcessHistories, ProcessReader,
    Reads, Staleness, stale_memory,
};
use crate::source::Source;

/// How a sampler reads processes. What it reads of every process on every
/// sample is cheap (`stat`); the rest is read by this plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessPlan {
    /// Every this many samples, each process's working folder is read again
    /// (it is read when the process appears in any case). Its `status` and
    /// cgroup are read again with its proportional memory, by
    /// [`memory`](Self::memory).
    pub refresh_every: u32,
    /// Every this many samples, each app's cgroup files are read again
    /// (they are read when it appears in any case).
    pub cgroups_every: u32,
    /// Which processes' proportional memory to read on each sample, those
    /// on screen ([`Demand::memory_of`]) sooner.
    pub memory: MemoryPlan,
    /// The samples an app's history holds.
    pub history: usize,
    /// How each process's own history is laid out
    /// ([`ProcessHistories`]): every process keeps one.
    pub process_history: HistoryShape,
    /// How many threads' waits ([`Demand::waiting_of`]) are read on a
    /// sample, about: when the processes asked for have more threads, each
    /// is read on one sample of several, its waiting then spanning them.
    /// Each thread is a file, so this bounds the cost of what is on screen
    /// however many threads its apps have.
    pub waits_per_sample: u32,
    /// The most samples a process asked for goes between reads of its
    /// waits, however many threads are asked for: past this the cost grows
    /// rather than the figures age.
    pub waits_every_most: u32,
}

impl Default for ProcessPlan {
    /// At one sample a second: each process refreshed every 10 s, each
    /// app's cgroup every 5 s, ten minutes of history (a process's in 200
    /// points of 3 s), and the waits of about 500 threads a sample, each
    /// read at least every 10 s.
    fn default() -> Self {
        Self {
            refresh_every: 10,
            cgroups_every: 5,
            memory: MemoryPlan::default(),
            history: 600,
            process_history: HistoryShape::default(),
            waits_per_sample: 500,
            waits_every_most: 10,
        }
    }
}

/// What the caller wants read of particular processes on each sample: what
/// costs too much to read of every one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Demand {
    /// Read the time each of these processes' threads waited (for a CPU,
    /// and for I/O with the kernel's delay accounting on): the rows on
    /// screen. A process's waiting is known from the second sample that
    /// reads it.
    pub waiting_of: Vec<u32>,
    /// The processes on screen as rows of their own: their proportional
    /// memory is read again sooner ([`MemoryPlan::shown_max_age`]), and
    /// before any other's.
    pub memory_of: Vec<u32>,
    /// The process whose history is open, by its pid and start time
    /// ([`Process::id`]): its proportional memory is read as often as a
    /// row's on screen, so its history's memory is as fresh, and the
    /// sample says whether it still runs ([`Processes::history_of`]).
    pub history_of: Option<(u32, u64)>,
}

impl Clone for Demand {
    fn clone(&self) -> Self {
        Self {
            waiting_of: self.waiting_of.clone(),
            memory_of: self.memory_of.clone(),
            history_of: self.history_of,
        }
    }

    /// Copies into the lists already there, without allocating once they
    /// are long enough.
    fn clone_from(&mut self, source: &Self) {
        self.waiting_of.clone_from(&source.waiting_of);
        self.memory_of.clone_from(&source.memory_of);
        self.history_of = source.history_of;
    }
}

/// A [`Demand`] shared between the thread that knows what is on screen and
/// the sampler's: the one sets it when that changes, the other copies it
/// on each sample.
#[derive(Debug, Clone, Default)]
pub struct SharedDemand(Arc<Mutex<Demand>>);

impl SharedDemand {
    /// Changes what is asked for.
    pub fn set(&self, change: impl FnOnce(&mut Demand)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Copies what is asked for into `into`, reusing its buffers.
    fn copy_into(&self, into: &mut Demand) {
        into.clone_from(&self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// Every process at one sample, and the apps they make up.
#[derive(Debug, Clone, Copy)]
pub struct Processes<'a> {
    /// Every process, in order of pid.
    pub processes: &'a [Box<Process>],
    /// The apps they make up.
    pub apps: &'a [App],
    /// Each process's place in its app's tree, in the order of
    /// [`processes`](Self::processes).
    pub nodes: &'a [Node],
    /// Each process's own history.
    pub histories: &'a ProcessHistories,
    /// The process whose history is open ([`Demand::history_of`]), as
    /// asked for when this sample was taken.
    pub history_of: Option<(u32, u64)>,
    /// The processes that ended since the sample before.
    pub ended: &'a [Ended],
    /// Whether the kernel's delay accounting is on, as last read with the
    /// waits ([`Demand::waiting_of`]): without it no time blocked on I/O
    /// is known.
    pub delay_accounting: bool,
}

/// The part of `asked` (in order of pid) whose waits sample `count`
/// reads: all of them when their threads, as `processes` (in order of pid)
/// last counted them, are within `plan`'s budget, else one of as many
/// parts as it takes, up to its most.
fn waits_part(processes: &[Box<Process>], asked: &[u32], plan: &ProcessPlan, count: u64) -> Part {
    let threads: u64 = asked
        .iter()
        .filter_map(|&pid| {
            let at = processes
                .binary_search_by_key(&pid, |process| process.pid())
                .ok()?;
            Some(u64::from(processes[at].stat().threads))
        })
        .sum();
    let parts = threads
        .div_ceil(u64::from(plan.waits_per_sample.max(1)))
        .clamp(1, u64::from(plan.waits_every_most.max(1)));
    Part::of_sample(count, u32::try_from(parts).unwrap_or(1))
}

/// Reads processes by a [`ProcessPlan`], and groups them into apps.
#[derive(Debug)]
pub(super) struct ProcessCollector {
    reader: ProcessReader,
    tracker: AppTracker,
    histories: ProcessHistories,
    plan: ProcessPlan,
    demand: SharedDemand,
    /// The demand as copied for this sample.
    asked: Demand,
    /// The processes whose memory this sample reads: those out of date.
    stale: Vec<u32>,
    scratch: Vec<(Staleness, u32, u64)>,
    /// The resident memory the next samples may read through.
    memory_credit: MemoryCredit,
    /// Samples taken.
    count: u64,
}

impl ProcessCollector {
    pub(super) fn new(source: &Source, plan: ProcessPlan, demand: SharedDemand) -> Self {
        Self {
            reader: ProcessReader::new(source),
            tracker: AppTracker::new(source, plan.history),
            histories: ProcessHistories::new(plan.process_history),
            plan,
            demand,
            asked: Demand::default(),
            stale: Vec::new(),
            scratch: Vec::new(),
            memory_credit: MemoryCredit::default(),
            count: 0,
        }
    }

    /// Reads every process at `at`.
    pub(super) fn take(&mut self, at: Instant) -> Result<Processes<'_>, Unavailable> {
        self.demand.copy_into(&mut self.asked);
        if let Some((pid, _)) = self.asked.history_of {
            self.asked.memory_of.push(pid);
        }
        // What was out of date at the last sample is read on this one. The
        // rows on screen go in increasing order, as the plan searches them.
        self.asked.memory_of.sort_unstable();
        self.asked.memory_of.dedup();
        stale_memory(
            self.reader.processes(),
            &self.asked.memory_of,
            at,
            &self.plan.memory,
            &mut self.memory_credit,
            &mut self.scratch,
            &mut self.stale,
        );
        // The reader searches both lists by halves.
        self.stale.sort_unstable();
        self.asked.waiting_of.sort_unstable();
        let waiting = waits_part(
            self.reader.processes(),
            &self.asked.waiting_of,
            &self.plan,
            self.count,
        );
        let every = |samples: u32| self.count.is_multiple_of(u64::from(samples.max(1)));
        let refresh = every(self.plan.refresh_every);
        // A unit's breakdown of its memory is read at the folders' slower
        // pace, its use at the cgroups'.
        let cgroups = if refresh {
            CgroupReads::All
        } else if every(self.plan.cgroups_every) {
            CgroupReads::Usage
        } else {
            CgroupReads::New
        };
        self.count += 1;
        let reads = Reads {
            waiting_of: &self.asked.waiting_of,
            waiting,
            memory: None,
            memory_of: &self.stale,
            refresh,
            // A point's I/O is taken between the reads at its two ends.
            io: self.histories.ends_point_next(),
        };
        self.reader
            .sample(at, &reads)
            .map_err(|error| Unavailable::from(&error))?;
        let processes = self.reader.processes();
        self.tracker.update(processes, at, cgroups);
        self.histories.update(processes, at);
        Ok(Processes {
            processes,
            apps: self.tracker.apps(),
            nodes: self.tracker.nodes(),
            histories: &self.histories,
            history_of: self.asked.history_of,
            ended: self.reader.ended(),
            delay_accounting: self.reader.delay_accounting(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{ProcessPlan, waits_part};
    use crate::process::{Part, ProcessReader, Reads};
    use crate::test_support::desktop;

    #[test]
    fn waits_are_read_a_part_a_sample_when_their_threads_pass_the_budget() {
        let mut reader = ProcessReader::new(&desktop());
        let processes = reader
            .sample(Instant::now(), &Reads::default())
            .expect("lists");
        let threads = |pid: u32| {
            processes
                .iter()
                .find(|process| process.pid() == pid)
                .map_or(0, |process| process.stat().threads)
        };
        // The Claude app's first process and a single-threaded one.
        let asked = [2_537_082, 1_507_891];
        let total = threads(1_507_891) + threads(2_537_082);
        assert!(total > 2, "the fixture has a many-threaded process");
        let plan = |per_sample, most| ProcessPlan {
            waits_per_sample: per_sample,
            waits_every_most: most,
            ..ProcessPlan::default()
        };
        assert_eq!(
            waits_part(processes, &asked, &plan(total, 10), 7),
            Part::ALL
        );
        assert_eq!(
            waits_part(processes, &asked, &plan(1, 10), 7),
            Part::of_sample(7, total.min(10)),
            "a part each, up to the most"
        );
        assert_eq!(
            waits_part(processes, &asked, &plan(total - 1, 10), 3),
            Part::of_sample(3, 2)
        );
        assert_eq!(
            waits_part(processes, &[], &plan(1, 10), 3),
            Part::ALL,
            "nothing asked"
        );
    }
}
