//! The glance strip: one small picture per resource, so the whole machine
//! reads at a glance. CPU, memory, swap, GPU and VRAM are dials, pressure is
//! three rings, and disk and network traffic are mirrored sparklines, in
//! above the midline and out below.

use std::fmt;

use rinch::prelude::*;

use super::Data;
use super::cards::{Value, heads};
use super::gauge::{Ring, dial, rings, subdial};
use super::gpus::gpu_name;
use super::text::{Number, Room, level, share};
use crate::frame::{Device, Frame, bytes};
use crate::graph::{Colour, Unit, spark_peak, write_spark_half};
use crate::history::History;
use crate::store::Store;

/// How many of the latest samples a sparkline shows.
const SPARK_LAST: usize = 60;

/// One cell of the strip, with `main` and, beside it, `side`, and room
/// for a badge while `subdial` is true; left out while `shown` is false,
/// for what the machine does not have.
#[component]
fn cell(
    target: &'static str,
    share: Memo<Option<f64>>,
    subdial: Memo<bool>,
    shown: Memo<bool>,
    main: NodeHandle,
    side: Option<NodeHandle>,
) -> NodeHandle {
    let side = side.map(|side| rsx! { div { class: "rinchmon-glance-side", {side} } });
    rsx! {
        div {
            class: "rinchmon-glance-item",
            style: {move || if shown.get() { "" } else { "display: none" }},
            "data-target": target,
            "data-level": {move || level(share.get())},
            "data-subdial": {move || if subdial.get() { "yes" } else { "no" }},
            div { class: "rinchmon-glance-body", {main} {side} }
        }
    }
}

/// One half of a mirrored sparkline as a path `d`: `which` of the two
/// histories `pick` takes from the store, above the midline or below.
struct Half {
    /// The histories.
    store: Signal<Store>,
    /// Which two of them.
    pick: fn(&Store) -> &[History<f64>],
    /// The first (above) or the second (below).
    above: bool,
}

impl fmt::Display for Half {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.store.with(|store| match (self.pick)(store) {
            [up, down, ..] => {
                let peak = spark_peak(up, down, SPARK_LAST);
                let history = if self.above { up } else { down };
                write_spark_half(f, history, SPARK_LAST, self.above, peak)
            }
            _ => Ok(()),
        })
    }
}

/// A mirrored sparkline of the two histories `pick` takes from `store`.
#[component]
fn spark(store: Signal<Store>, pick: fn(&Store) -> &[History<f64>]) -> NodeHandle {
    let width = (SPARK_LAST - 1).to_string();
    let view_box = format!("0 0 {width} 40");
    rsx! {
        svg {
            class: "rinchmon-glance-spark", viewBox: {view_box.clone()}, preserveAspectRatio: "none",
            "aria-hidden": "true",
            path {
                stroke: "none",
                style: "fill: var(--rinchmon-color-io-read); fill-opacity: 0.55",
                d: {move || Half { store, pick, above: true }},
            }
            path {
                stroke: "none",
                style: "fill: var(--rinchmon-color-io-write); fill-opacity: 0.55",
                d: {move || Half { store, pick, above: false }},
            }
            line {
                x1: "0", y1: "20", x2: {width.clone()}, y2: "20",
                vector-effect: "non-scaling-stroke",
                style: "stroke: var(--rinchmon-color-gauge-track); stroke-width: 1",
            }
        }
    }
}

/// One row of a key beside a picture: swatch, name and value.
#[component]
fn key(colour: Colour, label: &'static str, value: Memo<Option<f64>>, unit: Unit) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-glance-key", title: {label},
            span { class: "rinchmon-swatch", style: {colour.background()} }
            span { class: "rinchmon-glance-sublabel", {label} }
            span {
                class: "rinchmon-glance-keyvalue rinchmon-num",
                style: {KeyValue::room(unit).to_string()},
                {move || KeyValue(value.get(), unit)}
            }
        }
    }
}

/// A key's value: a whole percentage, or a value in its unit.
struct KeyValue(Option<f64>, Unit);

impl KeyValue {
    /// Room for any value in `unit` as a key writes it.
    fn room(unit: Unit) -> Room {
        match unit {
            Unit::Percent => Room::of(Number(Some(100.0), 0)),
            unit => Room::unit(unit),
        }
    }
}

