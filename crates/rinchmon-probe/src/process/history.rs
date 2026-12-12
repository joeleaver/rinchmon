//! Each live process's history: its CPU, memory, storage I/O and threads,
//! a point every few samples, in a ring of a fixed size.
//!
//! A point stands for the samples since the one before: its CPU and I/O
//! are their averages over that span, taken from the kernel's cumulative
//! counters, so they are exact however many samples it spans; its memory
//! and threads are as they were at its end. The points are as many as a
//! graph draws ([`HistoryShape`]), so a process's history costs the same
//! whatever the span kept.
//!
//! [`ProcessHistories`] keeps one ring per process, by its identity (pid
//! and start time), in one list ordered as the processes are, which each
//! update brings up to the processes in place. A ring is kept as columns
//! ([`Points`]), each stored only once it has more than one value to hold:
//! a process that sleeps, as most do, has its CPU and I/O (none) stand for
//! a run, as a single thread's count and a kernel thread's memory (none)
//! do. A ring's columns come from a pool, and go back to it when its
//! process ends. An update takes back the rings of every process that has
//! ended before it hands any out, so a process that starts as another ends
//! takes that one's storage: the columns held are as many as the processes
//! running need, plus at most [`SPARE_COLUMNS`] of each kind kept for the
//! next to need one. Past that, a column given back is freed. While the
//! processes stay the same, an update allocates nothing, but for the first
//! point that breaks a run of a process's column: at most once a column in
//! a process's life, and from the spares when there are any.

use std::time::{Duration, Instant};

use super::points::Spares;
pub use super::points::{Point, Points};
use super::{IoCounters, Process};
use crate::Unavailable;
use crate::room::make_room;

/// How many columns of rings of processes that ended are kept for the next
/// to need one, of each kind ([`Points`]); the rest are freed, so the memory
/// held follows the processes running.
pub const SPARE_COLUMNS: usize = 64;

/// How a history is laid out: how many samples a point spans, and how
/// many points a ring holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryShape {
    /// The samples each point spans (at least one).
    pub samples_per_point: u32,
    /// The points a ring holds (at least one).
    pub points: usize,
}

impl HistoryShape {
    /// The shape that covers `samples` samples in at most `most_points`
    /// points: a point a sample when they fit, else as few samples a point
    /// as it takes.
    #[must_use]
    pub fn covering(samples: usize, most_points: usize) -> Self {
        let samples = samples.max(1);
        let per_point = samples.div_ceil(most_points.max(1));
        Self {
            samples_per_point: u32::try_from(per_point).unwrap_or(u32::MAX),
            points: samples.div_ceil(per_point),
        }
    }
}

impl Default for HistoryShape {
    /// Ten minutes at one sample a second, in 200 points of 3 s.
    fn default() -> Self {
        Self::covering(600, 200)
    }
}

/// Where a process's current point started.
#[derive(Debug, Clone, Copy)]
struct Mark {
    at: Instant,
    cpu_ticks: u64,
    io: Option<IoCounters>,
}

impl Mark {
    fn of(process: &Process, at: Instant) -> Self {
        Self {
            at,
            cpu_ticks: process.stat().cpu_ticks(),
            io: process.io().ok(),
        }
    }
}

/// Why a process's memory and storage I/O could not be read when its last
/// point ended: its points then have none. `None` where it could be, or
/// no point has ended. Another user's process has neither readable without
/// privilege: the kernel checks `smaps_rollup` and `io` as it checks a
/// ptrace (`fs/proc/base.c`, `proc_mem_open` and `do_io_accounting`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unread {
    /// Why its proportional memory could not be read.
    pub memory: Option<Unavailable>,
    /// Why its storage I/O could not be read.
    pub io: Option<Unavailable>,
}

impl Unread {
    /// What could not be read of `process`, as last read. Memory not read
    /// yet (it is read a few processes at a time) is not unavailable.
    fn of(process: &Process) -> Self {
        Self {
            memory: process.memory().and_then(|(_, detail)| detail.err()),
            io: process.io().err(),
        }
    }
}

/// One process's history and where its current point started.
#[derive(Debug)]
struct Entry {
    id: (u32, u64),
    points: Points,
    mark: Option<Mark>,
    /// What could not be read of it when its last point ended.
    unread: Unread,
}

impl Entry {
    /// The entry of the process `id`, just found, with an empty ring of
    /// `capacity` points.
    fn new(id: (u32, u64), capacity: usize) -> Self {
        Self {
            id,
            points: Points::new(capacity),
            mark: None,
            unread: Unread::default(),
        }
    }
}

/// Every live process's history, in pooled rings of a fixed size.
#[derive(Debug)]
pub struct ProcessHistories {
    shape: HistoryShape,
    ticks_per_second: u64,
    /// One per process of the last update, in its order (by pid).
    entries: Vec<Entry>,
    /// Columns of rings of processes that ended, for new ones.
    spares: Spares,
    /// Updates made.
    updates: u64,
    /// When the newest point ended.
    newest: Option<Instant>,
}

impl ProcessHistories {
    /// Histories laid out as `shape` says.
    #[must_use]
    pub fn new(shape: HistoryShape) -> Self {
        Self {
            shape: HistoryShape {
                samples_per_point: shape.samples_per_point.max(1),
                points: shape.points.max(1),
            },
            ticks_per_second: super::clock_ticks_per_second().max(1),
            entries: Vec::new(),
            spares: Spares::default(),
            updates: 0,
            newest: None,
        }
    }

    /// How they are laid out.
    #[must_use]
    pub fn shape(&self) -> HistoryShape {
        self.shape
    }

