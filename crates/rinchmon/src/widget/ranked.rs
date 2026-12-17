//! What ranked bars show: a bar per device, sorted, the busiest on top.

use std::cmp::Ordering;

use crate::custom::{Readings, Sensor};

use super::Bound;
use super::options::{Order, RankedOptions};

/// Ranked bars' order and lengths, from the latest values of their
/// sensors. Allocates nothing: a bar's place is counted, not sorted into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RankedModel {
    /// Their options.
    pub options: RankedOptions,
}

impl RankedModel {
    /// The place, from 0 at the top, of the bar of the sensor at `index`
    /// ([`Sensor::index`](crate::custom::Sensor::index)) among those
    /// `bound` reads from `readings`: by value, highest or lowest first as
    /// the options say, those with no value last, and equal ones in the
    /// order they were wanted. `None` when it is not one of them.
    #[must_use]
    pub fn place(self, bound: &Bound, readings: &Readings, index: usize) -> Option<usize> {
        let value = readings.sensor(index)?.value();
        let mut place = 0;
        let mut found = false;
        for other in bound.sensors(readings) {
            if other.index() == index {
                found = true;
                continue;
            }
            let before = match self.compare(other.value(), value) {
                Ordering::Less => true,
                Ordering::Equal => other.index() < index,
                Ordering::Greater => false,
            };
            place += usize::from(before);
        }
        found.then_some(place)
    }

    /// Whether `a` comes before (`Less`) or after `b`: by the order, with
    /// a value that is not a number after every number.
    fn compare(self, a: f64, b: f64) -> Ordering {
        match (a.is_finite(), b.is_finite()) {
            (false, false) => Ordering::Equal,
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (true, true) => match self.options.order {
                Order::Highest => b.total_cmp(&a),
                Order::Lowest => a.total_cmp(&b),
            },
        }
    }

    /// Whether the bar at `place` is shown: every bar, or the top ones.
    #[must_use]
    pub fn shown(self, place: usize) -> bool {
        self.options
            .top
            .is_none_or(|top| place < usize::try_from(top).unwrap_or(usize::MAX))
    }

    /// The longest bar's value: the highest of them, so the highest fills
    /// its track. 0 when none has a value.
    #[must_use]
    pub fn longest(bound: &Bound, readings: &Readings) -> f64 {
        bound
            .sensors(readings)
            .map(Sensor::value)
            .filter(|value| value.is_finite())
            .fold(0.0, f64::max)
    }

    /// How much of its track a bar of `value` fills, 0 to 1, when the
    /// longest is `longest`.
    #[must_use]
    pub fn fill(value: f64, longest: f64) -> f64 {
        if value.is_finite() && longest > 0.0 {
            (value / longest).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}