impl fmt::Display for KeyValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.1 {
            Unit::Percent => Number(self.0, 0).fmt(f),
            unit => Value(self.0, unit).fmt(f),
        }
    }
}

/// A device's temperature, as a dial's badge shows it.
#[derive(Debug, Clone, Copy)]
struct Temperature {
    /// Its hottest reading, in degrees Celsius.
    celsius: Memo<Option<f64>>,
    /// How near it runs to its sensors' own limits, as
    /// [`Frame::nearest_limit`] gives it.
    share: Memo<Option<f64>>,
}

impl Temperature {
    /// The temperature of `device` in `latest`.
    fn of(latest: Signal<Frame>, device: Device) -> Self {
        let at = device.index();
        Self {
            celsius: reading_of(latest, move |frame| frame.hottest()[at]),
            share: reading_of(latest, move |frame| frame.nearest_limit()[at]),
        }
    }
}

/// A cell of one dial, `label`, of `value` in percent, with a badge of
/// `temperature` while it has a reading and `about` as its tooltip when
/// given; left out while `shown` is false.
#[component]
fn dial_cell(
    target: &'static str,
    label: Memo<&'static str>,
    value: Memo<Option<f64>>,
    temperature: Option<Temperature>,
    shown: Memo<bool>,
    about: Option<Memo<String>>,
) -> NodeHandle {
    let badge = temperature.map(|it| subdial(__scope, it.celsius, it.share));
    let badged = Memo::new(move || temperature.is_some_and(|it| it.celsius.get().is_some()));
    let main = dial(__scope, label, value, "%", badge);
    let main = match about {
        Some(about) => rsx! { div { title: {move || about.get()}, {main} } },
        None => main,
    };
    let share = Memo::new(move || value.get().map(|value| value / 100.0));
    cell(__scope, target, share, badged, shown, main, None)
}

/// A percentage of `frame`, as `of` reads it.
fn reading_of(
    latest: Signal<Frame>,
    of: impl Fn(&Frame) -> Option<f64> + 'static,
) -> Memo<Option<f64>> {
    Memo::new(move || latest.with(|frame| of(frame)))
}

/// The glance strip.
#[component]
pub(super) fn strip(data: Data) -> NodeHandle {
    let latest = data.latest;
    let store = data.store;
    let fixed = |label: &'static str| Memo::new(move || label);

    let cpu = reading_of(latest, |frame| {
        frame.cpu.as_ref().ok().and_then(|cpu| cpu.busy)
    });
    let cpu_temp = Temperature::of(latest, Device::Cpu);
    let memory = reading_of(latest, |frame| {
        let split = frame.memory_split()?;
        share(Some(bytes(split.used())), Some(bytes(split.total))).map(|share| share * 100.0)
    });
    let swap = reading_of(latest, |frame| {
        let (used, size) = frame.swap_total()?;
        share(Some(bytes(used)), Some(bytes(size))).map(|share| share * 100.0)
    });
    let gpu = reading_of(latest, Frame::busiest_gpu);
    let gpu_temp = Temperature::of(latest, Device::Gpu);
    let gpu_label = Memo::new(move || {
        if latest.with(|frame| frame.gpus.list.len()) > 1 {
            "GPUs"
        } else {
            "GPU"
        }
    });
    let gpu_names = gpu_names(latest);
    let vram = reading_of(latest, |frame| {
        frame.fullest_vram().map(|share| share * 100.0)
    });
    let io = reading_of(latest, Frame::busiest_disk);
    let always = Memo::new(|| true);
    // Swap and GPUs, unless there are known to be none: a list that failed
    // shows a dash.
    let has_swap = Memo::new(move || latest.with(Frame::has_swap));
    let has_gpu = Memo::new(move || latest.with(Frame::has_gpu));

    let cpu_cell = dial_cell(
        __scope,
        "cpu",
        fixed("CPU"),
        cpu,
        Some(cpu_temp),
        always,
        None,
    );
    let memory_cell = dial_cell(__scope, "mem", fixed("MEM"), memory, None, always, None);
    let swap_cell = dial_cell(__scope, "mem", fixed("SWAP"), swap, None, has_swap, None);
    let gpu_cell = dial_cell(
        __scope,
        "gpu",
        gpu_label,
        gpu,
        Some(gpu_temp),
        has_gpu,
        Some(gpu_names),
    );
    let vram_cell = dial_cell(
        __scope,
        "gpu",
        fixed("VRAM"),
        vram,
        None,
        has_gpu,
        Some(gpu_names),
    );
    let psi_cell = pressure_cell(__scope, latest);
    let io_dial = dial(__scope, fixed("IO"), io, "%", None);
    let io_spark = spark(__scope, store, |store| store.disks.series());
    let io_share = Memo::new(move || io.get().map(|value| value / 100.0));
    let no_badge = Memo::new(|| false);
    let io_cell = cell(
        __scope,
        "disk",
        io_share,
        no_badge,
        always,
        io_dial,
        Some(io_spark),
    );
    let net_cell = network_cell(__scope, latest, store);
    rsx! {
        section { class: "rinchmon-panel rinchmon-glance", "data-area": "glance",
            {cpu_cell} {memory_cell} {swap_cell} {gpu_cell} {vram_cell} {psi_cell} {io_cell} {net_cell}
        }
    }
}

