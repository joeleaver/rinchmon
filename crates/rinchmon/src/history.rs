//! A fixed-capacity history of samples.
//!
//! A graph keeps the last few minutes of a statistic. [`History`] holds them
//! in a ring that is allocated once, when it is made, and never grows: once
//! it is full, each new sample overwrites the oldest.
//!
//! A copy of a history is brought up to date with [`History::catch_up`],
//! which copies only the samples pushed since the copy was made: what it
//! costs depends on how many samples are new, not on the capacity.

use std::sync::atomic::{AtomicU64, Ordering};

/// The number the next run of pushes is given. Each history starts a run
/// when it is made and when it is cleared.
static RUNS: AtomicU64 = AtomicU64::new(0);

/// A number no other run has had.
fn next_run() -> u64 {
    RUNS.fetch_add(1, Ordering::Relaxed)
}

/// The last `capacity` samples pushed, oldest first.
///
/// The buffer is allocated by [`History::new`] and never again: [`push`]
/// writes in place, and iterating borrows.
///
/// [`push`]: History::push
#[derive(Debug)]
pub struct History<T> {
    /// The ring's storage. Its length is the capacity.
    slots: Box<[T]>,
    /// The slot the next sample goes in.
    next: usize,
    /// How many slots hold a sample, up to the capacity.
    len: usize,
    /// How many samples were ever pushed.
    pushed: u64,
    /// Which run of pushes it holds: a copy holds its source's, and a
    /// history that is made or cleared starts a new one.
    run: u64,
}

/// Two histories are equal when they hold the same samples in the same
/// ring, whichever run they came from.
impl<T: PartialEq> PartialEq for History<T> {
    fn eq(&self, other: &Self) -> bool {
        self.slots == other.slots
            && self.next == other.next
            && self.len == other.len
            && self.pushed == other.pushed
    }
}

impl<T: Copy + Default> History<T> {
    /// An empty history that keeps the last `capacity` samples.
    ///
    /// A capacity of zero is raised to one, so the latest sample is always
    /// kept.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: vec![T::default(); capacity.max(1)].into_boxed_slice(),
            next: 0,
            len: 0,
            pushed: 0,
            run: next_run(),
        }
    }
}

impl<T: Copy> Clone for History<T> {
    fn clone(&self) -> Self {
        Self {
            slots: self.slots.clone(),
            next: self.next,
            len: self.len,
            pushed: self.pushed,
            run: self.run,
        }
    }

    /// Copies `source` into this history's ring when the two are the same
    /// size, allocating nothing.
    fn clone_from(&mut self, source: &Self) {
        self.slots.clone_from(&source.slots);
        self.next = source.next;
        self.len = source.len;
        self.pushed = source.pushed;
        self.run = source.run;
    }
}

impl<T: Copy> History<T> {
    /// Appends a sample, dropping the oldest when the history is full.
    pub fn push(&mut self, sample: T) {
        self.slots[self.next] = sample;
        self.next = (self.next + 1) % self.slots.len();
        self.len = (self.len + 1).min(self.slots.len());
        self.pushed += 1;
    }

    /// Empties it, keeping its ring: nothing has been pushed since.
    pub fn clear(&mut self) {
        self.next = 0;
        self.len = 0;
        self.pushed = 0;
        self.run = next_run();
    }

    /// Makes this history equal to `source`, copying only the samples
    /// `source` was pushed since this was last a copy of it.
    ///
    /// This history must be a copy of `source` (made by [`Clone`] or by
    /// `catch_up`) that has not been pushed to since: the window's copy of
    /// the sampler's histories, say. Anything else (a history of another
    /// run, one `source` has dropped samples of since, or one of another
    /// capacity) is copied whole, as by [`Clone::clone_from`]. Either way
    /// nothing is allocated when the capacities are the same.
    pub fn catch_up(&mut self, source: &Self) {
        match self.behind(source) {
            Some(new) => {
                for index in source.len - new..source.len {
                    self.push(source.slots[source.slot_of(index)]);
                }
            }
            None => self.clone_from(source),
        }
    }

    /// Whether this is a copy of `source` that [`catch_up`] brings up to
    /// date by copying only the samples pushed since.
    ///
    /// [`catch_up`]: History::catch_up
    #[must_use]
    pub fn follows(&self, source: &Self) -> bool {
        self.behind(source).is_some()
    }

    /// How many samples behind `source` this copy is, when it is a copy
    /// of the same run and of the same capacity that `source` still holds
    /// every sample it lacks.
    fn behind(&self, source: &Self) -> Option<usize> {
        let new = usize::try_from(source.pushed.checked_sub(self.pushed)?).ok()?;
        (self.run == source.run && self.slots.len() == source.slots.len() && new <= source.len)
            .then_some(new)
    }

    /// How many samples were ever pushed, the dropped ones included: the
    /// oldest sample held is the `pushed - len`th.
    #[must_use]
    pub fn pushed(&self) -> u64 {
        self.pushed
    }

    /// How many samples it can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// How many samples it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing has been pushed yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The most recent sample.
    #[must_use]
    pub fn latest(&self) -> Option<T> {
        self.len.checked_sub(1).and_then(|last| self.get(last))
    }

    /// The `index`th sample held, counting from the oldest.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<T> {
        (index < self.len).then(|| self.slots[self.slot_of(index)])
    }

    /// The samples, oldest to newest.
    #[must_use]
    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            history: self,
            front: 0,
            back: self.len,
        }
    }

    /// The slot holding the `index`th sample from the oldest.
    fn slot_of(&self, index: usize) -> usize {
        let oldest = (self.next + self.slots.len() - self.len) % self.slots.len();
        (oldest + index) % self.slots.len()
    }
}

impl<'a, T: Copy> IntoIterator for &'a History<T> {
    type Item = T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// The samples of a [`History`], oldest to newest. Made by [`History::iter`].
#[derive(Debug, Clone)]
pub struct Iter<'a, T> {
    /// The history being read.
    history: &'a History<T>,
    /// The index, from the oldest, of the next sample from the front.
    front: usize,
    /// One past the index of the next sample from the back.
    back: usize,
}

impl<T: Copy> Iterator for Iter<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        let sample = self.history.slots[self.history.slot_of(self.front)];
        self.front += 1;
        Some(sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.back - self.front;
        (left, Some(left))
    }
}

impl<T: Copy> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<T> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        Some(self.history.slots[self.history.slot_of(self.back)])
    }
}

impl<T: Copy> ExactSizeIterator for Iter<'_, T> {}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
