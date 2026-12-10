//! Where a graph's samples go: series to SVG points and paths.
//!
//! A graph's `<svg>` has a `viewBox` one user unit wide per sample interval
//! and [`VIEW_HEIGHT`] high, stretched to its box with
//! `preserveAspectRatio="none"`. The newest sample is at the right edge and
//! older ones step left, so a history that is not yet full starts part way
//! across. A value of 0 is at the bottom and the scale's top at the top.
//!
//! Everything here writes into a [`fmt::Write`], so a reactive attribute
//! formats a series in one pass into the one string rinch makes of it (rinch
//! allocates that string on every update; it has no way to reuse one).

use std::fmt;

use crate::history::History;

/// The height of a graph's `viewBox`, in user units.
pub const VIEW_HEIGHT: f64 = 100.0;

/// The width of a graph's `viewBox` for histories of `capacity` samples: one
/// unit between neighbouring samples, and at least one.
#[must_use]
pub fn view_width(capacity: usize) -> f64 {
    index_to_f64(capacity.saturating_sub(1).max(1))
}

/// A graph's `viewBox` attribute for histories of `capacity` samples.
#[must_use]
pub fn view_box(capacity: usize) -> String {
    format!("0 0 {} {VIEW_HEIGHT}", view_width(capacity))
}

/// The x of the `index`th of `len` samples, from the oldest, in histories of
/// `capacity`: the newest is at the right edge.
#[must_use]
pub fn x_of(capacity: usize, len: usize, index: usize) -> f64 {
    let from_newest = len.saturating_sub(index + 1);
    view_width(capacity) - index_to_f64(from_newest)
}

/// The y of `value` on a scale whose top is `top`: 0 at the bottom
/// ([`VIEW_HEIGHT`]), `top` and above at 0. A value that is not finite is
/// drawn as 0.
#[must_use]
pub fn y_of(value: f64, top: f64) -> f64 {
    let fraction = if value.is_finite() && top > 0.0 {
        (value / top).clamp(0.0, 1.0)
    } else {
        0.0
    };
    VIEW_HEIGHT * (1.0 - fraction)
}

/// A sample count as a coordinate.
#[expect(
    clippy::cast_precision_loss,
    reason = "sample counts are a few thousand at most, far below 2^52"
)]
fn index_to_f64(index: usize) -> f64 {
    index as f64
}

/// Writes one point, `x,y `, with y to a hundredth of a unit.
fn write_point(out: &mut impl fmt::Write, x: f64, y: f64) -> fmt::Result {
    write!(out, "{x},{y:.2} ")
}

/// Writes a line series' `points`: one point per sample, oldest first.
///
/// # Errors
///
/// Only what `out` returns.
pub fn write_line_points(
    out: &mut impl fmt::Write,
    history: &History<f64>,
    top: f64,
) -> fmt::Result {
    let (capacity, len) = (history.capacity(), history.len());
    for (index, value) in history.iter().enumerate() {
        write_point(out, x_of(capacity, len, index), y_of(value, top))?;
    }
    Ok(())
}

/// A sample as stacked: not finite or below 0 counts as 0.
fn stackable(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// The bottom and top of series `which`'s band at the `index`th sample, when
/// `series` are stacked in order, the first at the bottom.
///
/// # Panics
///
/// If `which` is not a series index.
#[must_use]
pub fn stack_band(series: &[History<f64>], which: usize, index: usize) -> (f64, f64) {
    let at = |history: &History<f64>| stackable(history.get(index).unwrap_or(0.0));
    let bottom: f64 = series[..which].iter().map(at).sum();
    (bottom, bottom + at(&series[which]))
}

/// Writes the top edge of series `which`'s stacked band as `points`, oldest
/// first: the line drawn over the band.
///
/// # Errors
///
/// Only what `out` returns.
///
/// # Panics
///
/// If `which` is not a series index.
pub fn write_stacked_top_points(
    out: &mut impl fmt::Write,
    series: &[History<f64>],
    which: usize,
    top: f64,
) -> fmt::Result {
    let (capacity, len) = (series[which].capacity(), series[which].len());
    for index in 0..len {
        let (_, upper) = stack_band(series, which, index);
        write_point(out, x_of(capacity, len, index), y_of(upper, top))?;
    }
    Ok(())
}

/// Writes series `which`'s stacked band as a closed path `d`: along its top
/// edge oldest to newest, then back along its bottom edge.
///
/// # Errors
///
/// Only what `out` returns.
///
/// # Panics
///
/// If `which` is not a series index.
pub fn write_stacked_area_path(
    out: &mut impl fmt::Write,
    series: &[History<f64>],
    which: usize,
    top: f64,
) -> fmt::Result {
    let (capacity, len) = (series[which].capacity(), series[which].len());
    if len == 0 {
        return Ok(());
    }
    for index in 0..len {
        let (_, upper) = stack_band(series, which, index);
        out.write_char(if index == 0 { 'M' } else { 'L' })?;
        write_point(out, x_of(capacity, len, index), y_of(upper, top))?;
    }
    for index in (0..len).rev() {
        let (lower, _) = stack_band(series, which, index);
        out.write_char('L')?;
        write_point(out, x_of(capacity, len, index), y_of(lower, top))?;
    }
    out.write_char('Z')
}

/// The largest value of any series: what a line graph's automatic scale
/// must reach. Values that are not finite are skipped.
#[must_use]
pub fn line_peak(series: &[History<f64>]) -> f64 {
    series
        .iter()
        .flat_map(History::iter)
        .filter(|value| value.is_finite())
        .fold(0.0, f64::max)
}

/// The largest total of the stacked series at any sample: what a stacked
/// graph's automatic scale must reach.
#[must_use]
pub fn stacked_peak(series: &[History<f64>]) -> f64 {
    let len = series.first().map_or(0, History::len);
    (0..len)
        .map(|index| {
            series
                .iter()
                .map(|history| stackable(history.get(index).unwrap_or(0.0)))
                .sum::<f64>()
        })
        .fold(0.0, f64::max)
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