/// The GPUs' names, one a line, for the GPU dials' tooltip: each GPU's
/// marketing name where it is known, else its driver and PCI id. Read
/// again only when the GPUs change.
fn gpu_names(latest: Signal<Frame>) -> Memo<String> {
    let gpus = heads(latest, |frame| &frame.gpus);
    Memo::new(move || {
        let mut names = String::new();
        for gpu in &gpus.get() {
            if !names.is_empty() {
                names.push('\n');
            }
            names.push_str(&gpu.key);
            names.push_str(": ");
            names.push_str(&gpu_name(gpu));
        }
        names
    })
}

/// The pressure cell: a ring for each of CPU, memory and I/O, and a key.
#[component]
fn pressure_cell(latest: Signal<Frame>) -> NodeHandle {
    let pressure = |which: usize| reading_of(latest, move |frame| frame.pressure[which].ok());
    let pressures = [pressure(0), pressure(1), pressure(2)];
    let ring = |which: usize, stroke: &'static str| Ring {
        share: Memo::new(move || pressures[which].get().map(|value| value / 100.0)),
        stroke,
    };
    let psi_rings = rings(
        __scope,
        "PSI",
        [
            ring(0, "stroke: var(--rinchmon-color-psi-cpu)"),
            ring(1, "stroke: var(--rinchmon-color-psi-memory)"),
            ring(2, "stroke: var(--rinchmon-color-psi-io)"),
        ],
    );
    let on_cpu = key(__scope, Colour::PsiCpu, "CPU", pressures[0], Unit::Percent);
    let on_memory = key(
        __scope,
        Colour::PsiMemory,
        "mem",
        pressures[1],
        Unit::Percent,
    );
    let on_io = key(__scope, Colour::PsiIo, "I/O", pressures[2], Unit::Percent);
    let keys = rsx! { div { class: "rinchmon-glance-keys", {on_cpu} {on_memory} {on_io} } };
    cell(
        __scope,
        "psi",
        Memo::new(|| None),
        Memo::new(|| false),
        Memo::new(|| true),
        psi_rings,
        Some(keys),
    )
}

/// The network cell: what is received and sent, and their sparklines.
#[component]
fn network_cell(latest: Signal<Frame>, store: Signal<Store>) -> NodeHandle {
    let received = reading_of(latest, |frame| frame.net_rates().map(|(rx, _)| rx));
    let sent = reading_of(latest, |frame| frame.net_rates().map(|(_, tx)| tx));
    let received = key(
        __scope,
        Colour::IoRead,
        "Received",
        received,
        Unit::BytesPerSecond,
    );
    let sent = key(__scope, Colour::IoWrite, "Sent", sent, Unit::BytesPerSecond);
    let keys = rsx! { div { class: "rinchmon-glance-keys", {received} {sent} } };
    let sparkline = spark(__scope, store, |store| store.net.series());
    cell(
        __scope,
        "net",
        Memo::new(|| None),
        Memo::new(|| false),
        Memo::new(|| true),
        keys,
        Some(sparkline),
    )
}
