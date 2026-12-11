//! [`plot`]: one graph box, its series drawn as inline SVG, its scale
//! marks at the left edge, and the readout of the sample under the pointer.

use std::fmt;

use rinch::prelude::*;

use super::biggest::BiggestBy;
use super::geometry::{
    VIEW_HEIGHT, stride, view_box, view_width, write_line_path, write_stacked_area_path,
    write_stacked_top_path, y_of,
};
use super::readout::readout;
use super::{Colour, Graphed, Stack, Unit};
use crate::store::Store;

/// How a graph draws its series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlotKind {
    /// Each series is a line of its own, the first with its area filled.
    #[default]
    Lines,
    /// Each series is a line of its own, nothing filled.
    BareLines,
    /// The series are bands stacked on each other, the first at the bottom,
    /// each with its top edge drawn.
    Stacked,
}

/// One series of a graph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlotSeries {
    /// Its name in the hover readout.
    pub label: &'static str,
    /// Its colour.
    pub colour: Colour,
    /// Whether it is drawn. A stacked series that is not drawn still lifts
    /// those above it: free RAM, under swap.
    pub drawn: bool,
}

impl PlotSeries {
    /// A drawn series.
    #[must_use]
    pub fn new(label: &'static str, colour: Colour) -> Self {
        Self {
            label,
            colour,
            drawn: true,
        }
    }

    /// A series that is stacked but not drawn.
    #[must_use]
    pub fn hidden(label: &'static str) -> Self {
        Self {
            label,
            colour: Colour::default(),
            drawn: false,
        }
    }
}

/// What a graph shows and how. The top of its scale comes separately, as a
/// memo, since it follows the samples.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlotSpec {
    /// The histories it draws.
    pub graphed: Graphed,
    /// Lines or stacked bands.
    pub kind: PlotKind,
    /// The series, in the order of the histories.
    pub series: Vec<PlotSeries>,
    /// How values are written.
    pub unit: Unit,
    /// The value at the bottom of the scale: 0 but for temperatures.
    pub floor: f64,
    /// The hover readout's total row's label; empty for none.
    pub total: String,
    /// Whether it is a Load or Memory graph, drawn taller.
    pub wide: bool,
    /// Whether it draws a dashed capacity line.
    pub capped: bool,
    /// The time between samples, in seconds, for the readout's "ago".
    pub interval: f64,
    /// Which apps the readout lists as the biggest at its sample; `None`
    /// for no list.
    pub biggest: Option<BiggestBy>,
}

/// The gridlines, in percent of the height from the top.
const GRIDLINES: [u8; 3] = [25, 50, 75];

/// A graph of `store`'s histories that `spec` names, on a scale from its
/// floor to `top`, with a dashed line at `capacity` when there is one.
#[component]
pub fn plot(
    spec: &PlotSpec,
    store: Signal<Store>,
    top: Memo<f64>,
    capacity: Memo<Option<f64>>,
) -> NodeHandle {
    let points = store.with(|store| spec.graphed.capacity(store));
    let width = view_width(points);
    let step = stride(points);
    let floor = spec.floor;
    let kind = spec.kind;
    let drawn: Vec<Shape> = spec
        .series
        .iter()
        .enumerate()
        .filter(|(_, series)| series.drawn)
        .map(|(which, series)| Shape {
            which,
            colour: series.colour,
        })
        .collect();
    let areas: Vec<Shape> = match kind {
        PlotKind::Lines => drawn.iter().copied().take(1).collect(),
        PlotKind::BareLines => Vec::new(),
        PlotKind::Stacked => drawn.clone(),
    };
    let capacity_lines: Vec<bool> = if spec.capped { vec![true] } else { Vec::new() };
    let graphed_areas = spec.graphed.clone();
    let graphed_edges = spec.graphed.clone();
    let hover: Signal<Option<f32>> = Signal::new(None);
    let class = if spec.wide {
        "rinchmon-graph rinchmon-wide-graph"
    } else {
        "rinchmon-graph"
    };
    let has_bottom = floor != 0.0;
    let unit = spec.unit;
    let readout_spec = spec.clone();

    rsx! {
        div {
            class: "rinchmon-plot",
            onmousemove: move || hover.set(Some(get_click_context().percent_x())),
            onmouseleave: move || hover.set(None),
            svg {
                class: {class},
                viewBox: {view_box(points)},
                preserveAspectRatio: "none",
                for percent in GRIDLINES {
                    line {
                        key: percent,
                        x1: "0", x2: {width.to_string()},
                        y1: {gridline_y(percent)}, y2: {gridline_y(percent)},
                        vector-effect: "non-scaling-stroke",
                        style: "stroke: var(--rinchmon-color-grid); stroke-width: 1",
                    }
                }
                for shape in areas.clone() {
                    path {
                        key: shape.which,
                        stroke: "none",
                        style: {shape.fill(kind)},
                        d: {
                            let graphed = graphed_areas.clone();
                            move || Area { store, graphed: graphed.clone(), which: shape.which, top, kind, step }
                        },
                    }
                }
                for shown in capacity_lines.clone() {
                    line {
                        key: shown,
                        x1: "0", x2: {width.to_string()},
                        y1: {move || CapacityY { capacity, floor, top }},
                        y2: {move || CapacityY { capacity, floor, top }},
                        vector-effect: "non-scaling-stroke",
                        stroke-dasharray: "4 3",
                        style: {move || CapacityStyle(capacity.get())},
                    }
                }
                for shape in drawn.clone() {
                    path {
                        key: shape.which,
                        fill: "none",
                        stroke-linejoin: "round",
                        stroke-linecap: "round",
                        vector-effect: "non-scaling-stroke",
                        style: {shape.stroke()},
                        d: {
                            let graphed = graphed_edges.clone();
                            move || Edge { store, graphed: graphed.clone(), which: shape.which, floor, top, kind, step }
                        },
                    }
                }
            }
            span { class: "rinchmon-plot-scale", "data-at": "top", {move || unit.mark(top.get())} }
            span {
                class: "rinchmon-plot-scale", "data-at": "middle",
                {move || unit.mark(floor + (top.get() - floor) / 2.0)}
            }
            if has_bottom {
                span { class: "rinchmon-plot-scale", "data-at": "bottom", {unit.mark(floor).to_string()} }
            }
            if hover.get().is_some() {
                {readout(__scope, &readout_spec, store, top, hover)}
            }
        }
    }
}

