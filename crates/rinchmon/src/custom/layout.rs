//! What a wanted set resolved to: where each sensor's number sits in a
//! sample, and which of them keep a history.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use rinchmon_probe::handle::Handle;
use rinchmon_probe::names::{DeviceKey, Quantity};

use super::SeenAs;

/// The most series of the wanted set that keep a history, beyond the
/// stock cards' own. Each is a ring of the run's capacity, kept on the
/// sampler's side and again on the window's.
pub const MAX_KEPT: usize = 256;

/// The number the next layout or sensor is given: no two in the process
/// have the same, so a copy of another run's is never taken for its own.
static NUMBERS: AtomicU64 = AtomicU64::new(1);

/// A number nothing else has had.
pub(super) fn next_number() -> u64 {
    NUMBERS.fetch_add(1, Ordering::Relaxed)
}

/// Where a sensor's number sits in a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    /// The device at `index` in its class's list.
    Item {
        /// Its place in the sample's list of its class.
        index: usize,
        /// What is read of it.
        quantity: Quantity,
    },
    /// The class's total.
    Total(Quantity),
    /// No present device has the name's key.
    Absent(Quantity),
    /// The class's devices could not be listed when it was resolved.
    Unlisted(Quantity),
}

/// What is kept of a sensor beyond its latest value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kept {
    /// Nothing: its want keeps only the latest value.
    Latest,
    /// The ring at this place in the layout's [`rings`](Layout::rings).
    Ring(usize),
    /// Nothing: it would have been past [`MAX_KEPT`].
    OverCap,
}

/// What a sensor is the same one by, from one resolution to the next.
///
/// Never a device's [key](DeviceKey): which tier a key is in depends on
/// the other devices present (a second stick with the same serial moves
/// the first to its place), so a key can change while its device stays.
/// A key only matches a saved name to a device; a device is followed by
/// the probe's [`Handle`] for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Follows {
    /// Its want: the one sensor of a name of one device, present or not,
    /// or of a total. It stays the same sensor, and keeps its ring, while
    /// the name's device goes and comes back, whichever device the name
    /// finds then.
    Want,
    /// The device of a selector, or of a name of each device, with this
    /// handle. When the device goes, so does the sensor.
    Device(Handle),
    /// The one sensor of a selector whose class could not be listed.
    Unlisted,
}

/// One resolved sensor, as the layout keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    /// Where its number is.
    pub(super) slot: Slot,
    /// What tells it apart from every other sensor, kept while it resolves
    /// to an equal want and follows the same thing: its ring follows it.
    pub(super) id: u64,
    /// What it is the same sensor by, when the set is resolved again.
    pub(super) follows: Follows,
    /// What is kept of it.
    pub(super) kept: Kept,
}

/// A want's sensors: `len` of them, from `start` in the layout's list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) len: usize,
}

/// A ring the layout keeps: the sensor it is of, by its id and its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RingOf {
    pub(super) id: u64,
    pub(super) sensor: usize,
}

/// More history-keeping series were wanted than are kept.
///
/// The first [`kept`](Self::kept), in the order they were wanted, keep
/// their history; the others show their latest value alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverCap {
    /// How many series asked to keep a history.
    pub asked: usize,
    /// How many do: [`MAX_KEPT`].
    pub kept: usize,
}

impl fmt::Display for OverCap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "too many graphed series: showing the first {} of {}",
            self.kept, self.asked
        )
    }
}

/// A wanted set, resolved against the devices of one sample.
///
/// Its lists are boxed slices of their exact size, made again whole on
/// each resolution: what a layout that went held is given back.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Layout {
    /// Which layout it is: moves on each resolution, 0 for none yet.
    pub(super) generation: u64,
    /// Each want's sensors.
    pub(super) spans: Box<[Span]>,
    /// Every sensor, want by want.
    pub(super) sensors: Box<[Entry]>,
    /// Each sensor's device key, the words a saved name would use for its
    /// device: `None` for a total, and for the one sensor of a selector
    /// whose class could not be listed. Shown and saved, never followed:
    /// see [`Follows`].
    pub(super) keys: Box<[Option<DeviceKey>]>,
    /// How each sensor's device was seen: now, for a present one; last,
    /// for one that is not present, when it was seen at all.
    pub(super) seen: Box<[Option<SeenAs>]>,
    /// The rings kept, in order.
    pub(super) rings: Box<[RingOf]>,
    /// Whether, and by how much, the history-keeping series passed
    /// [`MAX_KEPT`].
    pub(super) over_cap: Option<OverCap>,
}
