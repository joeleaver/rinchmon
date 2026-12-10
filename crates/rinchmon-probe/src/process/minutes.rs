//! A process's memory once a minute, enough for its change over ten
//! minutes, held in the process itself: a fixed ring, so a process costs
//! the same whatever its age, and the history goes when it does.

use std::time::{Duration, Instant};

/// How many values a ring holds: ten minutes' worth of change, from the
/// oldest to the newest.
const HELD: usize = 11;

/// How far apart its values are.
const MINUTE: Duration = Duration::from_secs(60);

/// A process's memory (RAM and swap) once a minute, the last [`HELD`].
#[derive(Debug, Clone, Default)]
pub(super) struct Minutes {
    /// The values, oldest first from `start`, wrapping.
    bytes: [u64; HELD],
    /// When each was taken, in seconds after `base`.
    taken: [u32; HELD],
    /// How many are held.
    len: u8,
    /// Where the oldest is.
    start: u8,
    /// When the first was taken; `None` until then.
    base: Option<Instant>,
    /// Whether the values are proportional memory rather than resident
    /// memory standing in until that is read: the two are not compared.
    proportional: bool,
}

/// How much a process's memory changed, and over how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryChange {
    /// Bytes gained, or lost when negative.
    pub bytes: i64,
    /// The time it spans: ten minutes or a little more, or less for a
    /// process first seen less than ten minutes ago, whose change is since
    /// then.
    pub over: Duration,
}

impl MemoryChange {
    /// The span a change is taken over once a process has been seen that
    /// long.
    pub const FULL: Duration = Duration::from_secs(600);

    /// Whether it spans the full ten minutes.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.over >= Self::FULL
    }
}

impl Minutes {
    /// Takes `bytes` at `at` if a minute has passed since the last value,
    /// or none was taken yet; the oldest goes when the ring is full. When
    /// `proportional` differs from the values held, they are forgotten and
    /// the ring starts again from this one.
    pub(super) fn sample(&mut self, at: Instant, bytes: u64, proportional: bool) {
        if self.len > 0 && self.proportional != proportional {
            self.clear();
        }
        self.proportional = proportional;
        let base = *self.base.get_or_insert(at);
        let seconds =
            u32::try_from(at.saturating_duration_since(base).as_secs()).unwrap_or(u32::MAX);
        if let Some(newest) = self.newest() {
            let since = seconds.saturating_sub(self.taken[newest]);
            if u64::from(since) < MINUTE.as_secs() {
                return;
            }
        }
        let len = usize::from(self.len);
        let at_slot = (usize::from(self.start) + len) % HELD;
        self.bytes[at_slot] = bytes;
        self.taken[at_slot] = seconds;
        if len < HELD {
            self.len += 1;
        } else {
            self.start = u8::try_from((usize::from(self.start) + 1) % HELD).unwrap_or(0);
        }
    }

    /// How much `now_bytes`, at `at`, differs from the oldest value held:
    /// `None` until one is, or when `proportional` is not what they are.
    pub(super) fn change(
        &self,
        at: Instant,
        now_bytes: u64,
        proportional: bool,
    ) -> Option<MemoryChange> {
        let base = self.base?;
        if self.len == 0 || self.proportional != proportional {
            return None;
        }
        let oldest = usize::from(self.start);
        let taken = base + Duration::from_secs(u64::from(self.taken[oldest]));
        let signed = |bytes: u64| i64::try_from(bytes).unwrap_or(i64::MAX);
        Some(MemoryChange {
            bytes: signed(now_bytes).saturating_sub(signed(self.bytes[oldest])),
            over: at.saturating_duration_since(taken),
        })
    }

    /// Forgets every value, for a new process.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn newest(&self) -> Option<usize> {
        let len = usize::from(self.len);
        (len > 0).then(|| (usize::from(self.start) + len - 1) % HELD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_a_minute_and_the_change_against_the_oldest() {
        let mut minutes = Minutes::default();
        let start = Instant::now();
        assert_eq!(minutes.change(start, 5, true), None);
        minutes.sample(start, 100, true);
        // Within the minute, nothing more is taken.
        minutes.sample(start + Duration::from_secs(30), 900, true);
        let change = minutes.change(start + Duration::from_secs(30), 160, true);
        assert_eq!(
            change,
            Some(MemoryChange {
                bytes: 60,
                over: Duration::from_secs(30),
            })
        );
        assert!(
            change.is_some_and(|change| !change.is_full()),
            "younger than ten minutes"
        );

        // A value each minute for 15 minutes, growing 10 a minute: the
        // change is over the last ten, against the value of ten minutes ago.
        for minute in 1..=15_u64 {
            minutes.sample(
                start + MINUTE * u32::try_from(minute).unwrap_or(0),
                100 + 10 * minute,
                true,
            );
        }
        let at = start + MINUTE * 15;
        let change = minutes.change(at, 250, true).expect("held");
        assert_eq!(change.bytes, 250 - 150, "against minute 5's value");
        assert_eq!(change.over, MemoryChange::FULL);
        assert!(change.is_full());
    }

    #[test]
    fn resident_and_proportional_values_are_not_compared() {
        let mut minutes = Minutes::default();
        let start = Instant::now();
        minutes.sample(start, 400, false);
        assert_eq!(minutes.change(start, 100, true), None);
        // The proportional figure is read: the ring starts again from it.
        minutes.sample(start + Duration::from_secs(5), 100, true);
        assert_eq!(
            minutes
                .change(start + MINUTE, 130, true)
                .map(|change| (change.bytes, change.over)),
            Some((30, Duration::from_secs(55)))
        );
    }

    #[test]
    fn a_cleared_ring_starts_again() {
        let mut minutes = Minutes::default();
        let start = Instant::now();
        minutes.sample(start, 100, true);
        minutes.clear();
        assert_eq!(minutes.change(start, 100, true), None);
        minutes.sample(start + MINUTE, 40, true);
        assert_eq!(
            minutes
                .change(start + MINUTE, 50, true)
                .map(|change| change.bytes),
            Some(10)
        );
    }
}
