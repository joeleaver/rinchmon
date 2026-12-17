//! The layout file's own cards ([`crate::card`]): a title over lines of
//! widgets, each widget drawn from its sensors' readings and rings.
//!
//! A widget's rows, one per sensor, are made again only when its sensors
//! are resolved again (the readings' version or generation), so a steady
//! sample copies nothing: each row then reads its sensor's value, and a
//! graph its ring, by the sensor's index ([`sensor_at`]).

mod graph;
mod multiples;
mod ranked;
mod text;

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use super::Data;
use crate::card::{BoundCard, BoundWidget};
use crate::custom::{OverCap, Sensor};
use crate::frame::Frame;
use crate::graph::Unit;
use crate::widget::{Bound, Described, Kind, Presence, Reading, ShowName, Unsupported};
use crate::widget::{describe, sensor_at, unit};

/// A placed custom card.
#[component]
pub(super) fn card(data: Data, card: &BoundCard) -> NodeHandle {
    let lines: Vec<NodeHandle> = card
        .lines
        .iter()
        .map(|line| {
            let widgets: Vec<NodeHandle> = line
                .iter()
                .map(|widget| self::widget(__scope, data, widget))
                .collect();
            rsx! { div { class: "rinchmon-custom-line", {widgets} } }
        })
        .collect();
    let (id, title) = (card.id.clone(), card.title.clone());
    rsx! {
        section { class: "rinchmon-panel", "data-area": "custom", "data-custom": id,
            header { class: "rinchmon-panel-head",
                h2 { class: "rinchmon-panel-title", {title} }
            }
            div { class: "rinchmon-panel-body rinchmon-custom-body", {lines} }
        }
    }
}

/// One widget of a card.
#[component]
fn widget(data: Data, widget: &BoundWidget) -> NodeHandle {
    let bound = Rc::new(widget.bound.clone());
    let quantities = widget
        .widget
        .sensors
        .iter()
        .map(crate::widget::Named::quantity);
    let first = widget
        .widget
        .sensors
        .first()
        .map(crate::widget::Named::quantity);
    let mixed = first.is_some_and(|first| quantities.clone().any(|other| other != first));
    let unit = first.map_or(Unit::Plain, unit);
    let inner = match &widget.widget.kind {
        Kind::Graph(options) => {
            let model = crate::widget::GraphModel {
                options: *options,
                unit,
            };
            let rows = rows(data, &bound, ShowName::Name, mixed);
            graph::graph(__scope, data, model, bound, rows)
        }
        Kind::Multiples(options) => {
            let model = crate::widget::MultiplesModel {
                options: *options,
                unit,
            };
            let rows = rows(data, &bound, ShowName::Name, false);
            multiples::multiples(__scope, data, model, bound, rows, first)
        }
        Kind::Ranked(options) => {
            let model = crate::widget::RankedModel { options: *options };
            let rows = rows(data, &bound, options.show, false);
            ranked::ranked(__scope, data, model, bound, rows, first)
        }
        Kind::Text => {
            let rows = rows(data, &bound, ShowName::Name, true);
            text::text(__scope, data, rows)
        }
        Kind::Unsupported(why) => {
            let why = match why {
                Unsupported::ByThisVersion => "Not supported by this version".to_owned(),
                Unsupported::Invalid(why) => format!("Can't be shown: {why}"),
            };
            rsx! { div { class: "rinchmon-unknown", {why} } }
        }
    };
    let kind = match widget.widget.kind {
        Kind::Graph(_) => "graph",
        Kind::Multiples(_) => "multiples",
        Kind::Ranked(_) => "ranked",
        Kind::Text => "text",
        Kind::Unsupported(_) => "unsupported",
    };
    rsx! { div { class: "rinchmon-widget", "data-widget": kind, {inner} } }
}

/// A widget's rows, one per sensor, as its sensors were last resolved.
#[derive(Debug, Clone, Default, PartialEq)]
struct Rows {
    /// The rows, in the order the sensors were wanted.
    list: Vec<Row>,
    /// What to say when some of its sensors are past the cap of graphed
    /// series: empty otherwise.
    note: String,
}

/// One of a widget's sensors.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    /// What tells it apart in the list: its sensor's index, and the
    /// version and generation the sensors were resolved at, so a row is
    /// made again whenever its sensor may be another.
    key: String,
    /// Where its sensor's readings are.
    slot: Slot,
    /// How it is named, and whether its device is there.
    described: Described,
}

