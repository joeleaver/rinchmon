//! The handle the probe gives each device it finds: what runtime state
//! follows a device by, from one scan of its list to the next.
//!
//! A device's [key](crate::names::DeviceKey) is no such thing. Which tier
//! it is in depends on the other devices present: a second stick with the
//! same serial moves the first to its place, and a `mon0` with
//! `wlp2s0`'s address moves `wlp2s0` to its name. A key is for matching a
//! saved layout to the devices present, never for following a device
//! while it stays.

use std::sync::atomic::{AtomicU64, Ordering};

/// The number the next handle is given.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The probe's handle for one device it found.
///
/// A collector gives one when it first finds a device, and keeps it while
/// that is the same device, across changes to the list around it. A device
/// found to be another (a disk with a new `diskseq`, an interface with a
/// new index) gets a new one. No two devices in the process ever have the
/// same handle, and none is ever saved: it means nothing in another run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(u64);

impl Handle {
    /// A handle no device has had.
    pub(crate) fn next() -> Self {
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
