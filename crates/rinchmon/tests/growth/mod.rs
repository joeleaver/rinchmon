//! The soaks' measure of growth: the floors of windows of rounds, and the
//! slope through them, robust to the heap's dips and teeth. Why it is this
//! shape, and how often it errs, is in `soak.rs`'s notes, from the runs
//! that set it. Each soak sets how many windows it measures, from its own
//! runs: `tree_soak.rs` measures more of them, as its floors scatter more.

/// Rounds in a window: longer than one tooth of the sawtooth, so each
/// window's floor is the heap the app keeps. Shorter windows give more of
/// them in the same rounds, but more often hold no whole tooth: at 40 or 60
/// rounds the floors are no more reliable than at 80.
pub(crate) const WINDOW: usize = 80;

/// The most the heap may grow, in bytes a round, as the floors' slope, in
/// both soaks: a guard against regressions, no longer a target (the
/// owner's decision of 2026-12-12, ending the optimisation pass).
///
/// The memory soak's limit was 192 for a while: rinch's `TestApp` kept
/// every frame request until a test took its actions, and the easing frames
/// the soaks play made a few each round (joeleaver/rinch#3375). Measured
/// 2026-12-14 in release builds, at rinch d8da56c: 231.6 bytes a round, and
/// −5.3 with the actions taken each round; with rinch's fix
/// (joeleaver/rinch#3432), 20.5.
///
/// Set between no leak and a leak of 200 bytes a round, the smallest the
/// soak must catch: over the memory soak's 20 windows the recorded runs give −40 to +72 bytes
/// a round with no leak, and 151 to 276 with that leak (`soak.rs`'s notes give
/// the failure rates). A leak at the limit, at the default one sample
/// a second, would be 11 MB a day.
pub(crate) const MAX_GROWTH: f64 = 128.0;

/// The floors' slope in bytes a round: the median of the slopes between
/// every two windows (Theil–Sen), so outlying floors cannot tilt it unless
/// they are over about 29% of the windows or crowd one end.
#[expect(
    clippy::cast_precision_loss,
    reason = "window numbers and heap sizes are far below f64's 2^53 exact range"
)]
pub(crate) fn slope(floors: &[usize]) -> f64 {
    let mut slopes = Vec::with_capacity(floors.len() * floors.len() / 2);
    for (first, low) in floors.iter().enumerate() {
        for (apart, high) in floors[first + 1..].iter().enumerate() {
            slopes.push((*high as f64 - *low as f64) / (apart + 1) as f64);
        }
    }
    slopes.sort_by(f64::total_cmp);
    let middle = slopes.len() / 2;
    let median = if slopes.len() % 2 == 0 {
        f64::midpoint(slopes[middle - 1], slopes[middle])
    } else {
        slopes[middle]
    };
    median / WINDOW as f64
}