/// Where a row's sensor's readings are: what its values and lines are
/// read by on each sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    /// Its sensor's index in the readings.
    index: usize,
    /// Its place among the widget's sensors, and so its ring's in the
    /// widget's run ([`Rings::run`](crate::custom::Rings::run)).
    which: usize,
    /// The generation its sensor was resolved at.
    generation: u64,
}

impl Row {
    /// The note shown in place of its values when its device is missing.
    fn gone(&self) -> Option<&str> {
        match &self.described.presence {
            Presence::Gone(note) => Some(note),
            Presence::Here | Presence::Unknown(_) => None,
        }
    }

    /// Whether its device is missing, as an attribute.
    fn gone_attribute(&self) -> &'static str {
        if self.gone().is_some() {
            "true"
        } else {
            "false"
        }
    }

    /// Why it has no value, for its dash's tooltip: empty when it may have
    /// one.
    fn why(&self) -> String {
        match &self.described.presence {
            Presence::Unknown(why) => why.clone(),
            Presence::Here | Presence::Gone(_) => String::new(),
        }
    }
}

/// The rows of `bound`'s sensors, named as `show` and `with_noun` say,
/// made again only when they are resolved again.
fn rows(data: Data, bound: &Rc<Bound>, show: ShowName, with_noun: bool) -> Memo<Rows> {
    let latest = data.latest;
    let resolved =
        Memo::new(move || latest.with(|frame| (frame.custom.version(), frame.custom.generation())));
    let bound = Rc::clone(bound);
    Memo::new(move || {
        let (version, generation) = resolved.get();
        untracked(|| {
            latest.with(|frame| made(frame, &bound, show, with_noun, (version, generation)))
        })
    })
}

/// The rows of `bound`'s sensors in `frame`, resolved at `at`, its
/// version and generation.
fn made(frame: &Frame, bound: &Bound, show: ShowName, with_noun: bool, at: (u64, u64)) -> Rows {
    let (version, generation) = at;
    let readings = &frame.custom;
    let list = bound
        .sensors(readings)
        .enumerate()
        .map(|(which, sensor)| Row {
            key: format!("{version}.{generation}.{}", sensor.index()),
            slot: Slot {
                index: sensor.index(),
                which,
                generation,
            },
            described: describe(sensor, show, with_noun),
        })
        .collect();
    let past_cap = bound.sensors(readings).any(Sensor::past_cap);
    let note = readings
        .over_cap()
        .filter(|_| past_cap)
        .map(|over: OverCap| over.to_string())
        .unwrap_or_default();
    Rows { list, note }
}

/// A row's latest value, or a dash.
#[derive(Clone, Copy)]
struct Value {
    latest: Signal<Frame>,
    slot: Slot,
}

impl Value {
    /// The value of `row`'s sensor in the latest sample.
    fn of(latest: Signal<Frame>, row: &Row) -> Self {
        Self {
            latest,
            slot: row.slot,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.latest.with(|frame| {
            match sensor_at(&frame.custom, self.slot.generation, self.slot.index) {
                Some(sensor) => Reading::of(sensor).fmt(f),
                None => f.write_str("–"),
            }
        })
    }
}

/// The note under a widget when some of its series are past the cap.
#[component]
fn cap_note(rows: Memo<Rows>) -> NodeHandle {
    rsx! {
        p {
            class: "rinchmon-widget-note",
            style: {move || if rows.get().note.is_empty() { "display: none" } else { "" }},
            {move || rows.get().note}
        }
    }
}

/// A row's name, with its device's model as its tooltip.
#[component]
fn name(row: &Row, class: &'static str) -> NodeHandle {
    let (model, name) = (row.described.model.clone(), row.described.name.clone());
    rsx! { span { class: class, title: model, {name} } }
}

/// A row's latest value, with why it has none as its tooltip; or, when
/// its device is missing, the note that says so.
#[component]
fn value(latest: Signal<Frame>, row: &Row, class: &'static str) -> NodeHandle {
    if let Some(note) = row.gone() {
        let note = note.to_owned();
        return rsx! { span { class: "rinchmon-gone", {note} } };
    }
    let (value, why) = (Value::of(latest, row), row.why());
    rsx! { span { class: class, title: why, {move || value} } }
}
