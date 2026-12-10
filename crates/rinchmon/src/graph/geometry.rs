//! Where a graph's samples go: series to SVG paths.
//!
//! A graph's `<svg>` has a `viewBox` one user unit wide per sample interval
//! and [`VIEW_HEIGHT`] high, stretched to its box with
//! `preserveAspectRatio="none"`. The newest sample is at the right edge and
//! older ones step left, so a history that is not yet full starts part way
//! across. A value of 0 is at the bottom and the scale's top at the top.
//!
//! A sample that is not finite is missing (its reading failed, or the thing
//! it measures went away), and is drawn as a gap: a line or a band breaks
//! there rather than dropping to 0, which would look like an idle machine. So
//! a series is a path of one subpath per run of samples it has.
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
/// ([`VIEW_HEIGHT`]), `top` and above at 0. Callers leave a value that is not
/// finite out as a gap; given one, this is the bottom.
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

/// Writes the `len` samples `value_at` gives as a path `d`: a subpath per run
/// of samples it has, each starting with `M` and going on with `L`. A run of
/// one sample is a zero-length segment, which a round line cap draws as a
/// dot.
fn write_runs(
    out: &mut impl fmt::Write,
    capacity: usize,
    len: usize,
    top: f64,
    value_at: impl Fn(usize) -> Option<f64>,
) -> fmt::Result {
    // The run so far: its last point, and whether it has more than one.
    let mut run: Option<((f64, f64), bool)> = None;
    for index in 0..len {
        match value_at(index) {
            Some(value) => {
                let point = (x_of(capacity, len, index), y_of(value, top));
                out.write_char(if run.is_some() { 'L' } else { 'M' })?;
                write_point(out, point.0, point.1)?;
                run = Some((point, run.is_some()));
            }
            None => close_run(out, run.take())?,
        }
    }
    close_run(out, run)
}

/// Ends a run: a lone point gets its zero-length segment.
fn close_run(out: &mut impl fmt::Write, run: Option<((f64, f64), bool)>) -> fmt::Result {
    match run {
        Some(((x, y), false)) => {
            out.write_char('L')?;
            write_point(out, x, y)
        }
        _ => Ok(()),
    }
}

/// A sample as drawn: `None`, a gap, if it is not finite.
fn present(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// Writes a line series as a path `d`, oldest sample first, broken where a
/// sample is missing.
///
/// # Errors
///
/// Only what `out` returns.
pub fn write_line_path(out: &mut impl fmt::Write, history: &History<f64>, top: f64) -> fmt::Result {
    write_runs(out, history.capacity(), history.len(), top, |index| {
        history.get(index).and_then(present)
    })
}

/// The bottom and top of series `which`'s band at the `index`th sample, when
/// `series` are stacked in order, the first at the bottom. A value below 0
/// counts as 0.
///
/// `None`, a gap, when this series or one under it has no sample there:
/// without it, where this band sits is not known.
///
/// # Panics
///
/// If `which` is not a series index.
#[must_use]
pub fn stack_band(series: &[History<f64>], which: usize, index: usize) -> Option<(f64, f64)> {
    let mut bottom = 0.0;
    for history in &series[..which] {
        bottom += history.get(index).and_then(present)?.max(0.0);
    }
    let height = series[which].get(index).and_then(present)?.max(0.0);
    Some((bottom, bottom + height))
}

/// Writes the top edge of series `which`'s stacked band as a path `d`,
/// oldest first: the line drawn over the band, broken where the band is.
///
/// # Errors
///
/// Only what `out` returns.
///
/// # Panics
///
/// If `which` is not a series index.
pub fn write_stacked_top_path(
    out: &mut impl fmt::Write,
    series: &[History<f64>],
    which: usize,
    top: f64,
) -> fmt::Result {
    let (capacity, len) = (series[which].capacity(), series[which].len());
    write_runs(out, capacity, len, top, |index| {
        stack_band(series, which, index).map(|(_, upper)| upper)
    })
}

/// Writes series `which`'s stacked band as a path `d`: for each run of
/// samples the band has, a closed subpath along its top edge oldest to
/// newest, then back along its bottom edge. A run of one sample has no
/// width, so it fills nothing; the band's top edge draws it as a dot.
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
    let band = |index| stack_band(series, which, index);
    let mut start = 0;
    while start < len {
        // Along the top while the band lasts…
        let mut end = start;
        while end < len {
            let Some((_, upper)) = band(end) else { break };
            out.write_char(if end == start { 'M' } else { 'L' })?;
            write_point(out, x_of(capacity, len, end), y_of(upper, top))?;
            end += 1;
        }
        if end > start {
            // …then back along the bottom.
            for (index, (lower, _)) in (start..end).rev().filter_map(|i| band(i).map(|b| (i, b))) {
                out.write_char('L')?;
                write_point(out, x_of(capacity, len, index), y_of(lower, top))?;
            }
            out.write_char('Z')?;
        }
        start = end + 1;
    }
    Ok(())
}

/// The largest value of any series: what a line graph's automatic scale
/// must reach. Missing samples are skipped.
#[must_use]
pub fn line_peak(series: &[History<f64>]) -> f64 {
    series
        .iter()
        .flat_map(History::iter)
        .filter_map(present)
        .fold(0.0, f64::max)
}

/// The highest top of any stacked band at any sample: what a stacked graph's
/// automatic scale must reach. Bands that are gaps are skipped.
#[must_use]
pub fn stacked_peak(series: &[History<f64>]) -> f64 {
    let len = series.first().map_or(0, History::len);
    (0..len)
        .map(|index| {
            // The stack's height up to the first band that is a gap.
            series
                .iter()
                .map_while(|history| history.get(index).and_then(present))
                .map(|value| value.max(0.0))
                .sum::<f64>()
        })
        .fold(0.0, f64::max)
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
