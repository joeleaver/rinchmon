//! The readings a sampler keeps from one sample to the next, to take rates
//! against.

use std::time::{Duration, Instant};

/// The last reading of one counter set (all CPUs, the paging counters), and
/// when it was taken.
#[derive(Debug)]
pub(crate) struct Last<C> {
    last: Option<(Instant, C)>,
}

impl<C: Copy> Last<C> {
    /// Nothing read yet.
    pub(crate) fn new() -> Self {
        Self { last: None }
    }

    /// Keeps `now`, read at `at`, and gives `rate` of it against the reading
    /// before, when there was one.
    pub(crate) fn advance<R>(
        &mut self,
        now: C,
        at: Instant,
        rate: impl FnOnce(&C, &C, Duration) -> R,
    ) -> Option<R> {
        let rate = self
            .last
            .map(|(then, earlier)| rate(&now, &earlier, at.saturating_duration_since(then)));
        self.last = Some((at, now));
        rate
    }

    /// Forgets the last reading: the collector failed, so the next reading
    /// has nothing to be taken against.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }
}

/// The last reading of each item of a collector (each disk, interface or
/// core) by its key, and the rates of the newest reading against it.
///
/// Its buffers are reused, so advancing over the same number of items
/// allocates nothing.
#[derive(Debug)]
pub(crate) struct Previous<K, C, R> {
    /// When the readings in `items` were taken.
    at: Option<Instant>,
    /// Each item's key and counters at `at`.
    items: Vec<(K, C)>,
    /// The readings being taken, copied into `items` when done.
    next: Vec<(K, C)>,
    /// Each item's rate in the newest reading, in its order.
    rates: Vec<Option<R>>,
}

impl<K: Copy + PartialEq, C: Copy, R: Copy> Previous<K, C, R> {
    /// Nothing read yet.
    pub(crate) fn new() -> Self {
        Self {
            at: None,
            items: Vec::new(),
            next: Vec::new(),
            rates: Vec::new(),
        }
    }

    /// Takes the rates of `items`, read at `at`, against the readings
    /// before, and keeps them for the next. An item is paired with the
    /// earlier one of the same key; one without a key, or whose key was not
    /// read before, has no rate.
    pub(crate) fn advance<T>(
        &mut self,
        items: &[T],
        at: Instant,
        key: impl Fn(&T) -> Option<K>,
        counters: impl Fn(&T) -> C,
        rate: impl Fn(&C, &C, Duration) -> R,
    ) {
        let interval = self.at.map(|then| at.saturating_duration_since(then));
        self.rates.clear();
        self.next.clear();
        for (index, item) in items.iter().enumerate() {
            let now = counters(item);
            let Some(key) = key(item) else {
                self.rates.push(None);
                continue;
            };
            let earlier = interval.and_then(|interval| {
                self.earlier(index, key)
                    .map(|earlier| rate(&now, &earlier, interval))
            });
            self.rates.push(earlier);
            self.next.push((key, now));
        }
        // Copied rather than swapped, so both buffers keep their capacity
        // and the second sample allocates no more than later ones do.
        self.items.clear();
        self.items.extend_from_slice(&self.next);
        self.at = Some(at);
    }

    /// Forgets every reading: the collector failed, so the next reading has
    /// nothing to be taken against.
    pub(crate) fn forget(&mut self) {
        self.at = None;
        self.items.clear();
        self.rates.clear();
    }

    /// Each item's rate in the newest reading, in its order.
    pub(crate) fn rates(&self) -> &[Option<R>] {
        &self.rates
    }

    /// The earlier counters of `key`, looked for first where the item at
    /// `index` was last time, since collectors list their items in a steady
    /// order.
    fn earlier(&self, index: usize, key: K) -> Option<C> {
        match self.items.get(index) {
            Some(&(k, counters)) if k == key => Some(counters),
            _ => self
                .items
                .iter()
                .find(|&&(k, _)| k == key)
                .map(|&(_, counters)| counters),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The growth of a counter per second, as a rate to check.
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "a rate function takes its counters by reference, as `Last` and `Previous` pass them"
    )]
    fn growth(now: &u64, earlier: &u64, interval: Duration) -> f64 {
        crate::rate::per_second(*now, *earlier, interval)
    }

    fn advance(previous: &mut Previous<u32, u64, f64>, items: &[(Option<u32>, u64)], at: Instant) {
        previous.advance(items, at, |item| item.0, |item| item.1, growth);
    }

    #[test]
    fn the_first_reading_has_no_rate() {
        let mut last = Last::new();
        let start = Instant::now();
        assert_eq!(last.advance(10_u64, start, growth), None);
        let rate = last.advance(30, start + Duration::from_secs(2), growth);
        assert_eq!(rate, Some(10.0));
    }

    #[test]
    fn a_forgotten_reading_is_not_taken_against() {
        let mut last = Last::new();
        let start = Instant::now();
        last.advance(10_u64, start, growth);
        last.forget();
        assert_eq!(
            last.advance(30, start + Duration::from_secs(1), growth),
            None
        );
    }

    #[test]
    fn items_pair_by_key_whatever_their_order() {
        let mut previous = Previous::new();
        let start = Instant::now();
        advance(&mut previous, &[(Some(1), 100), (Some(2), 200)], start);
        assert_eq!(previous.rates(), [None, None]);

        let later = start + Duration::from_secs(1);
        advance(
            &mut previous,
            &[(Some(3), 5), (Some(2), 260), (Some(1), 110)],
            later,
        );
        assert_eq!(previous.rates(), [None, Some(60.0), Some(10.0)]);
    }

    #[test]
    fn an_item_without_a_key_has_no_rate() {
        let mut previous = Previous::new();
        let start = Instant::now();
        advance(&mut previous, &[(None, 100), (Some(2), 200)], start);
        advance(
            &mut previous,
            &[(None, 300), (Some(2), 300)],
            start + Duration::from_secs(2),
        );
        assert_eq!(previous.rates(), [None, Some(50.0)]);
    }

    #[test]
    fn an_item_gone_and_back_is_paired_with_nothing_older_than_the_last_reading() {
        let mut previous = Previous::new();
        let start = Instant::now();
        advance(&mut previous, &[(Some(1), 100)], start);
        advance(&mut previous, &[], start + Duration::from_secs(1));
        advance(
            &mut previous,
            &[(Some(1), 500)],
            start + Duration::from_secs(2),
        );
        assert_eq!(previous.rates(), [None]);
    }

    #[test]
    fn forgetting_drops_every_reading() {
        let mut previous = Previous::new();
        let start = Instant::now();
        advance(&mut previous, &[(Some(1), 100)], start);
        previous.forget();
        assert_eq!(previous.rates(), []);
        advance(
            &mut previous,
            &[(Some(1), 200)],
            start + Duration::from_secs(1),
        );
        assert_eq!(previous.rates(), [None]);
    }
}
