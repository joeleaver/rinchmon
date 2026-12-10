//! The readout of the sample under the pointer: a vertical line, a dot
//! where it crosses each series, and a card with that moment's time and
//! values. It is HTML laid over the graph's `<svg>`, so moving the pointer
//! never repaints the series, and it exists only while the pointer is over
//! the graph.

use std::fmt;
use std::time::{Duration, SystemTime};

use rinch::prelude::*;

use super::geometry::{index_to_f64, stack_band, view_width, x_of, y_of};
use super::{PlotKind, PlotSeries, PlotSpec, Unit};
use crate::history::History;
use crate::store::Store;

/// The sample under the pointer, `hover` of the way across a graph of
/// `series`: its index from the oldest held, the histories' length, and
/// how many samples ago it was. `None` where nothing is held.
#[must_use]
pub(super) fn sample_at(series: &[History<f64>], hover: f64) -> Option<(usize, usize, usize)> {
    let history = series.first()?;
    let width = view_width(history.capacity());
    let from_newest = ((1.0 - hover.clamp(0.0, 1.0)) * width).round();
    let from_newest = sample_index(from_newest);
    let len = history.len();
    let index = len.checked_sub(1)?.checked_sub(from_newest)?;
    Some((index, len, from_newest))
}

/// A position along the graph, a whole number of samples from 0 to its
/// width, as an index.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the position is rounded and between 0 and the view width, a few thousand at most"
)]
fn sample_index(position: f64) -> usize {
    position as usize
}

/// The readout over a [`plot`](super::plot), while `hover` says where the
/// pointer is; hidden where the history holds nothing yet.
#[component]
pub(super) fn readout(
    spec: &PlotSpec,
    store: Signal<Store>,
    top: Memo<f64>,
    hover: Signal<Option<f32>>,
) -> NodeHandle {
    let at = {
        let graphed = spec.graphed.clone();
        Memo::new(move || {
            let hover = f64::from(hover.get().unwrap_or(0.0));
            store.with(|store| graphed.with(store, |series| At::of(series, hover, store.latest)))
        })
    };
    let floor = spec.floor;
    let kind = spec.kind;
    let unit = spec.unit;
    let interval = spec.interval;
    let rows: Vec<(usize, PlotSeries)> = spec
        .series
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, series)| series.drawn || !series.label.is_empty())
        .collect();
    let dots: Vec<(usize, PlotSeries)> = rows
        .iter()
        .filter(|(_, series)| series.drawn)
        .cloned()
        .collect();
    let total = spec.total.clone();
    let has_total = !total.is_empty();

    rsx! {
        div {
            class: "rinchmon-hover",
            // Nothing is held under the pointer (the history has not reached
            // that far back yet): no line, no card.
            style: {move || if at.get().is_some() { "" } else { "display: none" }},
            div {
                class: "rinchmon-hover-line",
                style: {move || format!("left: {:.2}%", at.get().map_or(0.0, |at| at.x))},
            }
            for (which, series) in dots.clone() {
                div {
                    key: which,
                    class: "rinchmon-hover-dot",
                    style: {move || dot_style(at.get(), which, kind, floor, top.get(), series.colour.css())},
                }
            }
            div {
                class: "rinchmon-hover-card",
                style: {move || card_side(at.get().map_or(0.0, |at| at.x))},
                div { class: "rinchmon-hover-time",
                    span { {move || Ago(at.get().map(|at| at.ago), interval)} }
                    span {
                        class: "rinchmon-hover-clock",
                        {move || clock(at.get(), interval)}
                    }
                }
                for (which, series) in rows.clone() {
                    div { key: which, class: "rinchmon-hover-row",
                        span { class: "rinchmon-swatch", style: {series.colour.background()} }
                        span { class: "rinchmon-hover-label", {series.label} }
                        span {
                            class: "rinchmon-hover-value",
                            {move || Value(at.get().and_then(|at| at.values.get(which).copied().flatten()), unit)}
                        }
                    }
                }
                if has_total {
                    div { class: "rinchmon-hover-row",
                        span { class: "rinchmon-swatch", "data-blank": "" }
                        span { class: "rinchmon-hover-label", {total.clone()} }
                        span {
                            class: "rinchmon-hover-value",
                            {move || Value(at.get().and_then(At::total), unit)}
                        }
                    }
                }
            }
        }
    }
}

/// The most series a graph has: memory's five.
const MOST_SERIES: usize = 5;

/// The sample under the pointer, as the readout writes it. Fixed-size, so
/// following the pointer allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
struct At {
    /// How many samples ago it was.
    ago: usize,
    /// Its x, in percent of the graph's width.
    x: f64,
    /// How many series there are.
    count: usize,
    /// Each series' value there; `None` for a gap.
    values: [Option<f64>; MOST_SERIES],
    /// Each series' stacked band there.
    bands: [Option<(f64, f64)>; MOST_SERIES],
    /// When the newest sample was recorded.
    latest: Option<SystemTime>,
}

