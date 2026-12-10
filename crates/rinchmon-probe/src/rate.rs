//! Turning two readings of a counter into a rate.

use std::time::Duration;

/// How much a counter grew per second between two readings `interval` apart.
///
/// A counter that went backwards (a device removed and added again restarts
/// its counts) grew by nothing, and with no time between the readings the
/// rate is zero.
pub(crate) fn per_second(later: u64, earlier: u64, interval: Duration) -> f64 {
    let seconds = interval.as_secs_f64();
    if seconds == 0.0 {
        return 0.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a counter's growth over one interval is far below f64's 2^53 exact range"
    )]
    let delta = later.saturating_sub(earlier) as f64;
    delta / seconds
}

/// The share of `interval` that `busy_ms` milliseconds of it cover, from 0
/// to 1. The kernel's busy time can run slightly ahead of the wall clock the
/// caller measured, so the share is capped at 1.
pub(crate) fn share_of(busy_ms: u64, interval: Duration) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a share from 0 to 1 needs no more than f32's precision"
    )]
    let share = (per_second(busy_ms, 0, interval) / 1000.0).min(1.0) as f32;
    share
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_is_growth_over_time() {
        let rate = per_second(3_000, 1_000, Duration::from_millis(500));
        assert!((rate - 4_000.0).abs() < 1e-9);
    }

    #[test]
    fn a_counter_that_went_back_grew_by_nothing() {
        assert!(per_second(5, 10, Duration::from_secs(1)).abs() < f64::EPSILON);
    }

    #[test]
    fn no_time_is_no_rate() {
        assert!(per_second(10, 0, Duration::ZERO).abs() < f64::EPSILON);
        assert!(share_of(10, Duration::ZERO).abs() < f32::EPSILON);
    }

    #[test]
    fn a_share_is_capped_at_one() {
        assert!((share_of(250, Duration::from_millis(500)) - 0.5).abs() < 1e-6);
        assert!((share_of(1_010, Duration::from_secs(1)) - 1.0).abs() < f32::EPSILON);
    }
}
