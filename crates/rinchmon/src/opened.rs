//! The history of the process whose detail view is open, as one sample
//! carries it to the window.
//!
//! The sampler keeps every process's history ([`ProcessHistories`]); only
//! the open one's is copied into the frame, into a list that keeps its
//! buffer, so a steady sample allocates nothing.
//!
//! [`ProcessHistories`]: rinchmon_probe::process::ProcessHistories

use std::time::{Duration, Instant};

use rinchmon_probe::Unavailable;
use rinchmon_probe::process::Point;
use rinchmon_probe::sampler::Processes;

/// The open process's history at one sample.
#[derive(Debug, Default, PartialEq)]
pub struct Opened {
    /// The process asked for (its pid and start time), as the sample saw
    /// the request; `None` when none was.
    pub asked: Option<(u32, u64)>,
    /// Whether it was running at the sample; its points are empty when
    /// not.
    pub running: bool,
    /// Its points, oldest first.
    pub points: Vec<Point>,
    /// How many samples a point spans.
    pub samples_per_point: u32,
    /// How long before the sample the newest point ended; `None` until a
    /// point has.
    pub newest_ago: Option<Duration>,
    /// Why its I/O could not be read, when it could not: another user's
    /// process, say.
    pub io_unavailable: Option<Unavailable>,
}

impl Clone for Opened {
    fn clone(&self) -> Self {
        let mut opened = Self::default();
        opened.clone_from(self);
        opened
    }

    /// Copies into the list `self` already has, made as long as the
    /// source's could grow, so it never grows as the points come.
    fn clone_from(&mut self, source: &Self) {
        self.asked = source.asked;
        self.running = source.running;
        self.points.clear();
        self.points.reserve_exact(source.points.capacity());
        self.points.extend_from_slice(&source.points);
        self.samples_per_point = source.samples_per_point;
        self.newest_ago = source.newest_ago;
        self.io_unavailable = source.io_unavailable;
    }
}

impl Opened {
    /// Brings it up to `processes`, read at `taken`; with none read, no
    /// process is running.
    pub fn fill(&mut self, processes: Option<&Processes<'_>>, taken: Instant) {
        self.points.clear();
        self.running = false;
        self.newest_ago = None;
        self.io_unavailable = None;
        let Some(processes) = processes else {
            self.asked = None;
            return;
        };
        let histories = processes.histories;
        self.asked = processes.history_of;
        self.samples_per_point = histories.shape().samples_per_point;
        self.newest_ago = histories
            .newest()
            .map(|newest| taken.saturating_duration_since(newest));
        if let Some(points) = self.asked.and_then(|id| histories.of(id)) {
            self.running = true;
            // As long as a ring, once, so it never grows as points come.
            self.points.reserve_exact(points.capacity());
            self.points.extend(points.iter().copied());
            self.io_unavailable = self.asked.and_then(|id| histories.io_unavailable(id));
        }
    }
}
