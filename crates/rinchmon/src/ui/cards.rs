//! The small cards: Pressure, Network and Disks, and what every card
//! shares: a legend and a list of the items a card covers.

use std::fmt;

use rinch::prelude::*;
use rinchmon_probe::Unavailable;

use super::Data;
use super::text::{LinkSpeed, Room, Why};
use crate::frame::{Frame, Head, Items, Reading};
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Scale, Unit, line_peak, plot};
use crate::store::Store;

/// One entry of a legend: a swatch, a name, and the latest value.
#[derive(Debug, Clone, Copy)]
pub(super) struct Legend {
    /// Its name.
    label: &'static str,
    /// Its colour.
    colour: Colour,
    /// Its latest value, or why there is none.
    value: Memo<Reading>,
    /// How the value is written.
    unit: Unit,
    /// Whether it is listed; `None` for always.
    shown: Option<Memo<bool>>,
    /// What it counts, as its name's tooltip, when the name alone does not
    /// say.
    note: Option<&'static str>,
    /// The room its value keeps, when its unit has no widest form to give
    /// it (a plain number); `None` for its unit's.
    room: Option<Memo<Room>>,
}

impl Legend {
    /// An entry of a plain number.
    pub(super) fn new(label: &'static str, colour: Colour, value: Memo<Reading>) -> Self {
        Self::of(label, colour, value, Unit::Plain)
    }

    /// An entry of a value in `unit`.
    pub(super) fn of(
        label: &'static str,
        colour: Colour,
        value: Memo<Reading>,
        unit: Unit,
    ) -> Self {
        Self {
            label,
            colour,
            value,
            unit,
            shown: None,
            note: None,
            room: None,
        }
    }

    /// The entry, its value keeping `room`: for a plain number, whose
    /// widest form only its card knows.
    pub(super) fn room(self, room: Memo<Room>) -> Self {
        Self {
            room: Some(room),
            ..self
        }
    }

    /// The entry, listed only while `shown` is true: for a part the
    /// machine may not have.
    pub(super) fn shown_while(self, shown: Memo<bool>) -> Self {
        Self {
            shown: Some(shown),
            ..self
        }
    }

    /// The entry, its name explained by `note` as a tooltip.
    pub(super) fn noted(self, note: &'static str) -> Self {
        Self {
            note: Some(note),
            ..self
        }
    }
}

/// A value in its unit, or a dash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Value(pub Option<f64>, pub Unit);

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(value) if value.is_finite() => self.1.show(value).fmt(f),
            _ => f.write_str("–"),
        }
    }
}

/// A legend of `rows`.
#[component]
pub(super) fn legend(rows: Vec<Legend>) -> NodeHandle {
    let items: Vec<NodeHandle> = rows
        .into_iter()
        .map(|row| {
            let shown = row.shown;
            let (room, unit) = (row.room, row.unit);
            rsx! {
                li {
                    class: "rinchmon-legend-item",
                    style: {move || if shown.is_none_or(|shown| shown.get()) { "" } else { "display: none" }},
                    span { class: "rinchmon-swatch", style: {row.colour.background()} }
                    span { class: "rinchmon-legend-label", title: {row.note.unwrap_or("")}, {row.label} }
                    span {
                        class: "rinchmon-legend-value rinchmon-num",
                        style: {move || room.map_or_else(|| Room::unit(unit), |room| room.get())},
                        title: {move || Why(row.value.get().err().flatten())},
                        {move || Value(row.value.get().ok(), row.unit)}
                    }
                }
            }
        })
        .collect();
    rsx! { ul { class: "rinchmon-legend", {items} } }
}

/// A card's head: its title and a dimmed note.
#[component]
pub(super) fn head(title: &'static str, note: Option<NodeHandle>) -> NodeHandle {
    rsx! {
        header { class: "rinchmon-panel-head",
            h2 { class: "rinchmon-panel-title", {title} }
            span { class: "rinchmon-panel-sub", {note} }
        }
    }
}

/// The heads of an item list, followed only when the list changes (its
/// generation), so a steady sample copies nothing.
pub(super) fn heads<T: 'static>(
    latest: Signal<Frame>,
    list: fn(&Frame) -> &Items<T>,
) -> Memo<Vec<Head>> {
    let generation = Memo::new(move || latest.with(|frame| list(frame).generation));
    Memo::new(move || {
        generation.get();
        untracked(|| {
            latest.with(|frame| {
                list(frame)
                    .list
                    .iter()
                    .map(|item| item.head.clone())
                    .collect()
            })
        })
    })
}

