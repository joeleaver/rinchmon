//! The Temperatures card: every sensor against 100 °C, grouped by device,
//! and the hottest sensor of each kind of device drawn over time.

use std::fmt;

use rinch::prelude::*;

use super::Data;
use super::text::{Width, level};
use crate::frame::{Device, Frame};
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot};

/// The bottom and top of the graph's scale, and the top of every bar.
const RANGE: (f64, f64) = (20.0, 100.0);

/// Where a sensor is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum From {
    /// A sensor chip, by its key.
    Chip(String),
    /// A GPU, by its key.
    Gpu(String),
}

/// One group of sensors: a sensor chip or a GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    /// Where its sensors are read from.
    from: From,
    /// Its heading.
    title: String,
    /// The kind of device it is, when it is known.
    device: Option<Device>,
    /// Its sensors' labels, in order.
    sensors: Vec<String>,
}

impl Group {
    /// The key it is listed by.
    fn key(&self) -> String {
        match &self.from {
            From::Chip(key) => format!("chip {key}"),
            From::Gpu(key) => format!("gpu {key}"),
        }
    }

    /// Sensor `index`'s reading now, in `frame`.
    fn reading(&self, frame: &Frame, index: usize) -> Option<f64> {
        let sensors = match &self.from {
            From::Chip(key) => &frame.chips.find(key)?.values.temperatures,
            From::Gpu(key) => &frame.gpus.find(key)?.values.temperatures,
        };
        sensors.get(index)?.value.ok()
    }

    /// Whether sensor `index` is the one the graph draws for its kind of
    /// device: the hottest of that kind.
    fn graphed(&self, frame: &Frame, index: usize) -> bool {
        let Some(device) = self.device else {
            return false;
        };
        let reading = self.reading(frame, index);
        reading.is_some() && reading == frame.hottest()[device.index()]
    }

    /// Whether any of its sensors is graphed or runs warm: what the compact
    /// form keeps.
    fn stands_out(&self, frame: &Frame) -> bool {
        (0..self.sensors.len()).any(|index| {
            self.graphed(frame, index)
                || level(self.reading(frame, index).map(|celsius| celsius / RANGE.1)) != "ok"
        })
    }
}

/// The groups in `frame`, in the card's two columns: CPUs and drives, then
/// GPUs, memory and the rest.
fn groups(frame: &Frame) -> [Vec<Group>; 2] {
    let mut columns = [Vec::new(), Vec::new()];
    for chip in &frame.chips.list {
        let device = Device::of_chip(&chip.head.label);
        let title = match device {
            Some(Device::Cpu) => "CPU".to_owned(),
            Some(device) => format!("{} · {}", device.name(), chip.head.key),
            None => format!("{} · {}", chip.head.label, chip.head.key),
        };
        let column = usize::from(!matches!(device, Some(Device::Cpu | Device::Drive)));
        columns[column].push(Group {
            from: From::Chip(chip.head.key.clone()),
            title,
            device,
            sensors: chip
                .values
                .temperatures
                .iter()
                .map(|sensor| sensor.label.clone())
                .collect(),
        });
    }
    for gpu in &frame.gpus.list {
        if gpu.values.temperatures.is_empty() {
            continue;
        }
        columns[1].insert(
            0,
            Group {
                from: From::Gpu(gpu.head.key.clone()),
                title: format!("GPU · {}", gpu.head.key),
                device: Some(Device::Gpu),
                sensors: gpu
                    .values
                    .temperatures
                    .iter()
                    .map(|sensor| sensor.label.clone())
                    .collect(),
            },
        );
    }
    columns
}

/// The colour a kind of device is graphed in.
fn colour(device: Device) -> Colour {
    match device {
        Device::Cpu => Colour::TempCpu,
        Device::Gpu => Colour::TempGpu,
        Device::Drive => Colour::TempDrive,
        Device::Memory => Colour::TempMem,
    }
}

/// A temperature as a row writes it: `68°`.
struct Degrees(Option<f64>);