    /// Whether the next update ends a point: the processes it is given
    /// should have had their I/O read ([`Reads::io`](super::Reads::io)) on
    /// that sample, since a point's I/O is taken between the readings at
    /// its two ends.
    #[must_use]
    pub fn ends_point_next(&self) -> bool {
        self.updates
            .is_multiple_of(u64::from(self.shape.samples_per_point))
    }

    /// When the newest point ended: every process's newest point ends
    /// then. `None` until a point has.
    #[must_use]
    pub fn newest(&self) -> Option<Instant> {
        self.newest
    }

    /// The history of the process with this identity ([`Process::id`]),
    /// while it runs.
    #[must_use]
    pub fn of(&self, id: (u32, u64)) -> Option<&Points> {
        self.entry(id).map(|entry| &entry.points)
    }

    /// What could not be read of the process with this identity when its
    /// last point ended. Nothing when all could, or no point of it has
    /// ended, or it is not running.
    #[must_use]
    pub fn unread(&self, id: (u32, u64)) -> Unread {
        self.entry(id)
            .map_or_else(Unread::default, |entry| entry.unread)
    }

    /// The entry of the process with this identity, while it runs.
    fn entry(&self, id: (u32, u64)) -> Option<&Entry> {
        let at = self
            .entries
            .binary_search_by_key(&id.0, |entry| entry.id.0)
            .ok()?;
        Some(&self.entries[at]).filter(|entry| entry.id == id)
    }

    /// How many columns are stored, the spare ones included: those of
    /// the running processes' rings that hold more than a run, and those
    /// kept for the next to need one.
    #[must_use]
    pub fn columns_held(&self) -> usize {
        let running: usize = self
            .entries
            .iter()
            .map(|entry| entry.points.columns())
            .sum();
        running + self.spares.columns()
    }

    /// Brings the histories up to `processes` (in order of pid, as a
    /// [`ProcessReader`](super::ProcessReader) gives them), read at `at`:
    /// ended processes give their rings back, new ones are given one, and
    /// when a point ends, every process's is added.
    pub fn update(&mut self, processes: &[Box<Process>], at: Instant) {
        let ends_point = self.ends_point_next();
        self.updates += 1;
        self.follow(processes);
        for (entry, process) in self.entries.iter_mut().zip(processes) {
            match entry.mark {
                Some(mark) if ends_point => {
                    entry.points.push(
                        point(process, mark, at, self.ticks_per_second),
                        &mut self.spares,
                    );
                    entry.mark = Some(Mark::of(process, at));
                    entry.unread = Unread::of(process);
                }
                Some(_) => {}
                // A process seen for the first time starts its first point.
                None => entry.mark = Some(Mark::of(process, at)),
            }
        }
        if ends_point {
            self.newest = Some(at);
        }
    }

    /// Lines the entries up with `processes`, in place: those whose
    /// process ended give their rings back first, then each new process is
    /// given an empty one, which allocates nothing.
    fn follow(&mut self, processes: &[Box<Process>]) {
        let spares = &mut self.spares;
        let mut next = 0;
        self.entries.retain_mut(|entry| {
            while processes
                .get(next)
                .is_some_and(|process| process.pid() < entry.id.0)
            {
                next += 1;
            }
            // A pid now standing for another process ended the old one.
            let running = processes
                .get(next)
                .is_some_and(|process| process.id() == entry.id);
            if !running {
                std::mem::replace(&mut entry.points, Points::unallocated()).release(spares);
            }
            running
        });
        // What is past the spares is freed.
        self.spares.truncate(SPARE_COLUMNS);
        // The entries kept are in order, each the entry of one of the
        // processes: they are moved to their processes' places, from the
        // last back, and the places left are given new entries. A place is
        // written only once the entry there has moved.
        let mut kept = self.entries.len();
        make_room(&mut self.entries, processes.len());
        self.entries
            .resize_with(processes.len(), || Entry::new((0, 0), 0));
        for (at, process) in processes.iter().enumerate().rev() {
            let id = process.id();
            if kept > 0 && self.entries[kept - 1].id == id {
                kept -= 1;
                self.entries.swap(kept, at);
            } else {
                self.entries[at] = Entry::new(id, self.shape.points);
            }
        }
    }
}

/// The point of `process` from `mark` to `at`.
fn point(process: &Process, mark: Mark, at: Instant, ticks_per_second: u64) -> Point {
    let span = at.saturating_duration_since(mark.at).as_secs_f64();
    let per_second = |amount: u64| -> f32 {
        if span > 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_precision_loss,
                reason = "a rate to draw needs no more than f32's precision"
            )]
            let rate = (amount as f64 / span) as f32;
            rate
        } else {
            f32::NAN
        }
    };
    let ticks = process.stat().cpu_ticks().saturating_sub(mark.cpu_ticks);
    let busy = Duration::from_secs(ticks / ticks_per_second)
        + Duration::from_nanos((ticks % ticks_per_second) * 1_000_000_000 / ticks_per_second);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a share to draw needs no more than f32's precision"
    )]
    let using = if span > 0.0 {
        (busy.as_secs_f64() / span) as f32
    } else {
        f32::NAN
    };
    let (read, write) = match (process.io(), mark.io) {
        (Ok(now), Some(then)) => (
            per_second(now.read_bytes.saturating_sub(then.read_bytes)),
            per_second(now.write_bytes.saturating_sub(then.write_bytes)),
        ),
        _ => (f32::NAN, f32::NAN),
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "bytes to draw need no more than f32's precision"
    )]
    let (ram, swap) = if process.proportional() {
        (process.ram() as f32, process.swap() as f32)
    } else {
        (f32::NAN, f32::NAN)
    };
    Point {
        using,
        ram,
        swap,
        read,
        write,
        threads: process.stat().threads,
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
