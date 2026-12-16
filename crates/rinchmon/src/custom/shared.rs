//! How the window's wanted set reaches the sampler's thread.

use std::sync::{Arc, Mutex, PoisonError};

use super::Wanted;

/// The wanted set, shared by the window, which sets it when its layout
/// changes, and the sampler, which looks on each sample whether it changed.
///
/// Looking costs a lock and a comparison: the set is copied only when it
/// was set since the sampler last copied it, so a steady sample allocates
/// nothing.
#[derive(Debug, Clone, Default)]
pub struct SharedWanted(Arc<Mutex<Posted>>);

/// The set, and how many times it was set.
#[derive(Debug, Default)]
struct Posted {
    version: u64,
    wanted: Wanted,
}

impl SharedWanted {
    /// Asks for `wanted` from the next sample on, in place of what was
    /// asked for before; its version, which the readings resolved from it
    /// carry ([`Readings::version`](super::Readings::version)).
    pub fn set(&self, wanted: Wanted) -> u64 {
        let mut posted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        posted.version += 1;
        posted.wanted = wanted;
        posted.version
    }

    /// Calls `changed` with the set and its version when it was set since
    /// `seen`, the version last copied, and moves `seen` on to it.
    pub(crate) fn if_changed(&self, seen: &mut u64, changed: impl FnOnce(&Wanted, u64)) {
        let posted = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if posted.version != *seen {
            *seen = posted.version;
            changed(&posted.wanted, posted.version);
        }
    }
}
