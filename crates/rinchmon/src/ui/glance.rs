//! The glance strip: one small picture per resource, so the whole machine
//! reads at a glance. CPU, memory, swap, GPU and VRAM are dials, pressure is
//! three rings, and disk and network traffic are mirrored sparklines, in
//! above the midline and out below.

use std::fmt;

use rinch::prelude::*;

use super::Data;
use super::cards::Value;
use super::gauge::{Ring, dial, rings, subdial};
use super::text::{Number, level, share};
use crate::frame::{Device, Frame, bytes};
use crate::graph::{Colour, Unit, spark_peak, write_spark_half};
use crate::history::History;
use crate::store::Store;

/// How many of the latest samples a sparkline shows.
const SPARK_LAST: usize = 60;

/// One cell of the strip, with `main` and, beside it, `side`.
#[component]
fn cell(
    target: &'static str,
    share: Memo<Option<f64>>,
    subdial: bool,
    main: NodeHandle,
    side: Option<NodeHandle>,
) -> NodeHandle {
    let side = side.map(|side| rsx! { div { class: "rinchmon-glance-side", {side} } });
    rsx! {
        div {
            class: "rinchmon-glance-item",
            "data-target": target,
            "data-level": {move || level(share.get())},
            "data-subdial": {if subdial { "yes" } else { "no" }},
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
                class: "rinchmon-glance-keyvalue",
                {move || KeyValue(value.get(), unit)}
            }
        }
    }
}

/// A key's value: a whole percentage, or a value in its unit.
struct KeyValue(Option<f64>, Unit);

impl fmt::Display for KeyValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.1 {
            Unit::Percent => Number(self.0, 0).fmt(f),
            unit => Value(self.0, unit).fmt(f),
        }
    }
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
    let cpu_temp = reading_of(latest, |frame| frame.hottest()[Device::Cpu.index()]);
    let memory = reading_of(latest, |frame| {
        let split = frame.memory_split()?;
        share(Some(bytes(split.used())), Some(bytes(split.total))).map(|share| share * 100.0)
    });
    let swap = reading_of(latest, |frame| {
        let (used, size) = frame.swap_total()?;
        share(Some(bytes(used)), Some(bytes(size))).map(|share| share * 100.0)
    });
    let gpu = reading_of(latest, Frame::busiest_gpu);
    let gpu_temp = reading_of(latest, |frame| frame.hottest()[Device::Gpu.index()]);
    let gpu_label = Memo::new(move || {
        if latest.with(|frame| frame.gpus.list.len()) > 1 {
            "GPUs"
        } else {
            "GPU"
        }
    });
    let vram = reading_of(latest, |frame| {
        frame.fullest_vram().map(|share| share * 100.0)
    });
    let io = reading_of(latest, Frame::busiest_disk);
    let share_of =
        |value: Memo<Option<f64>>| Memo::new(move || value.get().map(|value| value / 100.0));

    let cpu_subdial = subdial(__scope, cpu_temp);
    let cpu_dial = dial(__scope, fixed("CPU"), cpu, "%", Some(cpu_subdial));
    let cpu_cell = cell(__scope, "cpu", share_of(cpu), true, cpu_dial, None);
    let memory_dial = dial(__scope, fixed("MEM"), memory, "%", None);
    let memory_cell = cell(__scope, "mem", share_of(memory), false, memory_dial, None);
    let swap_dial = dial(__scope, fixed("SWAP"), swap, "%", None);
    let swap_cell = cell(__scope, "mem", share_of(swap), false, swap_dial, None);
    let gpu_subdial = subdial(__scope, gpu_temp);
    let gpu_dial = dial(__scope, gpu_label, gpu, "%", Some(gpu_subdial));
    let gpu_cell = cell(__scope, "gpu", share_of(gpu), true, gpu_dial, None);
    let vram_dial = dial(__scope, fixed("VRAM"), vram, "%", None);
    let vram_cell = cell(__scope, "gpu", share_of(vram), false, vram_dial, None);
    let psi_cell = pressure_cell(__scope, latest);
    let io_dial = dial(__scope, fixed("IO"), io, "%", None);
    let io_spark = spark(__scope, store, |store| store.disks.series());
    let io_cell = cell(
        __scope,
        "disk",
        share_of(io),
        false,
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
        false,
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
        false,
        keys,
        Some(sparkline),
    )
}
