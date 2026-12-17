//! A graph widget: its sensors' rings as lines, areas or stacked bands,
//! and a legend of their latest values.

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use super::{Row, Rows, Slot, cap_note, name, value};
use crate::frame::Frame;
use crate::graph::{VIEW_HEIGHT, stride, view_box, view_width};
use crate::store::Store;
use crate::ui::Data;
use crate::widget::{Bound, GraphModel, Style, colour, sensor_at, write_began};

/// The gridlines across a graph, in percent of its height.
const GRIDLINES: [u8; 3] = [25, 50, 75];

/// A graph widget.
#[component]
pub(super) fn graph(
    data: Data,
    model: GraphModel,
    bound: Rc<Bound>,
    rows: Memo<Rows>,
) -> NodeHandle {
    let (latest, store) = (data.latest, data.store);
    let points = store.with(|store| store.custom.capacity());
    let width = view_width(points);
    let step = stride(points);
    let scaled = Rc::clone(&bound);
    let scale = Memo::new(move || {
        store.with(|store| {
            latest.with(|frame| model.scale(store.custom.run(scaled.sensors(&frame.custom))))
        })
    });
    let filled = model.options.style != Style::Line;
    let opacity = match model.options.style {
        Style::Stacked => "var(--rinchmon-graph-band-opacity)",
        Style::Line | Style::Area => "var(--rinchmon-graph-area-opacity)",
    };
    let (fills, edges, marks) = (Rc::clone(&bound), Rc::clone(&bound), bound);
    rsx! {
        div { class: "rinchmon-graph-widget",
            div { class: "rinchmon-plot",
                svg {
                    class: "rinchmon-graph rinchmon-widget-graph",
                    "data-height": {model.options.height.id()},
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
                    for row in if_filled(filled, rows.get().list) {
                        path {
                            key: row.key.clone(),
                            stroke: "none",
                            style: {format!("fill: {}; fill-opacity: {opacity}", colour(row.slot.which).css())},
                            d: {
                                let bound = Rc::clone(&fills);
                                let slot = row.slot;
                                move || Shape { latest, store, bound: Rc::clone(&bound), slot, scale, step, fill: true, model }
                            },
                        }
                    }
                    for row in rows.get().list {
                        path {
                            key: row.key.clone(),
                            fill: "none",
                            stroke-linejoin: "round",
                            vector-effect: "non-scaling-stroke",
                            style: {format!("stroke: {}; stroke-width: var(--rinchmon-graph-line-width)", colour(row.slot.which).css())},
                            d: {
                                let bound = Rc::clone(&edges);
                                let slot = row.slot;
                                move || Shape { latest, store, bound: Rc::clone(&bound), slot, scale, step, fill: false, model }
                            },
                        }
                    }
                    for row in rows.get().list {
                        path {
                            key: row.key.clone(),
                            class: "rinchmon-began",
                            fill: "none",
                            vector-effect: "non-scaling-stroke",
                            stroke-dasharray: "3 3",
                            style: "stroke: var(--rinchmon-color-hover-line); stroke-width: 1",
                            d: {
                                let bound = Rc::clone(&marks);
                                let slot = row.slot;
                                move || Began { latest, store, bound: Rc::clone(&bound), slot }
                            },
                        }
                    }
                }
            }
            ul { class: "rinchmon-legend",
                for row in rows.get().list {
                    div { key: row.key.clone(), class: "rinchmon-slot", {legend_item(__scope, latest, &row)} }
                }
            }
            {cap_note(__scope, rows)}
        }
    }
}

/// A legend row: its colour, name and value.
#[component]
fn legend_item(latest: Signal<Frame>, row: &Row) -> NodeHandle {
    let (swatch, gone) = (colour(row.slot.which).background(), row.gone_attribute());
    rsx! {
        li { class: "rinchmon-legend-item", "data-gone": gone,
            span { class: "rinchmon-swatch", style: swatch }
            {name(__scope, row, "rinchmon-legend-label")}
            {value(__scope, latest, row, "rinchmon-legend-value rinchmon-num")}
        }
    }
}

/// `rows` when the graph fills its lines' areas, or none.
fn if_filled(filled: bool, rows: Vec<Row>) -> Vec<Row> {
    if filled { rows } else { Vec::new() }
}

/// A gridline's height in the graph's view.
fn gridline_y(percent: u8) -> String {
    (f64::from(percent) / 100.0 * VIEW_HEIGHT).to_string()
}

/// A row's line or fill, as a path `d`.
struct Shape {
    latest: Signal<Frame>,
    store: Signal<Store>,
    bound: Rc<Bound>,
    slot: Slot,
    scale: Memo<(f64, f64)>,
    step: usize,
    fill: bool,
    model: GraphModel,
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scale = self.scale.get();
        self.store.with(|store| {
            self.latest.with(|frame| {
                if frame.custom.generation() != self.slot.generation {
                    return Ok(());
                }
                let run = store.custom.run(self.bound.sensors(&frame.custom));
                let which = self.slot.which;
                if self.fill {
                    self.model.write_fill(f, run, which, scale.1, self.step)
                } else {
                    self.model.write_edge(f, run, which, scale, self.step)
                }
            })
        })
    }
}

/// Where a row's line began on a new device, as a path `d`.
struct Began {
    latest: Signal<Frame>,
    store: Signal<Store>,
    bound: Rc<Bound>,
    slot: Slot,
}

impl fmt::Display for Began {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.store.with(|store| {
            self.latest.with(|frame| {
                let Some(sensor) = sensor_at(&frame.custom, self.slot.generation, self.slot.index)
                else {
                    return Ok(());
                };
                let run = store.custom.run(self.bound.sensors(&frame.custom));
                match run.get(self.slot.which) {
                    Some(history) => write_began(f, sensor, history),
                    None => Ok(()),
                }
            })
        })
    }
}
