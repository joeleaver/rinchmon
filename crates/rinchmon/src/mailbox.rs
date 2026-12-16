//! How samples cross from the sampler's thread to the window's.
//!
//! The sampler fills one frame in place and records it in the histories
//! itself, so every sample is in the histories whether or not the window
//! keeps up. It then rings the window, unless a ring is already waiting:
//! however long the window stalls, at most one ring is queued for it. On a
//! ring the window copies the newest frame into its own, and brings its
//! copy of the histories up to date ([`Store::catch_up`]): only the
//! samples taken since its last copy cross, into buffers it already has.
//! What the custom cards' widgets want ([`SharedWanted`]) is looked at as
//! each sample is posted, and copied only when the window changed it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use rinchmon_probe::sampler::Sample;

use crate::custom::SharedWanted;
use crate::frame::Frame;
use crate::store::Store;

/// The newest sample and every sample's history, as the sampler leaves
/// them for the window.
#[derive(Debug)]
pub struct Mailbox {
    /// The newest sample's values.
    frame: Frame,
    /// Every sample, recorded as it was taken.
    store: Store,
    /// How many samples have been posted: the newest's number.
    posted: u64,
    /// What the custom cards' widgets want, as the window sets it.
    wanted: SharedWanted,
    /// The version of it the frame was last asked for.
    wanted_seen: u64,
}

impl Mailbox {
    /// An empty mailbox whose histories keep `capacity` samples, and
    /// whose apps' memory change is taken over `change_over` samples.
    #[must_use]
    pub fn new(capacity: usize, change_over: usize) -> Self {
        Self {
            frame: Frame {
                change_over,
                ..Frame::default()
            },
            store: Store::new(capacity),
            posted: 0,
            wanted: SharedWanted::default(),
            wanted_seen: 0,
        }
    }

    /// Fills in `sample`, taken at `taken`, and records it; its number.
    pub fn post(&mut self, sample: &Sample<'_>, taken: SystemTime) -> u64 {
        let custom = &mut self.frame.custom;
        self.wanted
            .if_changed(&mut self.wanted_seen, |wanted, version| {
                custom.want(wanted, version);
            });
        self.frame.fill(sample);
        self.store.record(&self.frame, taken);
        self.posted += 1;
        self.posted
    }

    /// The newest sample's values.
    #[must_use]
    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    /// Every sample's history.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// How many samples have been posted.
    #[must_use]
    pub fn posted(&self) -> u64 {
        self.posted
    }

    /// Where the window sets what the custom cards' widgets want: the
    /// sample after it is set reads it.
    #[must_use]
    pub fn wanted(&self) -> &SharedWanted {
        &self.wanted
    }
}

/// The mailbox both threads share, and whether a ring is waiting.
#[derive(Debug)]
pub struct Handoff {
    /// The newest sample and the histories.
    mailbox: Mutex<Mailbox>,
    /// Whether the window was rung and has not answered yet.
    rung: AtomicBool,
}

impl Handoff {
    /// An empty hand-off whose histories keep `capacity` samples, and
    /// whose apps' memory change is taken over `change_over` samples.
    #[must_use]
    pub fn new(capacity: usize, change_over: usize) -> Self {
        Self {
            mailbox: Mutex::new(Mailbox::new(capacity, change_over)),
            rung: AtomicBool::new(false),
        }
    }

    /// The sampler's side: posts `sample`, taken at `taken`, then calls
    /// `ring` with its number unless the window was rung already and has
    /// not answered.
    pub fn post(&self, sample: &Sample<'_>, taken: SystemTime, ring: impl FnOnce(u64)) {
        let posted = self.lock().post(sample, taken);
        if !self.rung.swap(true, Ordering::AcqRel) {
            ring(posted);
        }
    }

    /// Where the window sets what the custom cards' widgets want.
    #[must_use]
    pub fn wanted(&self) -> SharedWanted {
        self.lock().wanted.clone()
    }

    /// The mailbox, whichever thread held it last.
    fn lock(&self) -> MutexGuard<'_, Mailbox> {
        self.mailbox.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The window's side: which sample it copied last.
#[derive(Debug, Default)]
pub struct Reader {
    /// The number of the sample copied last; 0 before the first.
    seen: u64,
}

impl Reader {
    /// Answers a ring: the mailbox, if it holds a sample this reader has
    /// not seen.
    ///
    /// The ring is answered before the mailbox is read, so a sample posted
    /// from then on rings again: none is left unseen.
    pub fn take<'a>(&mut self, handoff: &'a Handoff) -> Option<MutexGuard<'a, Mailbox>> {
        handoff.rung.store(false, Ordering::Release);
        let mailbox = handoff.lock();
        if mailbox.posted <= self.seen {
            return None;
        }
        self.seen = mailbox.posted;
        Some(mailbox)
    }
}

#[cfg(test)]
#[path = "mailbox_tests.rs"]
mod tests;
