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
pub(crate) fn index_to_f64(index: usize) -> f64 {
    index as f64
}

/// The most points a graph draws of one series. A longer history is drawn
/// in buckets of several samples, a point each, so a graph costs the same
/// to draw however long its history is.
pub const MAX_POINTS: usize = 200;

/// How many samples each drawn point stands for in histories of `capacity`.
#[must_use]
pub fn stride(capacity: usize) -> usize {
    capacity.div_ceil(MAX_POINTS).max(1)
}

/// A history's samples in buckets of `stride`, counted from the first
/// sample ever pushed, so a bucket keeps its samples as the history moves on
/// and the drawing does not shimmer. The oldest bucket may have lost some
/// of its samples already, and the newest may not be full yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buckets {
    /// How many samples the history holds.
    len: usize,
    /// How many samples of the oldest bucket were dropped.
    dropped: usize,
    /// How many samples a full bucket holds.
    stride: usize,
}

impl Buckets {
    /// The buckets of `history`, `stride` samples each.
    #[must_use]
    pub fn of(history: &History<f64>, stride: usize) -> Self {
        let stride = stride.max(1);
        let first = history.pushed() - history.len() as u64;
        let dropped = usize::try_from(first % stride as u64).unwrap_or(0);
        Self {
            len: history.len(),
            dropped,
            stride,
        }
    }

    /// How many buckets there are.
    #[must_use]
    pub fn count(self) -> usize {
        (self.len + self.dropped).div_ceil(self.stride)
    }

    /// The indexes, from the oldest sample held, of bucket `which`'s samples.
    #[must_use]
    pub fn range(self, which: usize) -> std::ops::Range<usize> {
        let start = (which * self.stride).saturating_sub(self.dropped);
        let end = ((which + 1) * self.stride - self.dropped).min(self.len);
        start..end
    }
}

/// Writes one point, `x,y `, with y to a hundredth of a unit.
fn write_point(out: &mut impl fmt::Write, x: f64, y: f64) -> fmt::Result {
    write!(out, "{x},{y:.2} ")
}

