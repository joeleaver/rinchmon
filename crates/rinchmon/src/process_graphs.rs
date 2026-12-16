//! The open process's graphs: its history, as the detail view draws it,
//! kept once the process has ended until the view is closed.
//!
//! The rings are made when the store is, at the points a process's history
//! holds, and only refilled after: following a process allocates nothing.

use std::time::SystemTime;

use rinchmon_probe::process::{HistoryShape, Point, Unread};

use crate::graph::{MAX_POINTS, Samples};
use crate::opened::Opened;
use crate::store;

/// The memory graph's series, stacked: RAM, then swap.
pub const PROCESS_MEMORY_SERIES: usize = 2;
/// The I/O graph's series, as lines: read, then written.
pub const PROCESS_IO_SERIES: usize = 2;

/// The open process's history, a sample of each graph per point.
#[derive(Debug, PartialEq)]
pub struct ProcessGraphs {
    /// The process shown (its pid and start time); `None` when none is.
    pub process: Option<(u32, u64)>,
    /// Whether it has ended: its graphs then stay as they last were.
    pub ended: bool,
    /// The CPU it used, in threads' worth.
    pub using: Samples,
    /// Its RAM and swap, in bytes.
    pub memory: Samples,
    /// Bytes it caused to be read from and written to storage a second.
    pub io: Samples,
    /// Its threads.
    pub threads: Samples,
    /// How many samples a point spans.
    pub samples_per_point: u32,
    /// When its newest point ended.
    pub latest: Option<SystemTime>,
    /// What of it could not be read: its memory or I/O graph is then
    /// unavailable, never zero.
    pub unread: Unread,
}

impl Clone for ProcessGraphs {
    fn clone(&self) -> Self {
        let mut graphs = Self::new(self.using.capacity());
        graphs.clone_from(self);
        graphs
    }

    /// Copies into this one's rings: of the same size, it allocates
    /// nothing.
    fn clone_from(&mut self, source: &Self) {
        self.process = source.process;
        self.ended = source.ended;
        self.using.clone_from(&source.using);
        self.memory.clone_from(&source.memory);
        self.io.clone_from(&source.io);
        self.threads.clone_from(&source.threads);
        self.samples_per_point = source.samples_per_point;
        self.latest = source.latest;
        self.unread = source.unread;
    }
}

impl ProcessGraphs {
    /// Brings this copy of `source` up to date. Its graphs are refilled
    /// from the process's points every sample, so they are copied whole
    /// ([`History::catch_up`] finds them of a new run): as many points
    /// as a graph draws, at most.
    ///
    /// [`History::catch_up`]: crate::history::History::catch_up
    pub fn catch_up(&mut self, source: &Self) {
        self.process = source.process;
        self.ended = source.ended;
        self.using.catch_up(&source.using);
        self.memory.catch_up(&source.memory);
        self.io.catch_up(&source.io);
        self.threads.catch_up(&source.threads);
        self.samples_per_point = source.samples_per_point;
        self.latest = source.latest;
        self.unread = source.unread;
    }

    /// Graphs of `points` points each, showing no process.
    #[must_use]
    pub fn new(points: usize) -> Self {
        Self {
            process: None,
            ended: false,
            using: Samples::new(1, points),
            memory: Samples::new(PROCESS_MEMORY_SERIES, points),
            io: Samples::new(PROCESS_IO_SERIES, points),
            threads: Samples::new(1, points),
            samples_per_point: 1,
            latest: None,
            unread: Unread::default(),
        }
    }

    /// Graphs of the points a process's history holds when the window's
    /// histories hold `samples` samples: as many as a graph draws, at
    /// most.
    #[must_use]
    pub fn for_samples(samples: usize) -> Self {
        Self::new(shape(samples).points)
    }

    /// Takes `opened`, from a sample recorded at `at`. A process that runs
    /// has its graphs refilled from its points. One that has ended keeps
    /// what it showed, marked ended; one asked for that was never seen
    /// running (it ended as it was opened) shows nothing, ended.
    pub fn record(&mut self, opened: &Opened, at: SystemTime) {
        let Some(asked) = opened.asked else {
            self.process = None;
            self.ended = false;
            self.clear();
            return;
        };
        if !opened.running {
            if self.process != Some(asked) {
                self.process = Some(asked);
                self.clear();
            }
            self.ended = true;
            return;
        }
        self.process = Some(asked);
        self.ended = false;
        self.samples_per_point = opened.samples_per_point.max(1);
        self.clear();
        self.latest = opened.newest_ago.and_then(|ago| at.checked_sub(ago));
        self.unread = opened.unread;
        for point in &opened.points {
            push(self, point);
        }
    }

    fn clear(&mut self) {
        self.using.clear();
        self.memory.clear();
        self.io.clear();
        self.threads.clear();
        self.latest = None;
        self.unread = Unread::default();
    }
}

/// How a process's history is laid out when the window's histories hold
/// `samples` samples: their span, in as many points as a graph draws, at
/// most. The sampler is given the same.
#[must_use]
pub fn shape(samples: usize) -> HistoryShape {
    HistoryShape::covering(samples, MAX_POINTS)
}

/// Adds `point`'s values to the graphs; an unknown value (NaN) is a gap.
fn push(graphs: &mut ProcessGraphs, point: &Point) {
    let value = |value: f32| f64::from(value);
    store::push(&mut graphs.using, Some(&[value(point.using)]));
    store::push(
        &mut graphs.memory,
        Some(&[value(point.ram), value(point.swap)]),
    );
    store::push(
        &mut graphs.io,
        Some(&[value(point.read), value(point.write)]),
    );
    store::push(&mut graphs.threads, Some(&[f64::from(point.threads)]));
}

#[cfg(test)]
#[path = "process_graphs_tests.rs"]
mod tests;
