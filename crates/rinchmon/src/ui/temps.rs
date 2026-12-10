//! The Temperatures card: every sensor's reading, grouped by device, and
//! the hottest sensor of each kind of device drawn over time.
//!
//! Chips are grouped by the kind of device they measure
//! ([`Device::of_chip`]). Every drive's sensors are listed together under
//! "Drives", each named after its disk (`nvme0n1`) when the kernel names
//! one, else after its chip. A chip of no known kind is headed by its own
//! name, in a neutral colour, and gets a line only when no other kind has
//! a sensor.
//!
//! A sensor that reports its own limit (its critical limit, or else its
//! maximum) gets a bar against it, and turns warm above 70 % of it and
//! hot above 90 %. One that reports none stays a plain figure: a limit
//! made up here would colour sensors on a guess.

use std::fmt;

use rinch::prelude::*;

use super::Data;
use super::cards::{auto_top, listed};
use super::text::{Width, level};
use crate::frame::{Device, Frame, Item, Labelled};
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot};

/// The least top of the graph's scale, so a cool machine's lines do not
/// fill it.
const LEAST_TOP: f64 = 50.0;

/// Where a sensor is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum From {
    /// A sensor chip, by its key.
    Chip(String),
    /// A GPU, by its key.
    Gpu(String),
}

/// One sensor's row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// Where it is read from.
    from: From,
    /// Its place among its chip's or GPU's temperatures.
    index: usize,
    /// What the row calls it.
    label: String,
}

impl Row {
    /// The sensor in `frame`.
    fn sensor<'f>(&self, frame: &'f Frame) -> Option<&'f Labelled> {
        let sensors = match &self.from {
            From::Chip(key) => &frame.chips.find(key)?.values.temperatures,
            From::Gpu(key) => &frame.gpus.find(key)?.values.temperatures,
        };
        sensors.get(self.index)
    }

    /// Its reading now, in `frame`.
    fn reading(&self, frame: &Frame) -> Option<f64> {
        self.sensor(frame)?.value.ok()
    }

    /// Its reading as a share of its own limit, in `frame`: `None` when it
    /// has no reading, or no limit above zero.
    fn share(&self, frame: &Frame) -> Option<f64> {
        let sensor = self.sensor(frame)?;
        let limit = sensor.limit.ok().filter(|limit| *limit > 0.0)?;
        Some(sensor.value.ok()? / limit)
    }

    /// Whether it is the sensor the graph draws for `device`: the hottest
    /// of that kind, while that kind has a line.
    fn graphed(&self, frame: &Frame, device: Device) -> bool {
        let which = device.index();
        let reading = self.reading(frame);
        reading.is_some() && frame.sensed()[which] && reading == frame.hottest()[which]
    }

    /// Whether it stands out in `frame`: graphed, or warm or hot against
    /// its own limit. What the compact form keeps.
    fn stands_out(&self, frame: &Frame, device: Device) -> bool {
        self.graphed(frame, device) || level(self.share(frame)) != "ok"
    }
}

/// One group of sensors under one heading.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    /// The key it is listed by: its own, then its rows' names.
    key: String,
    /// Its heading.
    title: String,
    /// The kind of device it is.
    device: Device,
    /// Its rows, in order.
    rows: Vec<Row>,
}

impl Group {
    /// A group of `device` with no rows yet.
    fn new(key: String, title: String, device: Device) -> Self {
        Self {
            key,
            title,
            device,
            rows: Vec::new(),
        }
    }

    /// Adds a row for each of `sensors`, read from `from`, named by `name`
    /// from the sensor's label.
    fn add(&mut self, from: &From, sensors: &[Labelled], name: impl Fn(&str) -> String) {
        self.rows
            .extend(sensors.iter().enumerate().map(|(index, sensor)| Row {
                from: from.clone(),
                index,
                label: name(&sensor.label),
            }));
    }

    /// Whether any of its rows stands out: what the compact form keeps.
    fn stands_out(&self, frame: &Frame) -> bool {
        self.rows
            .iter()
            .any(|row| row.stands_out(frame, self.device))
    }
}

/// What a drive's chip is called: its disks, as the kernel names them, or
/// else the chip's own key.
fn drive_name<T>(chip: &Item<T>) -> &str {
    if chip.head.name.is_empty() {
        &chip.head.key
    } else {
        &chip.head.name
    }
}

