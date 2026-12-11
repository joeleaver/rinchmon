//! The readout of the sample under the pointer: a vertical line, a dot
//! where it crosses each series, and a card with that moment's time and
//! values. It is HTML laid over the graph's `<svg>`, so moving the pointer
//! never repaints the series, and it exists only while the pointer is over
//! the graph.

use std::fmt;
use std::time::{Duration, SystemTime};

use rinch::prelude::*;

use super::Stack;
use super::biggest::biggest_then;
use super::geometry::{index_to_f64, view_width, x_of, y_of};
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
            store.with(|store| {
                let had = graphed.had(store);
                let latest = graphed.latest(store);
                graphed.with(store, |series| At::of(series, had, hover, latest))
            })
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
    // Whether the machine had series `which` at the sample under the
    // pointer.
    let shown = move |which: usize| at.get().is_none_or(|at| at.shown[which]);
    let total = spec.total.clone();
    let has_total = !total.is_empty();
    let biggest = spec.biggest;
    let index = Memo::new(move || at.get().map(|at| at.index));

    rsx! {
        div {
            class: "rinchmon-hover",
            // Nothing is held under the pointer (the history has not reached
            // that far back yet): no line, no card.
            style: {move || if at.get().is_some() { "" } else { "display: none" }},
            div {
                class: "rinchmon-hover-line",
                style: {move || LineStyle(at.get())},
            }
            for (which, series) in dots.clone() {
                div {
                    key: which,
                    class: "rinchmon-hover-dot",
                    style: {move || DotStyle { at: at.get(), which, kind, floor, top: top.get(), colour: series.colour.css() }},
                }
            }
            div {
                class: "rinchmon-hover-card",
                style: {move || CardSide(at.get())},
                div { class: "rinchmon-hover-time",
                    span { {move || Ago(at.get().map(|at| at.ago), interval)} }
                    span {
                        class: "rinchmon-hover-clock",
                        {move || Clock(at.get(), interval)}
                    }
                }
                for (which, series) in rows.clone() {
                    div {
                        key: which,
                        class: "rinchmon-hover-row",
                        style: {move || if shown(which) { "" } else { "display: none" }},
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
                if let Some(by) = biggest {
                    {biggest_then(__scope, by, store, index)}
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
    /// Its index in the histories, from the oldest held.
    index: usize,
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
    /// Whether the machine had each series then, so the readout lists it.
    shown: [bool; MOST_SERIES],
    /// When the newest sample was recorded.
    latest: Option<SystemTime>,
}

impl At {
    /// The sample `hover` of the way across a graph of `series`, which had
    /// the series whose bits are set in `had` at each sample, when it says.
    fn of(
        series: &[History<f64>],
        had: Option<&History<u8>>,
        hover: f64,
        latest: Option<SystemTime>,
    ) -> Option<Self> {
        let (index, len, ago) = sample_at(series, hover)?;
        let capacity = series[0].capacity();
        let mut at = Self {
            index,
            ago,
            x: x_of(capacity, len, index) / view_width(capacity) * 100.0,
            count: series.len().min(MOST_SERIES),
            values: [None; MOST_SERIES],
            bands: [None; MOST_SERIES],
            shown: [true; MOST_SERIES],
            latest,
        };
        if let Some(had) = had.and_then(|had| had.get(index)) {
            at.shown = std::array::from_fn(|which| had & (1 << which) != 0);
        }
        let stack = Stack::had(series, had);
        for (which, history) in series.iter().take(MOST_SERIES).enumerate() {
            at.values[which] = history.get(index).filter(|value| value.is_finite());
            at.bands[which] = stack.band(which, index);
        }
        Some(at)
    }

    /// The sum of the series the machine had there; `None` if any of
    /// those is a gap.
    fn total(self) -> Option<f64> {
        self.values[..self.count]
            .iter()
            .zip(self.shown)
            .filter(|(_, shown)| *shown)
            .map(|(value, _)| *value)
            .sum()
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

/// The readout line's style: at the sample's x.
struct LineStyle(Option<At>);

impl fmt::Display for LineStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "left: {:.2}%", self.0.map_or(0.0, |at| at.x))
    }
}

/// A dot's style: where series `which` crosses the readout's line.
struct DotStyle {
    /// The sample under the pointer.
    at: Option<At>,
    /// The series.
    which: usize,
    /// How the graph draws its series.
    kind: PlotKind,
    /// The scale's bottom.
    floor: f64,
    /// The scale's top.
    top: f64,
    /// The series' colour.
    colour: &'static str,
}

impl fmt::Display for DotStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let y = self
            .at
            .filter(|at| at.shown[self.which])
            .and_then(|at| match self.kind {
                PlotKind::Stacked => at
                    .bands
                    .get(self.which)
                    .copied()
                    .flatten()
                    .map(|(_, upper)| y_of(upper, self.top)),
                PlotKind::Lines | PlotKind::BareLines => at
                    .values
                    .get(self.which)
                    .copied()
                    .flatten()
                    .map(|value| y_of(value - self.floor, self.top - self.floor)),
            });
        match (self.at, y) {
            (Some(at), Some(y)) => write!(
                f,
                "left: {:.2}%; top: {y:.2}%; border-color: {}",
                at.x, self.colour
            ),
            _ => f.write_str("display: none"),
        }
    }
}

/// The card's side: right of the line in the graph's left half, left of it
/// in the right half, so it never runs off the graph.
struct CardSide(Option<At>);

impl fmt::Display for CardSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let x = self.0.map_or(0.0, |at| at.x);
        if x > 55.0 {
            write!(f, "right: calc({:.2}% + 10px)", 100.0 - x)
        } else {
            write!(f, "left: calc({x:.2}% + 10px)")
        }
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

/// The local time a sample was taken, `HH:MM:SS`, `interval` seconds
/// apart; nothing when it is not known.
struct Clock(Option<At>, f64);

impl fmt::Display for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(at) = self.0 else {
            return Ok(());
        };
        let Some(latest) = at.latest else {
            return Ok(());
        };
        let back = Duration::from_secs_f64(index_to_f64(at.ago) * self.1);
        let Some(when) = latest.checked_sub(back) else {
            return Ok(());
        };
        let Ok(when) = jiff::Timestamp::try_from(when) else {
            return Ok(());
        };
        let when = when
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .datetime();
        write!(
            f,
            "{:02}:{:02}:{:02}",
            when.hour(),
            when.minute(),
            when.second()
        )
    }
}

