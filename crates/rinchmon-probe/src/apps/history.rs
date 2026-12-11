//! Each app's history, in rings of a fixed size that are reused when an
//! app goes away.

/// The last `capacity` values pushed, oldest dropped first. Its storage is
/// allocated once, when it is made, except for the tracker's
/// [`unallocated`](Self::unallocated) placeholder, which is replaced by a
/// ring with storage before anything is pushed to it.
#[derive(Debug, Clone)]
pub struct Ring<T> {
    values: Vec<T>,
    /// Where the next value goes.
    next: usize,
    len: usize,
}

impl<T: Copy + Default> Ring<T> {
    /// An empty ring holding up to `capacity` values (at least one).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            values: vec![T::default(); capacity.max(1)],
            next: 0,
            len: 0,
        }
    }

    /// A ring that holds nothing and has no storage: an app's until the
    /// tracker gives it one (`capacity` 0). It allocates nothing.
    pub(super) const fn unallocated() -> Self {
        Self {
            values: Vec::new(),
            next: 0,
            len: 0,
        }
    }

    /// Adds `value`, dropping the oldest when full. Not for an
    /// [`unallocated`](Self::unallocated) ring, which has nowhere to put it.
    pub fn push(&mut self, value: T) {
        debug_assert!(!self.values.is_empty(), "pushed to an unallocated ring");
        self.values[self.next] = value;
        self.next = (self.next + 1) % self.values.len();
        self.len = (self.len + 1).min(self.values.len());
    }

    /// The value pushed `back` pushes ago: 0 is the newest. `None` when the
    /// ring does not hold one that old.
    #[must_use]
    pub fn back(&self, back: usize) -> Option<T> {
        (back < self.len).then(|| {
            let size = self.values.len();
            self.values[(self.next + size - 1 - back) % size]
        })
    }

    /// How many values it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// How many values it can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.values.len()
    }

    /// Empties it, keeping its storage.
    pub fn clear(&mut self) {
        self.next = 0;
        self.len = 0;
    }
}

/// An app's history: one value a sample, for the hover readout's "Biggest
/// then" and the 10-minute memory change.
#[derive(Debug, Clone)]
pub struct History {
    /// Its RAM in bytes, as [`Totals::ram`](super::Totals::ram).
    pub ram: Ring<u64>,
    /// Its swapped-out memory in bytes, as
    /// [`Totals::swap`](super::Totals::swap).
    pub swap: Ring<u64>,
    /// The CPU its processes used, in threads' worth.
    pub using: Ring<f32>,
}

impl History {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            ram: Ring::new(capacity),
            swap: Ring::new(capacity),
            using: Ring::new(capacity),
        }
    }

    /// A history with no storage, which allocates nothing: a new app's
    /// until the tracker gives it one.
    pub(super) const fn unallocated() -> Self {
        Self {
            ram: Ring::unallocated(),
            swap: Ring::unallocated(),
            using: Ring::unallocated(),
        }
    }

    /// Whether it has storage: not [`unallocated`](Self::unallocated).
    pub(super) fn is_allocated(&self) -> bool {
        self.ram.capacity() > 0
    }

    pub(super) fn clear(&mut self) {
        self.ram.clear();
        self.swap.clear();
        self.using.clear();
    }

    /// How much its RAM and swap together changed over the last `samples`
    /// samples, in bytes: against the oldest value held, for an app
    /// younger than that. `None` until it has two samples.
    #[must_use]
    pub fn memory_change(&self, samples: usize) -> Option<i64> {
        let held = self.ram.len().min(self.swap.len());
        if held < 2 || samples == 0 {
            return None;
        }
        let back = samples.min(held - 1);
        let total = |back| {
            let total = self.ram.back(back)? + self.swap.back(back)?;
            i64::try_from(total).ok()
        };
        Some(total(0)? - total(back)?)
    }

    /// Whether it holds a value `samples` samples back, so that
    /// [`memory_change`](Self::memory_change) over them spans them all
    /// rather than the app's life so far.
    #[must_use]
    pub fn holds(&self, samples: usize) -> bool {
        self.ram.len().min(self.swap.len()) > samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_keeps_the_newest_values() {
        let mut ring = Ring::new(3);
        assert!(ring.is_empty());
        for value in 1..=5_u64 {
            ring.push(value);
        }
        assert_eq!(ring.len(), 3);
        assert_eq!(
            [ring.back(0), ring.back(1), ring.back(2)],
            [Some(5), Some(4), Some(3)]
        );
        assert_eq!(ring.back(3), None);
        ring.clear();
        assert_eq!((ring.len(), ring.capacity(), ring.back(0)), (0, 3, None));
    }

    #[test]
    fn memory_change_is_against_the_oldest_held() {
        let mut history = History::new(600);
        history.ram.push(100);
        history.swap.push(10);
        assert_eq!(history.memory_change(600), None);
        for ram in [150, 90, 400] {
            history.ram.push(ram);
            history.swap.push(20);
        }
        assert_eq!(history.memory_change(1), Some(310));
        assert_eq!(history.memory_change(600), Some(310));
        assert_eq!(history.memory_change(2), Some(250));
        assert!(history.holds(3));
        assert!(!history.holds(4), "four values hold three samples back");
    }
}