/// The groups in `frame`, in the card's two columns: CPUs, then drives; then
/// GPUs, memory and the rest. Every drive's sensors are one group, each
/// named after its drive; a chip of no known kind is headed by its own
/// name.
fn groups(frame: &Frame) -> [Vec<Group>; 2] {
    let mut columns: [Vec<Group>; 2] = [Vec::new(), Vec::new()];
    let mut drives: Option<Group> = None;
    for chip in &frame.chips.list {
        let device = chip.values.device;
        let from = From::Chip(chip.head.key.clone());
        let sensors = &chip.values.temperatures;
        if device == Device::Drive {
            let drives = drives.get_or_insert_with(|| {
                Group::new("drives".to_owned(), "Drives".to_owned(), device)
            });
            let drive = drive_name(chip);
            if sensors.len() == 1 {
                drives.add(&from, sensors, |_| drive.to_owned());
            } else {
                drives.add(&from, sensors, |label| format!("{drive} · {label}"));
            }
            continue;
        }
        let title = match device {
            Device::Cpu => "CPU".to_owned(),
            Device::Other if chip.head.label.is_empty() => chip.head.key.clone(),
            Device::Other => format!("{} · {}", chip.head.label, chip.head.key),
            device => format!("{} · {}", device.name(), chip.head.key),
        };
        let mut group = Group::new(format!("chip {}", chip.head.key), title, device);
        group.add(&from, sensors, str::to_owned);
        columns[usize::from(device != Device::Cpu)].push(group);
    }
    columns[0].extend(drives);
    for gpu in frame.gpus.list.iter().rev() {
        if gpu.values.temperatures.is_empty() {
            continue;
        }
        let from = From::Gpu(gpu.head.key.clone());
        let mut group = Group::new(
            format!("gpu {}", gpu.head.key),
            format!("GPU · {}", gpu.head.key),
            Device::Gpu,
        );
        group.add(&from, &gpu.values.temperatures, str::to_owned);
        columns[1].insert(0, group);
    }
    // A group is keyed by its rows too, so one whose rows change is drawn
    // again rather than keeping rows it no longer has.
    for group in columns.iter_mut().flatten() {
        for row in &group.rows {
            group.key.push('/');
            group.key.push_str(&row.label);
        }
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
        Device::Other => Colour::TempOther,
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
/// its kind of device, which is the sensor the graph draws. A sensor with
/// its own limit has a bar against it, and a level: `ok`, `warm` above
/// 70 % of it and `hot` above 90 %; one without has neither.
#[component]
fn row(latest: Signal<Frame>, row: &Row, device: Device) -> NodeHandle {
    let label = row.label.clone();
    let title = label.clone();
    let reading = {
        let row = row.clone();
        Memo::new(move || latest.with(|frame| row.reading(frame)))
    };
    let share = {
        let row = row.clone();
        Memo::new(move || latest.with(|frame| row.share(frame)))
    };
    let graphed = {
        let row = row.clone();
        Memo::new(move || latest.with(|frame| row.graphed(frame, device)))
    };
    let swatch = colour(device).background();
    rsx! {
        div {
            class: "rinchmon-temp-row",
            "data-graphed": {move || if graphed.get() { "yes" } else { "no" }},
            "data-level": {move || if share.get().is_some() { level(share.get()) } else { "none" }},
            span {
                class: "rinchmon-swatch",
                style: {move || if graphed.get() { swatch } else { "background: none" }},
            }
            span { class: "rinchmon-temp-name", title: {title.clone()}, {label.clone()} }
            span { class: "rinchmon-temp-bar",
                style: {move || if share.get().is_some() { "" } else { "visibility: hidden" }},
                span { class: "rinchmon-temp-fill", style: {move || Width(share.get())} }
            }
            span { class: "rinchmon-temp-value", {move || Degrees(reading.get())} }
        }
    }
}

/// One group: its heading and its rows. It is marked quiet while none of
/// its sensors stands out, so the compact form leaves it out whole rather
/// than leaving its heading alone.
#[component]
fn group_box(latest: Signal<Frame>, group: &Group) -> NodeHandle {
    let quiet = {
        let group = group.clone();
        Memo::new(move || !latest.with(|frame| group.stands_out(frame)))
    };
    let device = group.device;
    let rows = group.rows.len();
    let group = group.clone();
    rsx! {
        div {
            class: "rinchmon-temp-group",
            "data-quiet": {move || if quiet.get() { "yes" } else { "no" }},
            div { class: "rinchmon-temp-device", {group.title.clone()} }
            for index in 0..rows {
                div { key: index, class: "rinchmon-slot", {row(__scope, latest, &group.rows[index], device)} }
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
                div { key: group.key.clone(), class: "rinchmon-slot", {group_box(__scope, latest, &group)} }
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
        interval: data.interval,
        ..PlotSpec::default()
    };
    let top = auto_top(data.store, Graphed::Temperatures, Unit::Celsius, LEAST_TOP);
    // No sensor at all, once the chips have been listed: said, not left
    // blank. A list that failed shows a dash and why instead.
    // Runs only when the groups change, not each sample.
    let empty = Memo::new(move || groups.get().iter().all(Vec::is_empty));
    let none = Memo::new(move || {
        empty.get() && latest.with(|frame| frame.chips_read && frame.chips.why.is_none())
    });
    rsx! {
        section { class: "rinchmon-panel", "data-area": "temps",
            header { class: "rinchmon-panel-head", h2 { class: "rinchmon-panel-title", "Temperatures" } }
            div { class: "rinchmon-panel-body",
                {plot(__scope, &spec, data.store, top, Memo::new(|| None))}
                p {
                    class: "rinchmon-temps-none",
                    style: {move || if none.get() { "" } else { "display: none" }},
                    "No temperature sensors found"
                }
                {listed(__scope, latest, |frame| frame.chips.why)}
                div { class: "rinchmon-temps",
                    {column(__scope, latest, groups, 0)}
                    {column(__scope, latest, groups, 1)}
                }
            }
        }
    }
}
