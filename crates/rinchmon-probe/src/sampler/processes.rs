//! Every process, read on each sample by a plan that keeps the cost down,
//! and grouped into apps.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::apps::{App, AppTracker, Node};
use crate::error::Unavailable;
use crate::process::{Ended, MemoryPlan, Process, ProcessReader, Reads, Staleness, stale_memory};
use crate::source::Source;

/// How a sampler reads processes. What it reads of every process on every
/// sample is cheap (`stat`); the rest is read by this plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessPlan {
    /// Every this many samples, each process's `status`, working folder and
    /// cgroup are read again (they are read when it appears in any case).
    pub refresh_every: u32,
    /// Every this many samples, each app's cgroup files are read again
    /// (they are read when it appears in any case).
    pub cgroups_every: u32,
    /// Which processes' proportional memory to read on each sample, beside
    /// those [`Demand::memory_of`] asks for.
    pub memory: MemoryPlan,
    /// The samples an app's history holds.
    pub history: usize,
}

impl Default for ProcessPlan {
    /// At one sample a second: each process refreshed every 10 s, each
    /// app's cgroup every 5 s, ten minutes of history.
    fn default() -> Self {
        Self {
            refresh_every: 10,
            cgroups_every: 5,
            memory: MemoryPlan::default(),
            history: 600,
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
    /// Read the proportional memory of these processes on every sample:
    /// the rows expanded to single processes.
    pub memory_of: Vec<u32>,
}

impl Clone for Demand {
    fn clone(&self) -> Self {
        Self {
            waiting_of: self.waiting_of.clone(),
            memory_of: self.memory_of.clone(),
        }
    }

    /// Copies into the lists already there, without allocating once they
    /// are long enough.
    fn clone_from(&mut self, source: &Self) {
        self.waiting_of.clone_from(&source.waiting_of);
        self.memory_of.clone_from(&source.memory_of);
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
    pub processes: &'a [Process],
    /// The apps they make up.
    pub apps: &'a [App],
    /// Each process's place in its app's tree, in the order of
    /// [`processes`](Self::processes).
    pub nodes: &'a [Node],
    /// The processes that ended since the sample before.
    pub ended: &'a [Ended],
    /// Whether the kernel's delay accounting is on, as last read with the
    /// waits ([`Demand::waiting_of`]): without it no time blocked on I/O
    /// is known.
    pub delay_accounting: bool,
}

/// Reads processes by a [`ProcessPlan`], and groups them into apps.
#[derive(Debug)]
pub(super) struct ProcessCollector {
    reader: ProcessReader,
    tracker: AppTracker,
    plan: ProcessPlan,
    demand: SharedDemand,
    /// The demand as copied for this sample.
    asked: Demand,
    /// The processes whose memory this sample reads: the stale ones, then
    /// those asked for.
    memory_of: Vec<u32>,
    stale: Vec<u32>,
    scratch: Vec<(Staleness, u32)>,
    /// Samples taken.
    count: u64,
}

impl ProcessCollector {
    pub(super) fn new(source: &Source, plan: ProcessPlan, demand: SharedDemand) -> Self {
        Self {
            reader: ProcessReader::new(source),
            tracker: AppTracker::new(source, plan.history),
            plan,
            demand,
            asked: Demand::default(),
            memory_of: Vec::new(),
            stale: Vec::new(),
            scratch: Vec::new(),
            count: 0,
        }
    }

    /// Reads every process at `at`.
    pub(super) fn take(&mut self, at: Instant) -> Result<Processes<'_>, Unavailable> {
        self.demand.copy_into(&mut self.asked);
        // What was out of date at the last sample: it is read on this one.
        stale_memory(
            self.reader.processes(),
            at,
            &self.plan.memory,
            &mut self.scratch,
            &mut self.stale,
        );
        self.memory_of.clone_from(&self.stale);
        self.memory_of.extend_from_slice(&self.asked.memory_of);
        // The reader searches both lists by halves.
        self.memory_of.sort_unstable();
        self.asked.waiting_of.sort_unstable();
        let every = |samples: u32| self.count.is_multiple_of(u64::from(samples.max(1)));
        let refresh = every(self.plan.refresh_every);
        let read_cgroups = every(self.plan.cgroups_every);
        self.count += 1;
        let reads = Reads {
            waiting_of: &self.asked.waiting_of,
            memory: None,
            memory_of: &self.memory_of,
            refresh,
        };
        self.reader
            .sample(at, &reads)
            .map_err(|error| Unavailable::from(&error))?;
        let processes = self.reader.processes();
        self.tracker.update(processes, at, read_cgroups);
        Ok(Processes {
            processes,
            apps: self.tracker.apps(),
            nodes: self.tracker.nodes(),
            ended: self.reader.ended(),
            delay_accounting: self.reader.delay_accounting(),
        })
    }
}