/// The top of a graph of lines in `unit`, from the peak of what
/// `graphed` draws, and never below `least`.
pub(super) fn auto_top(
    store: Signal<Store>,
    graphed: Graphed,
    unit: Unit,
    least: f64,
) -> Memo<f64> {
    Memo::new(move || {
        let peak = store.with(|store| graphed.with(store, line_peak));
        Scale::Auto.top(peak.max(least), unit)
    })
}

/// An item's name and what is known of it: `name · state`, or, for an
/// item of unknown type, `name · –` with the reason as its tooltip.
#[component]
fn item(head: &Head, state: Memo<Option<f64>>, unit: Unit) -> NodeHandle {
    let unknown: Option<Unavailable> = head.unknown;
    let title = Why(unknown).to_string();
    rsx! {
        span { title: {title.clone()}, "data-unknown": {if unknown.is_some() { "yes" } else { "no" }},
            {head.key.clone()} " · "
            span { class: "rinchmon-num", style: {Room::unit(unit).to_string()},
                {move || if unknown.is_some() { Value(None, unit) } else { Value(state.get(), unit) }}
            }
        }
    }
}

/// A dash with the reason as its tooltip while a card's items could not
/// be listed; nothing while they could.
#[component]
pub(super) fn listed(latest: Signal<Frame>, why: fn(&Frame) -> Option<Unavailable>) -> NodeHandle {
    let why = Memo::new(move || latest.with(why));
    rsx! {
        span {
            class: "rinchmon-unknown",
            style: {move || if why.get().is_some() { "" } else { "display: none" }},
            title: {move || Why(why.get())},
            "–"
        }
    }
}

/// An interface, its traffic in and out together, and its link speed when
/// its driver reports one.
#[component]
fn interface_item(latest: Signal<Frame>, head: &Head) -> NodeHandle {
    let traffic = {
        let key = head.key.clone();
        Memo::new(move || {
            latest.with(|frame| {
                let rates = frame.interfaces.find(&key)?.values.rates;
                rates.map(|(received, sent)| received + sent)
            })
        })
    };
    let speed = {
        let key = head.key.clone();
        Memo::new(move || latest.with(|frame| frame.interfaces.find(&key)?.values.speed))
    };
    rsx! {
        div {
            title: {move || Why(speed.get().and_then(Result::err))},
            {item(__scope, head, traffic, Unit::BytesPerSecond)}
            span { class: "rinchmon-link-speed", {move || LinkSpeed(speed.get().and_then(Result::ok))} }
        }
    }
}

/// A disk, its model as its tooltip, and how busy it is.
#[component]
fn disk_item(latest: Signal<Frame>, head: &Head) -> NodeHandle {
    let key = head.key.clone();
    let model = head.label.clone();
    let busy = Memo::new(move || {
        latest.with(|frame| frame.disks.find(&key)?.values.rates.map(|rates| rates.busy))
    });
    rsx! { div { title: {model.clone()}, {item(__scope, head, busy, Unit::Percent)} " busy" } }
}

/// The Pressure card: how much of the last 10 s some task stalled waiting
/// for a CPU, memory or I/O.
#[component]
pub(super) fn psi(data: Data) -> NodeHandle {
    let latest = data.latest;
    let store = data.store;
    let reading = move |which: usize| Memo::new(move || latest.with(|frame| frame.pressure[which]));
    let spec = PlotSpec {
        graphed: Graphed::Pressure,
        kind: PlotKind::Lines,
        series: vec![
            PlotSeries::new("CPU", Colour::PsiCpu),
            PlotSeries::new("Memory", Colour::PsiMemory),
            PlotSeries::new("I/O", Colour::PsiIo),
        ],
        unit: Unit::Percent,
        interval: data.interval,
        ..PlotSpec::default()
    };
    let top = auto_top(store, Graphed::Pressure, Unit::Percent, 10.0);
    let rows = vec![
        Legend::of("CPU", Colour::PsiCpu, reading(0), Unit::Percent),
        Legend::of("Memory", Colour::PsiMemory, reading(1), Unit::Percent),
        Legend::of("I/O", Colour::PsiIo, reading(2), Unit::Percent),
    ];
    let note = rsx! { span { "last 10 s" } };
    rsx! {
        section { class: "rinchmon-panel", "data-area": "psi",
            {head(__scope, "Pressure stall information (PSI)", Some(note))}
            div { class: "rinchmon-panel-body",
                {plot(__scope, &spec, store, top, Memo::new(|| None))}
                {legend(__scope, rows)}
            }
        }
    }
}

