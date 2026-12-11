//! A fixed-capacity history of samples.
//!
//! A graph keeps the last few minutes of a statistic. [`History`] holds them
//! in a ring that is allocated once, when it is made, and never grows: once
//! it is full, each new sample overwrites the oldest.

/// The last `capacity` samples pushed, oldest first.
///
/// The buffer is allocated by [`History::new`] and never again: [`push`]
/// writes in place, and iterating borrows.
///
/// [`push`]: History::push
#[derive(Debug, PartialEq)]
pub struct History<T> {
    /// The ring's storage. Its length is the capacity.
    slots: Box<[T]>,
    /// The slot the next sample goes in.
    next: usize,
    /// How many slots hold a sample, up to the capacity.
    len: usize,
    /// How many samples were ever pushed.
    pushed: u64,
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
        }
    }

    /// Copies `source` into this history's ring when the two are the same
    /// size, allocating nothing.
    fn clone_from(&mut self, source: &Self) {
        self.slots.clone_from(&source.slots);
        self.next = source.next;
        self.len = source.len;
        self.pushed = source.pushed;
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
mod tests {
    use super::History;

    fn collect(history: &History<u32>) -> Vec<u32> {
        history.iter().collect()
    }

    #[test]
    fn an_empty_history_has_nothing() {
        let history = History::<u32>::new(3);
        assert!(history.is_empty());
        assert_eq!(history.len(), 0);
        assert_eq!(history.capacity(), 3);
        assert_eq!(history.latest(), None);
        assert_eq!(history.get(0), None);
        assert_eq!(collect(&history), Vec::<u32>::new());
    }

    #[test]
    fn it_keeps_samples_oldest_first_until_full() {
        let mut history = History::new(3);
        history.push(1);
        history.push(2);
        assert_eq!(collect(&history), [1, 2]);
        assert_eq!(history.latest(), Some(2));
        assert_eq!(history.get(0), Some(1));
        assert_eq!(history.get(2), None);
        history.push(3);
        assert_eq!(collect(&history), [1, 2, 3]);
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn a_full_history_wraps_and_drops_the_oldest() {
        let mut history = History::new(3);
        for sample in 1..=7 {
            history.push(sample);
        }
        assert_eq!(collect(&history), [5, 6, 7]);
        assert_eq!(history.len(), 3);
        assert_eq!(history.latest(), Some(7));
        assert_eq!(history.get(0), Some(5));
        assert_eq!(history.get(2), Some(7));
        assert_eq!(history.get(3), None);
        assert_eq!(history.iter().rev().collect::<Vec<_>>(), [7, 6, 5]);
    }

    #[test]
    fn iterating_from_both_ends_meets_in_the_middle() {
        let mut history = History::new(4);
        for sample in 1..=6 {
            history.push(sample);
        }
        let mut iter = history.iter();
        assert_eq!(iter.len(), 4);
        assert_eq!(iter.next(), Some(3));
        assert_eq!(iter.next_back(), Some(6));
        assert_eq!(iter.len(), 2);
        assert_eq!(iter.next(), Some(4));
        assert_eq!(iter.next_back(), Some(5));
        assert_eq!(iter.next(), None);
        assert_eq!(iter.next_back(), None);
    }

    #[test]
    fn it_never_grows() {
        let mut history = History::new(5);
        let storage = history.slots.as_ptr();
        for sample in 0..1000 {
            history.push(sample);
        }
        assert_eq!(history.capacity(), 5);
        assert_eq!(history.slots.len(), 5);
        assert!(std::ptr::eq(storage, history.slots.as_ptr()));
        assert_eq!(collect(&history), [995, 996, 997, 998, 999]);
    }

    #[test]
    fn a_zero_capacity_keeps_the_latest_sample() {
        let mut history = History::new(0);
        assert_eq!(history.capacity(), 1);
        history.push(1);
        history.push(2);
        assert_eq!(collect(&history), [2]);
    }
}