/// Writes to `out` everything the readout draws while the pointer is
/// `hover` of the way across `spec`'s graph of `store`, under a scale
/// topped at `top`: what its reactive
/// styles and text write, so a test can prove that following the pointer,
/// sample after sample, allocates nothing.
///
/// # Errors
///
/// What `out` returns.
pub fn write_readout(
    out: &mut impl fmt::Write,
    spec: &PlotSpec,
    store: &Store,
    hover: f64,
    top: f64,
) -> fmt::Result {
    let had = spec.graphed.had(store);
    let at = spec.graphed.with(store, |series| {
        At::of(series, had, hover, spec.graphed.latest(store))
    });
    write!(out, "{}{}", LineStyle(at), CardSide(at))?;
    write!(
        out,
        "{}{}",
        Ago(at.map(|at| at.ago), spec.interval),
        Clock(at, spec.interval)
    )?;
    for (which, series) in spec.series.iter().enumerate() {
        let dot = DotStyle {
            at,
            which,
            kind: spec.kind,
            floor: spec.floor,
            top,
            colour: series.colour.css(),
        };
        let value = Value(
            at.and_then(|at| at.values.get(which).copied().flatten()),
            spec.unit,
        );
        write!(out, "{dot}{value}")?;
    }
    write!(out, "{}", Value(at.and_then(At::total), spec.unit))
}

#[cfg(test)]
mod tests {
    use super::{Ago, At, sample_at};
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

    #[test]
    fn a_series_is_listed_where_the_machine_had_it_not_where_it_has_it_now() {
        let series = [held(4, 4), held(4, 4)];
        let mut had = History::new(4);
        for bits in [0b11, 0b11, 0b01, 0b01] {
            had.push(bits);
        }
        let oldest = At::of(&series, Some(&had), 0.0, None).unwrap();
        assert_eq!(oldest.shown[..2], [true, true]);
        let newest = At::of(&series, Some(&had), 1.0, None).unwrap();
        assert_eq!(newest.shown[..2], [true, false]);
        let always = At::of(&series, None, 1.0, None).unwrap();
        assert_eq!(always.shown[..2], [true, true]);
    }
}
