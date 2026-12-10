//! A graph of a few series over time, drawn as inline SVG.
//!
//! [`Graph`] builds its elements once: an `<svg>` with its gridlines and one
//! shape per series, a title, the scale's top, and each series' current
//! value. A new sample changes only reactive attributes and text — the
//! series' `d`, and the values written — never the elements, so
//! rinch restyles and repaints just those nodes.

mod geometry;
mod samples;
mod scale;

use std::fmt;

use rinch::prelude::*;
use rinchmon_probe::Unavailable;

use crate::history::History;

pub use geometry::{
    VIEW_HEIGHT, line_peak, stack_band, stacked_peak, view_box, view_width, write_line_path,
    write_stacked_area_path, write_stacked_top_path, x_of, y_of,
};
pub use samples::{Samples, WidthMismatch};
pub use scale::{Scale, Shown, Unit, nice_ceiling};

/// How a graph draws its series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphKind {
    /// Each series is a line of its own.
    #[default]
    Line,
    /// The series are bands stacked on each other, the first at the bottom,
    /// so the top edge is their total.
    StackedArea,
}

/// A colour of the theme's palette, which follows its light or dark scheme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(missing_docs, reason = "each variant is the palette colour it names")]
pub enum Palette {
    #[default]
    Blue,
    Cyan,
    Teal,
    Green,
    Lime,
    Yellow,
    Orange,
    Red,
    Pink,
    Grape,
    Violet,
    Indigo,
}

impl Palette {
    /// The theme's CSS variable for this colour, as a `var()` to put in an
    /// attribute or a style.
    #[must_use]
    pub fn css(self) -> &'static str {
        match self {
            Self::Blue => "var(--rinch-color-blue-6)",
            Self::Cyan => "var(--rinch-color-cyan-6)",
            Self::Teal => "var(--rinch-color-teal-6)",
            Self::Green => "var(--rinch-color-green-6)",
            Self::Lime => "var(--rinch-color-lime-6)",
            Self::Yellow => "var(--rinch-color-yellow-6)",
            Self::Orange => "var(--rinch-color-orange-6)",
            Self::Red => "var(--rinch-color-red-6)",
            Self::Pink => "var(--rinch-color-pink-6)",
            Self::Grape => "var(--rinch-color-grape-6)",
            Self::Violet => "var(--rinch-color-violet-6)",
            Self::Indigo => "var(--rinch-color-indigo-6)",
        }
    }
}

/// One series of a graph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesSpec {
    /// Its name in the legend.
    pub label: String,
    /// Its colour.
    pub colour: Palette,
}

/// What a graph shows and how. Its samples come separately, as a signal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphSpec {
    /// The heading above the graph.
    pub title: String,
    /// Lines or stacked bands.
    pub kind: GraphKind,
    /// What the top of the graph stands for.
    pub scale: Scale,
    /// How values are written.
    pub unit: Unit,
    /// The series, in the order of the samples' values. A stacked graph
    /// stacks the first at the bottom.
    pub series: Vec<SeriesSpec>,
}

/// Why each series of a graph has no value now, in the graph's series
/// order: `None` for a series that has one, or that simply is not reported.
/// A series past its end has nothing to say.
pub type Reasons = Vec<Option<Unavailable>>;

/// The gridlines, in percent of the height from the top.
const GRIDLINES: [u8; 3] = [25, 50, 75];