impl fmt::Display for Degrees {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(celsius) => write!(f, "{celsius:.0}°"),
            None => f.write_str("–"),
        }
    }
}

/// One sensor's row. It is marked as graphed while it is the hottest of
/// its kind of device, which is the sensor the graph draws.
#[component]
fn row(latest: Signal<Frame>, group: &Group, index: usize) -> NodeHandle {
    let label = group.sensors.get(index).cloned().unwrap_or_default();
    let title = label.clone();
    let device = group.device;
    let reading = {
        let group = group.clone();
        Memo::new(move || latest.with(|frame| group.reading(frame, index)))
    };
    let graphed = {
        let group = group.clone();
        Memo::new(move || latest.with(|frame| group.graphed(frame, index)))
    };
    let swatch = device.map_or("", |device| colour(device).background());
    let share = move || reading.get().map(|celsius| celsius / RANGE.1);
    rsx! {
        div {
            class: "rinchmon-temp-row",
            "data-level": {move || level(share())},
            "data-graphed": {move || if graphed.get() { "yes" } else { "no" }},
            span {
                class: "rinchmon-swatch",
                style: {move || if graphed.get() { swatch } else { "background: none" }},
            }
            span { class: "rinchmon-temp-name", title: {title.clone()}, {label.clone()} }
            div { class: "rinchmon-temp-track",
                div { class: "rinchmon-temp-fill", style: {move || Width(share())} }
            }
            span { class: "rinchmon-temp-value", {move || Degrees(reading.get())} }
        }
    }
}

/// One group: its heading and its rows. It is marked quiet while none of
/// its sensors is graphed or warm, so the compact form leaves it out
/// whole rather than leaving its heading alone.
#[component]
fn group_box(latest: Signal<Frame>, group: &Group) -> NodeHandle {
    let quiet = {
        let group = group.clone();
        Memo::new(move || !latest.with(|frame| group.stands_out(frame)))
    };
    let rows = group.sensors.len();
    let group = group.clone();
    rsx! {
        div {
            class: "rinchmon-temp-group",
            "data-quiet": {move || if quiet.get() { "yes" } else { "no" }},
            div { class: "rinchmon-temp-device", {group.title.clone()} }
            for index in 0..rows {
                div { key: index, class: "rinchmon-slot", {row(__scope, latest, &group, index)} }
            }
        }
    }
}

/// One column of groups.
#[component]
fn column(latest: Signal<Frame>, groups: Memo<[Vec<Group>; 2]>, which: usize) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-temp-column",
            for group in groups.get()[which].clone() {
                div { key: group.key(), class: "rinchmon-slot", {group_box(__scope, latest, &group)} }
            }
        }
    }
}

/// The Temperatures card.
#[component]
pub(super) fn panel(data: Data) -> NodeHandle {
    let latest = data.latest;
    let changes =
        Memo::new(move || latest.with(|frame| (frame.chips.generation, frame.gpus.generation)));
    let groups = Memo::new(move || {
        changes.get();
        untracked(|| latest.with(groups))
    });
    let spec = PlotSpec {
        graphed: Graphed::Temperatures,
        kind: PlotKind::BareLines,
        series: Device::ALL
            .into_iter()
            .map(|device| PlotSeries::new(device.name(), colour(device)))
            .collect(),
        unit: Unit::Celsius,
        floor: RANGE.0,
        interval: data.interval,
        ..PlotSpec::default()
    };
    rsx! {
        section { class: "rinchmon-panel", "data-area": "temps",
            header { class: "rinchmon-panel-head", h2 { class: "rinchmon-panel-title", "Temperatures" } }
            div { class: "rinchmon-panel-body",
                {plot(__scope, &spec, data.store, Memo::new(|| RANGE.1), Memo::new(|| None))}
                div { class: "rinchmon-temps",
                    {column(__scope, latest, groups, 0)}
                    {column(__scope, latest, groups, 1)}
                }
            }
        }
    }
}