/// Writes `points`, each an x and a y or a gap, as a path `d`: a subpath
/// per run of points it has, each starting with `M` and going on with `L`. A
/// run of one point is a zero-length segment, which a round line cap draws
/// as a dot.
fn write_runs(
    out: &mut impl fmt::Write,
    points: impl Iterator<Item = (f64, Option<f64>)>,
) -> fmt::Result {
    // The run so far: its last point, and whether it has more than one.
    let mut run: Option<((f64, f64), bool)> = None;
    for (x, y) in points {
        match y {
            Some(y) => {
                out.write_char(if run.is_some() { 'L' } else { 'M' })?;
                write_point(out, x, y)?;
                run = Some(((x, y), run.is_some()));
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

/// The mean of what `value_at` gives over `range`, skipping gaps; `None`
/// when it is all gaps.
fn mean_over(
    range: std::ops::Range<usize>,
    value_at: impl Fn(usize) -> Option<f64>,
) -> Option<f64> {
    let (sum, count) = range
        .filter_map(value_at)
        .fold((0.0, 0_u32), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / f64::from(count))
}

/// Each bucket's x, the x of its newest sample, and what `value_at` makes
/// of its samples.
fn bucket_points<'a>(
    capacity: usize,
    buckets: Buckets,
    value_at: impl Fn(std::ops::Range<usize>) -> Option<f64> + 'a,
) -> impl Iterator<Item = (f64, Option<f64>)> + 'a {
    (0..buckets.count()).filter_map(move |which| {
        let range = buckets.range(which);
        let last = range.end.checked_sub(1)?;
        Some((x_of(capacity, buckets.len, last), value_at(range)))
    })
}

/// Writes a line series as a path `d` on a scale from `floor` to `top`,
/// oldest sample first, broken where a sample is missing. Each point is the
/// highest sample of its bucket of `stride`, so a short spike still shows.
///
/// # Errors
///
/// Only what `out` returns.
pub fn write_line_path(
    out: &mut impl fmt::Write,
    history: &History<f64>,
    floor: f64,
    top: f64,
    stride: usize,
) -> fmt::Result {
    let buckets = Buckets::of(history, stride);
    write_runs(
        out,
        bucket_points(history.capacity(), buckets, |range| {
            range
                .filter_map(|index| history.get(index).and_then(present))
                .reduce(f64::max)
                .map(|value| y_of(value - floor, top - floor))
        }),
    )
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
/// Each point is the mean of its bucket of `stride`.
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
    stride: usize,
) -> fmt::Result {
    let buckets = Buckets::of(&series[which], stride);
    write_runs(
        out,
        bucket_points(series[which].capacity(), buckets, |range| {
            mean_over(range, |index| {
                stack_band(series, which, index).map(|(_, upper)| upper)
            })
            .map(|upper| y_of(upper, top))
        }),
    )
}

/// Writes series `which`'s stacked band as a path `d`: for each run of
/// buckets the band has, a closed subpath along its top edge oldest to
/// newest, then back along its bottom edge. Each bucket of `stride` is
/// drawn at its mean. A run of one point has no width, so it fills nothing;
/// the band's top edge draws it as a dot.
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
    stride: usize,
) -> fmt::Result {
    let capacity = series[which].capacity();
    let buckets = Buckets::of(&series[which], stride);
    let band = |bucket: usize| {
        let range = buckets.range(bucket);
        let last = range.end.checked_sub(1)?;
        let lower = mean_over(range.clone(), |i| stack_band(series, which, i).map(|b| b.0))?;
        let upper = mean_over(range, |i| stack_band(series, which, i).map(|b| b.1))?;
        Some((x_of(capacity, buckets.len, last), lower, upper))
    };
    let count = buckets.count();
    let mut start = 0;
    while start < count {
        // Along the top while the band lasts…
        let mut end = start;
        while end < count {
            let Some((x, _, upper)) = band(end) else {
                break;
            };
            out.write_char(if end == start { 'M' } else { 'L' })?;
            write_point(out, x, y_of(upper, top))?;
            end += 1;
        }
        if end > start {
            // …then back along the bottom.
            for (x, lower, _) in (start..end).rev().filter_map(band) {
                out.write_char('L')?;
                write_point(out, x, y_of(lower, top))?;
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

/// The height of a mirrored sparkline's `viewBox`: in above the midline,
/// out below.
pub const SPARK_HEIGHT: f64 = 40.0;

/// The largest of the last `last` samples of either history, on the square
/// root scale a mirrored sparkline draws: what its halves must reach. At
/// least 1, so a quiet line stays flat rather than filling the box.
#[must_use]
pub fn spark_peak(up: &History<f64>, down: &History<f64>, last: usize) -> f64 {
    tail(up, last)
        .chain(tail(down, last))
        .map(|value| value.max(0.0).sqrt())
        .fold(1.0, f64::max)
}

/// The present values among the last `last` samples of `history`.
fn tail(history: &History<f64>, last: usize) -> impl Iterator<Item = f64> + '_ {
    let skip = history.len().saturating_sub(last);
    (skip..history.len()).filter_map(move |index| history.get(index).and_then(present))
}

/// Writes one half of a mirrored sparkline as a closed path `d` over a
/// `viewBox` of `last - 1` by [`SPARK_HEIGHT`]: the last `last` samples of
/// `history`, newest at the right, above the midline when `above` and below
/// it otherwise, each at the square root of its value over `peak` (from
/// [`spark_peak`]). A gap is drawn at the midline.
///
/// # Errors
///
/// Only what `out` returns.
pub fn write_spark_half(
    out: &mut impl fmt::Write,
    history: &History<f64>,
    last: usize,
    above: bool,
    peak: f64,
) -> fmt::Result {
    let middle = SPARK_HEIGHT / 2.0;
    let reach = middle - 1.0;
    let shown = history.len().min(last);
    let skip = history.len() - shown;
    let first_x = index_to_f64(last - shown);
    write!(out, "M{first_x},{middle} ")?;
    for at in 0..shown {
        let value = history.get(skip + at).and_then(present).unwrap_or(0.0);
        let height = reach * value.max(0.0).sqrt() / peak.max(f64::MIN_POSITIVE);
        let y = if above {
            middle - height
        } else {
            middle + height
        };
        out.write_char('L')?;
        write_point(out, first_x + index_to_f64(at), y)?;
    }
    write!(out, "L{},{middle} Z", index_to_f64(last.saturating_sub(1)))
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
