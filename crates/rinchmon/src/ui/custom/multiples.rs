//! Small multiples: a tile per device, each its name, its latest value and
//! a small line, on one scale shared by all or each on its own.

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use rinchmon_probe::names::Quantity;

use super::{Row, Rows, Slot, cap_note, name, value};
use crate::frame::Frame;
use crate::graph::{stride, view_box};
use crate::store::Store;
use crate::ui::Data;
use crate::widget::{Bound, MultiplesModel, MultiplesScale, caption};

/// The narrowest a tile is, in pixels, when the tiles fit the width.
const TILE_WIDTH: u32 = 120;

/// Small multiples of `quantity`, the quantity of all their sensors.
#[component]
pub(super) fn multiples(
    data: Data,
    model: MultiplesModel,
    bound: Rc<Bound>,
    rows: Memo<Rows>,
    quantity: Option<Quantity>,
) -> NodeHandle {
    let (latest, store) = (data.latest, data.store);
    let peaked = Rc::clone(&bound);
    let shared = Memo::new(move || {
        store.with(|store| {
            latest.with(|frame| model.top(store.custom.run(peaked.sensors(&frame.custom)), 0))
        })
    });
    let title = quantity.map(caption).unwrap_or_default();
    rsx! {
        div { class: "rinchmon-multiples-widget",
            div { class: "rinchmon-widget-title", {title} }
            div { class: "rinchmon-multiples", style: {model.columns(TILE_WIDTH)},
                for row in rows.get().list {
                    div { key: row.key.clone(), class: "rinchmon-slot", {tile(__scope, data, model, &bound, shared, &row)} }
                }
            }
            {cap_note(__scope, rows)}
        }
    }
}

/// One device's tile: its name, its latest value, and its line, or the
/// note that it is not present.
#[component]
fn tile(
    data: Data,
    model: MultiplesModel,
    bound: &Rc<Bound>,
    shared: Memo<f64>,
    row: &Row,
) -> NodeHandle {
    let (latest, store) = (data.latest, data.store);
    let points = store.with(|store| store.custom.capacity());
    let step = stride(points);
    let slot = row.slot;
    let bound = Rc::clone(bound);
    let gone = row.gone_attribute();
    let graph = row.gone().is_none().then(|| {
        rsx! {
            div { class: "rinchmon-plot",
                svg {
                    class: "rinchmon-graph rinchmon-tile-graph",
                    viewBox: {view_box(points)},
                    preserveAspectRatio: "none",
                    path {
                        fill: "none",
                        stroke-linejoin: "round",
                        vector-effect: "non-scaling-stroke",
                        style: "stroke: var(--rinchmon-color-io-read); stroke-width: var(--rinchmon-graph-line-width)",
                        d: {move || Tile { latest, store, bound: Rc::clone(&bound), slot, shared, step, model }},
                    }
                }
            }
        }
    });
    rsx! {
        div { class: "rinchmon-tile", "data-gone": gone,
            div { class: "rinchmon-tile-head",
                {name(__scope, row, "rinchmon-tile-name")}
                {value(__scope, latest, row, "rinchmon-tile-value rinchmon-num")}
            }
            {graph}
        }
    }
}

/// A tile's line, as a path `d`.
struct Tile {
    latest: Signal<Frame>,
    store: Signal<Store>,
    bound: Rc<Bound>,
    slot: Slot,
    shared: Memo<f64>,
    step: usize,
    model: MultiplesModel,
}

impl fmt::Display for Tile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shared = self.shared.get();
        self.store.with(|store| {
            self.latest.with(|frame| {
                if frame.custom.generation() != self.slot.generation {
                    return Ok(());
                }
                let run = store.custom.run(self.bound.sensors(&frame.custom));
                let top = match self.model.options.scale {
                    MultiplesScale::Shared => shared,
                    MultiplesScale::Own => self.model.top(run, self.slot.which),
                };
                self.model
                    .write_tile(f, run, self.slot.which, top, self.step)
            })
        })
    }
}