impl At {
    /// The sample `hover` of the way across a graph of `series`.
    fn of(series: &[History<f64>], hover: f64, latest: Option<SystemTime>) -> Option<Self> {
        let (index, len, ago) = sample_at(series, hover)?;
        let capacity = series[0].capacity();
        let mut at = Self {
            ago,
            x: x_of(capacity, len, index) / view_width(capacity) * 100.0,
            count: series.len().min(MOST_SERIES),
            values: [None; MOST_SERIES],
            bands: [None; MOST_SERIES],
            latest,
        };
        for (which, history) in series.iter().take(MOST_SERIES).enumerate() {
            at.values[which] = history.get(index).filter(|value| value.is_finite());
            at.bands[which] = stack_band(series, which, index);
        }
        Some(at)
    }

    /// The sum of the series there; `None` if any is a gap.
    fn total(self) -> Option<f64> {
        self.values[..self.count].iter().copied().sum()
    }
}

/// A readout value in its unit, or a dash for a gap.
struct Value(Option<f64>, Unit);

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(value) => self.1.show(value).fmt(f),
            None => f.write_str("–"),
        }
    }
}

/// A dot's style: where series `which` crosses the readout's line.
fn dot_style(
    at: Option<At>,
    which: usize,
    kind: PlotKind,
    floor: f64,
    top: f64,
    colour: &str,
) -> String {
    let y = at.and_then(|at| match kind {
        PlotKind::Stacked => at
            .bands
            .get(which)
            .copied()
            .flatten()
            .map(|(_, upper)| y_of(upper, top)),
        PlotKind::Lines | PlotKind::BareLines => at
            .values
            .get(which)
            .copied()
            .flatten()
            .map(|value| y_of(value - floor, top - floor)),
    });
    match (at, y) {
        (Some(at), Some(y)) => format!("left: {:.2}%; top: {y:.2}%; border-color: {colour}", at.x),
        _ => "display: none".to_owned(),
    }
}

/// The card's side: right of the line in the graph's left half, left of it
/// in the right half, so it never runs off the graph.
fn card_side(x: f64) -> String {
    if x > 55.0 {
        format!("right: calc({:.2}% + 10px)", 100.0 - x)
    } else {
        format!("left: calc({x:.2}% + 10px)")
    }
}

/// How long ago a sample was, `samples` of `interval` seconds back.
struct Ago(Option<usize>, f64);

impl fmt::Display for Ago {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(samples) = self.0 else {
            return f.write_str("–");
        };
        let seconds = (index_to_f64(samples) * self.1).round();
        let seconds = Duration::try_from_secs_f64(seconds).map_or(0, |seconds| seconds.as_secs());
        if seconds == 0 {
            return f.write_str("now");
        }
        match (seconds / 60, seconds % 60) {
            (0, seconds) => write!(f, "{seconds} s ago"),
            (minutes, 0) => write!(f, "{minutes} min ago"),
            (minutes, seconds) => write!(f, "{minutes} min {seconds} s ago"),
        }
    }
}

/// The local time a sample was taken, `HH:MM:SS`; empty when it is not
/// known.
fn clock(at: Option<At>, interval: f64) -> String {
    let Some(at) = at else {
        return String::new();
    };
    let Some(latest) = at.latest else {
        return String::new();
    };
    let back = Duration::from_secs_f64(index_to_f64(at.ago) * interval);
    let Some(when) = latest.checked_sub(back) else {
        return String::new();
    };
    let Ok(when) = jiff::Timestamp::try_from(when) else {
        return String::new();
    };
    when.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%H:%M:%S")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{Ago, sample_at};
    use crate::history::History;

    fn held(capacity: usize, len: usize) -> History<f64> {
        let mut history = History::new(capacity);
        for value in 0..len {
            history.push(f64::from(u16::try_from(value).unwrap()));
        }
        history
    }

    #[test]
    fn the_right_edge_is_the_newest_sample() {
        let series = [held(11, 11)];
        assert_eq!(sample_at(&series, 1.0), Some((10, 11, 0)));
        assert_eq!(sample_at(&series, 0.0), Some((0, 11, 10)));
        assert_eq!(sample_at(&series, 0.52), Some((5, 11, 5)));
    }

    #[test]
    fn before_the_oldest_sample_there_is_none() {
        let series = [held(11, 3)];
        assert_eq!(sample_at(&series, 1.0), Some((2, 3, 0)));
        assert_eq!(sample_at(&series, 0.9), Some((1, 3, 1)));
        assert_eq!(sample_at(&series, 0.1), None);
        assert_eq!(sample_at(&[], 0.5), None);
    }

    #[test]
    fn ago_is_written_in_seconds_then_minutes() {
        assert_eq!(Ago(Some(0), 1.0).to_string(), "now");
        assert_eq!(Ago(Some(21), 1.0).to_string(), "21 s ago");
        assert_eq!(Ago(Some(3), 0.5).to_string(), "2 s ago");
        assert_eq!(Ago(Some(120), 1.0).to_string(), "2 min ago");
        assert_eq!(Ago(Some(75), 2.0).to_string(), "2 min 30 s ago");
    }
}
