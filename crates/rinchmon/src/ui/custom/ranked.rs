//! Ranked bars: a bar per device, the highest (or lowest) first.

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use rinchmon_probe::names::Quantity;

use super::{Row, Rows, Slot, name, value};
use crate::custom::Sensor;
use crate::frame::Frame;
use crate::ui::Data;
use crate::widget::{Bound, RankedModel, caption, sensor_at};

/// Ranked bars of `quantity`, the quantity of all their sensors.
#[component]
pub(super) fn ranked(
    data: Data,
    model: RankedModel,
    bound: Rc<Bound>,
    rows: Memo<Rows>,
    quantity: Option<Quantity>,
) -> NodeHandle {
    let latest = data.latest;
    let title = quantity.map(caption).unwrap_or_default();
    rsx! {
        div { class: "rinchmon-ranked-widget",
            div { class: "rinchmon-widget-title", {title} }
            div { class: "rinchmon-ranked",
                for row in rows.get().list {
                    div { key: row.key.clone(), class: "rinchmon-slot", {bar(__scope, latest, model, &bound, &row)} }
                }
            }
        }
    }
}

/// One device's bar: its name, how much of the longest it is, and its
/// value, in its place among the others.
#[component]
fn bar(latest: Signal<Frame>, model: RankedModel, bound: &Rc<Bound>, row: &Row) -> NodeHandle {
    let slot = row.slot;
    let (placed, filled) = (Rc::clone(bound), Rc::clone(bound));
    let gone = row.gone_attribute();
    let track = row.gone().is_none().then(|| {
        rsx! {
            div { class: "rinchmon-rank-track",
                div { class: "rinchmon-rank-fill", style: {move || Fill { latest, bound: Rc::clone(&filled), slot }} }
            }
        }
    });
    rsx! {
        div { class: "rinchmon-rank", "data-gone": gone, style: {move || Place { latest, bound: Rc::clone(&placed), slot, model }},
            {name(__scope, row, "rinchmon-rank-name")}
            {track}
            {value(__scope, latest, row, "rinchmon-rank-value rinchmon-num")}
        }
    }
}

/// A bar's place, as a style: its order, and hidden past the top ones.
struct Place {
    latest: Signal<Frame>,
    bound: Rc<Bound>,
    slot: Slot,
    model: RankedModel,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.latest.with(|frame| {
            let readings = &frame.custom;
            let place = (readings.generation() == self.slot.generation)
                .then(|| self.model.place(&self.bound, readings, self.slot.index))
                .flatten();
            match place {
                Some(place) if self.model.shown(place) => write!(f, "order: {place}"),
                _ => f.write_str("display: none"),
            }
        })
    }
}

/// How much of its track a bar fills, as a style.
struct Fill {
    latest: Signal<Frame>,
    bound: Rc<Bound>,
    slot: Slot,
}

impl fmt::Display for Fill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.latest.with(|frame| {
            let readings = &frame.custom;
            let value = sensor_at(readings, self.slot.generation, self.slot.index)
                .map_or(f64::NAN, Sensor::value);
            let longest = RankedModel::longest(&self.bound, readings);
            write!(
                f,
                "width: {:.1}%",
                RankedModel::fill(value, longest) * 100.0
            )
        })
    }
}