/// A graph of `samples`, drawn as `spec` says.
///
/// `samples` must hold one series per entry of `spec.series`; a series it
/// lacks is drawn empty. Its capacity is read once, for the `viewBox`: a
/// graph's samples keep the capacity they were made with. A series whose
/// value is missing shows a dash, and when `unavailable` says why, the dash
/// has the reason as its tooltip.
#[component]
pub fn Graph(
    #[doc = "What the graph shows and how."] spec: GraphSpec,
    #[doc = "The samples, one series per entry of `spec.series`."] samples: Signal<Samples>,
    #[doc = "Why each series has no value now, if it is unavailable."] unavailable: Signal<Reasons>,
) -> NodeHandle {
    let kind = spec.kind;
    let scale = spec.scale;
    let unit = spec.unit;
    let top = Memo::new(move || {
        samples.with(|samples| {
            let series = samples.series();
            let peak = match kind {
                GraphKind::Line => line_peak(series),
                GraphKind::StackedArea => stacked_peak(series),
            };
            scale.top(peak, unit)
        })
    });
    let capacity = samples.with(Samples::capacity);
    let width = view_width(capacity);
    let edges: Vec<SeriesItem> = spec
        .series
        .iter()
        .enumerate()
        .map(|(which, series)| SeriesItem {
            which,
            colour: series.colour,
        })
        .collect();
    let bands: Vec<SeriesItem> = match kind {
        GraphKind::Line => Vec::new(),
        GraphKind::StackedArea => edges.clone(),
    };

    let legend: Vec<NodeHandle> = spec
        .series
        .iter()
        .enumerate()
        .map(|(which, series)| {
            let swatch = format!(
                "display: inline-block; width: 10px; height: 10px; border-radius: 2px; \
                 margin-right: 6px; background: {}",
                series.colour.css()
            );
            rsx! {
                span { class: "rinchmon-graph-value", style: "margin-right: 14px; white-space: nowrap",
                    span { style: {swatch.clone()} }
                    {series.label.clone()} " "
                    span {
                        class: "rinchmon-graph-reading",
                        style: "font-weight: 600",
                        title: {move || Reason { unavailable, which }},
                        {move || Latest { samples, which, unit }}
                    }
                }
            }
        })
        .collect();

    // The shapes are `for` loops over lists fixed here, never changed: rsx
    // inserts a loop's elements straight into the `<svg>`, where an embedded
    // `Vec<NodeHandle>` would come wrapped in an HTML `<div>` that SVG paint
    // does not enter. The bands go under every line; only `d` is reactive.
    // The lines are paths, not polylines, so a missing sample can break one.
    rsx! {
        div {
            class: "rinchmon-graph",
            style: "display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; \
                    border: 1px solid var(--rinch-color-default-border); border-radius: 8px; \
                    background: var(--rinch-color-default)",
            div { style: "display: flex; justify-content: space-between; align-items: baseline",
                span { class: "rinchmon-graph-title", style: "font-weight: 600", {spec.title.clone()} }
                span {
                    class: "rinchmon-graph-top",
                    style: "font-size: var(--rinch-font-size-xs); color: var(--rinch-color-dimmed)",
                    {move || unit.show(top.get())}
                }
            }
            svg {
                viewBox: {view_box(capacity)},
                preserveAspectRatio: "none",
                style: "width: 100%; height: 120px",
                for percent in GRIDLINES {
                    line {
                        key: percent,
                        class: "rinchmon-gridline",
                        x1: "0", x2: {width.to_string()},
                        y1: {gridline_y(percent).to_string()}, y2: {gridline_y(percent).to_string()},
                        stroke: "var(--rinch-color-default-border)",
                        stroke-width: "1",
                        vector-effect: "non-scaling-stroke",
                    }
                }
                for band in bands.clone() {
                    path {
                        key: band.which,
                        class: "rinchmon-band",
                        fill: {band.colour.css()},
                        fill-opacity: "0.35",
                        stroke: "none",
                        d: {move || Band { samples, which: band.which, top }},
                    }
                }
                for edge in edges.clone() {
                    path {
                        key: edge.which,
                        class: "rinchmon-series",
                        fill: "none",
                        stroke: {edge.colour.css()},
                        stroke-width: "1.5",
                        stroke-linejoin: "round",
                        stroke-linecap: "round",
                        vector-effect: "non-scaling-stroke",
                        d: {move || Edge { samples, which: edge.which, top, kind }},
                    }
                }
            }
            div { style: "font-size: var(--rinch-font-size-sm)", {legend} }
        }
    }
}

/// One series of a graph, as its shapes need it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeriesItem {
    /// The series' index.
    which: usize,
    /// Its colour.
    colour: Palette,
}

/// The y of a gridline `percent` of the way down from the top.
fn gridline_y(percent: u8) -> f64 {
    f64::from(percent) / 100.0 * VIEW_HEIGHT
}

/// A series' line as a path `d`, written when rinch reads the reactive
/// attribute, so the samples are tracked and formatted in one pass.
#[derive(Clone, Copy)]
struct Edge {
    /// The graph's samples.
    samples: Signal<Samples>,
    /// The series.
    which: usize,
    /// The scale's top.
    top: Memo<f64>,
    /// A line, or the top of a stacked band.
    kind: GraphKind,
}

impl fmt::Display for Edge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let top = self.top.get();
        self.samples.with(|samples| {
            let series = samples.series();
            if self.which >= series.len() {
                return Ok(());
            }
            match self.kind {
                GraphKind::Line => write_line_path(f, &series[self.which], top),
                GraphKind::StackedArea => write_stacked_top_path(f, series, self.which, top),
            }
        })
    }
}

/// A series' stacked band as a path `d`.
#[derive(Clone, Copy)]
struct Band {
    /// The graph's samples.
    samples: Signal<Samples>,
    /// The series.
    which: usize,
    /// The scale's top.
    top: Memo<f64>,
}

impl fmt::Display for Band {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let top = self.top.get();
        self.samples.with(|samples| {
            let series = samples.series();
            if self.which >= series.len() {
                return Ok(());
            }
            write_stacked_area_path(f, series, self.which, top)
        })
    }
}

/// Why a series has no value now, for its tooltip; nothing when it has one
/// or no reason is known.
#[derive(Clone, Copy)]
struct Reason {
    /// Why each series of the graph has no value.
    unavailable: Signal<Reasons>,
    /// The series.
    which: usize,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = self
            .unavailable
            .with(|reasons| reasons.get(self.which).copied().flatten());
        match reason {
            Some(reason) => write!(f, "Not available: {reason}"),
            None => Ok(()),
        }
    }
}

/// A series' latest value in its unit, or a dash before the first sample.
#[derive(Clone, Copy)]
struct Latest {
    /// The graph's samples.
    samples: Signal<Samples>,
    /// The series.
    which: usize,
    /// The unit to write it in.
    unit: Unit,
}

impl fmt::Display for Latest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let latest = self
            .samples
            .with(|samples| samples.series().get(self.which).and_then(History::latest));
        match latest {
            Some(value) => self.unit.show(value).fmt(f),
            None => f.write_str("–"),
        }
    }
}