/// The Network card: all interfaces' traffic, and each interface's.
#[component]
pub(super) fn network(data: Data) -> NodeHandle {
    let latest = data.latest;
    let store = data.store;
    let rates =
        Memo::new(move || latest.with(|frame| frame.net_rates().ok_or(frame.interfaces.why)));
    let spec = PlotSpec {
        graphed: Graphed::Net,
        kind: PlotKind::Lines,
        series: vec![
            PlotSeries::new("Received", Colour::IoRead),
            PlotSeries::new("Sent", Colour::IoWrite),
        ],
        unit: Unit::BytesPerSecond,
        interval: data.interval,
        ..PlotSpec::default()
    };
    let top = auto_top(store, Graphed::Net, Unit::BytesPerSecond, 1024.0);
    let rows = vec![
        Legend::of(
            "Received",
            Colour::IoRead,
            Memo::new(move || rates.get().map(|(rx, _)| rx)),
            Unit::BytesPerSecond,
        ),
        Legend::of(
            "Sent",
            Colour::IoWrite,
            Memo::new(move || rates.get().map(|(_, tx)| tx)),
            Unit::BytesPerSecond,
        ),
    ];
    let interfaces = heads(latest, |frame| &frame.interfaces);
    rsx! {
        section { class: "rinchmon-panel", "data-area": "net",
            {head(__scope, "Network", None)}
            div { class: "rinchmon-panel-body",
                {plot(__scope, &spec, store, top, Memo::new(|| None))}
                {legend(__scope, rows)}
                div { class: "rinchmon-facts",
                    {listed(__scope, latest, |frame| frame.interfaces.why)}
                    for interface in interfaces.get() {
                        div { key: interface.key.clone(), class: "rinchmon-slot", {interface_item(__scope, latest, &interface)} }
                    }
                }
            }
        }
    }
}

/// The Disks card: all disks' reads and writes, and how busy each disk is.
#[component]
pub(super) fn disks(data: Data) -> NodeHandle {
    let latest = data.latest;
    let store = data.store;
    let rates = Memo::new(move || latest.with(|frame| frame.disk_rates().ok_or(frame.disks.why)));
    let spec = PlotSpec {
        graphed: Graphed::Disks,
        kind: PlotKind::Lines,
        series: vec![
            PlotSeries::new("Read", Colour::IoRead),
            PlotSeries::new("Write", Colour::IoWrite),
        ],
        unit: Unit::BytesPerSecond,
        interval: data.interval,
        ..PlotSpec::default()
    };
    let top = auto_top(store, Graphed::Disks, Unit::BytesPerSecond, 1024.0 * 1024.0);
    let rows = vec![
        Legend::of(
            "Read",
            Colour::IoRead,
            Memo::new(move || rates.get().map(|(read, _)| read)),
            Unit::BytesPerSecond,
        ),
        Legend::of(
            "Write",
            Colour::IoWrite,
            Memo::new(move || rates.get().map(|(_, write)| write)),
            Unit::BytesPerSecond,
        ),
    ];
    let disks = heads(latest, |frame| &frame.disks);
    rsx! {
        section { class: "rinchmon-panel", "data-area": "disk",
            {head(__scope, "Disks", None)}
            div { class: "rinchmon-panel-body",
                {plot(__scope, &spec, store, top, Memo::new(|| None))}
                {legend(__scope, rows)}
                {super::mounts::meters(__scope, latest)}
                div { class: "rinchmon-facts",
                    {listed(__scope, latest, |frame| frame.disks.why)}
                    for disk in disks.get() {
                        div { key: disk.key.clone(), class: "rinchmon-slot", {disk_item(__scope, latest, &disk)} }
                    }
                }
            }
        }
    }
}
