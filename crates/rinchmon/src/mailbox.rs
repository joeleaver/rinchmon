//! How samples cross from the sampler's thread to the window's: the
//! sampler fills one frame in place and numbers it; the window, whenever
//! it gets to it, records the newest, and a gap for each it missed.
//!
//! The window can fall behind (a stall, a busy compositor): several
//! samples are then taken before it looks once. Their values are gone, as
//! the frame is filled in place so that a sample allocates nothing; what
//! stays true is how many there were, so each missed one is a gap and the
//! histories keep one point a sample.

use std::time::SystemTime;

use rinchmon_probe::sampler::Sample;

use crate::frame::Frame;
use crate::store::Store;

/// The newest sample, as the sampler leaves it for the window.
#[derive(Debug, Default)]
pub struct Mailbox {
    /// The newest sample's values.
    frame: Frame,
    /// How many samples have been posted: the newest's number.
    posted: u64,
    /// When the newest was taken.
    taken: Option<SystemTime>,
}

impl Mailbox {
    /// Fills in `sample`, taken at `taken`; its number.
    pub fn post(&mut self, sample: &Sample<'_>, taken: SystemTime) -> u64 {
        self.frame.fill(sample);
        self.posted += 1;
        self.taken = Some(taken);
        self.posted
    }
}

/// The window's side: which sample it recorded last.
#[derive(Debug, Default)]
pub struct Recorder {
    /// The number of the sample recorded last; 0 before the first.
    recorded: u64,
}

impl Recorder {
    /// The sample `mailbox` holds, if it was not recorded yet, with how
    /// many were posted since the last one recorded and missed.
    pub fn take<'a>(&mut self, mailbox: &'a Mailbox) -> Option<Delivery<'a>> {
        let taken = mailbox.taken?;
        if mailbox.posted <= self.recorded {
            return None;
        }
        let missed = mailbox.posted - self.recorded - 1;
        self.recorded = mailbox.posted;
        Some(Delivery {
            frame: &mailbox.frame,
            taken,
            missed: usize::try_from(missed).unwrap_or(usize::MAX),
        })
    }
}

/// A sample the window has not recorded yet.
#[derive(Debug)]
pub struct Delivery<'a> {
    /// Its values.
    pub frame: &'a Frame,
    /// When it was taken.
    pub taken: SystemTime,
    /// How many samples before it the window missed.
    pub missed: usize,
}

impl Delivery<'_> {
    /// Adds a gap to `store`'s histories for each missed sample, then this
    /// sample.
    pub fn record(&self, store: &mut Store) {
        // More gaps than the histories hold would only push gaps out.
        for _ in 0..self.missed.min(store.capacity()) {
            store.skip();
        }
        store.record(self.frame, self.taken);
    }
}

#[cfg(test)]
#[path = "mailbox_tests.rs"]
mod tests;