/// One drawn series, as its shapes need it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    /// The series' index.
    which: usize,
    /// Its colour.
    colour: Colour,
}

impl Shape {
    /// The style of its line.
    fn stroke(self) -> String {
        format!(
            "stroke: {}; stroke-width: var(--rinchmon-graph-line-width)",
            self.colour.css()
        )
    }

    /// The style of its area or band.
    fn fill(self, kind: PlotKind) -> String {
        let opacity = match kind {
            PlotKind::Stacked => "var(--rinchmon-graph-band-opacity)",
            PlotKind::Lines | PlotKind::BareLines => "var(--rinchmon-graph-area-opacity)",
        };
        format!("fill: {}; fill-opacity: {opacity}", self.colour.css())
    }
}

/// The y of a gridline `percent` of the way down from the top.
fn gridline_y(percent: u8) -> String {
    (f64::from(percent) / 100.0 * VIEW_HEIGHT).to_string()
}

/// A series' line as a path `d`, written when rinch reads the reactive
/// attribute, so the samples are tracked and formatted in one pass.
struct Edge {
    /// The histories.
    store: Signal<Store>,
    /// Which of them.
    graphed: Graphed,
    /// The series.
    which: usize,
    /// The scale's bottom.
    floor: f64,
    /// The scale's top.
    top: Memo<f64>,
    /// A line, or the top of a stacked band.
    kind: PlotKind,
    /// How many samples a point stands for.
    step: usize,
}

impl fmt::Display for Edge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let top = self.top.get();
        self.store.with(|store| {
            self.graphed.stack(store, |stack| {
                if self.which >= stack.series.len() {
                    return Ok(());
                }
                match self.kind {
                    PlotKind::Lines | PlotKind::BareLines => {
                        write_line_path(f, &stack.series[self.which], self.floor, top, self.step)
                    }
                    PlotKind::Stacked => {
                        write_stacked_top_path(f, stack, self.which, top, self.step)
                    }
                }
            })
        })
    }
}

/// A series' filled area (a line's) or band (a stack's) as a path `d`.
struct Area {
    /// The histories.
    store: Signal<Store>,
    /// Which of them.
    graphed: Graphed,
    /// The series.
    which: usize,
    /// The scale's top.
    top: Memo<f64>,
    /// Lines or a stack.
    kind: PlotKind,
    /// How many samples a point stands for.
    step: usize,
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let top = self.top.get();
        self.store.with(|store| {
            self.graphed.stack(store, |stack| match self.kind {
                PlotKind::Stacked if self.which < stack.series.len() => {
                    write_stacked_area_path(f, stack, self.which, top, self.step)
                }
                // A line's area is its band stacked alone.
                PlotKind::Lines if self.which < stack.series.len() => write_stacked_area_path(
                    f,
                    Stack::of(std::slice::from_ref(&stack.series[self.which])),
                    0,
                    top,
                    self.step,
                ),
                _ => Ok(()),
            })
        })
    }
}

/// The capacity line's y; off the top when there is none.
#[derive(Clone, Copy)]
struct CapacityY {
    /// Where the line goes.
    capacity: Memo<Option<f64>>,
    /// The scale's bottom.
    floor: f64,
    /// The scale's top.
    top: Memo<f64>,
}

impl fmt::Display for CapacityY {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let y = self.capacity.get().map_or(-VIEW_HEIGHT, |capacity| {
            y_of(capacity - self.floor, self.top.get() - self.floor)
        });
        write!(f, "{y:.2}")
    }
}

/// The capacity line's style: drawn only when there is a capacity.
struct CapacityStyle(Option<f64>);

impl fmt::Display for CapacityStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(_) => f.write_str("stroke: var(--rinchmon-color-capacity); stroke-width: 1"),
            None => f.write_str("stroke: none"),
        }
    }
}
