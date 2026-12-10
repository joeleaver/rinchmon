//! The GPU cards: one per GPU, up to four side by side, then a further row.

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use super::Data;
use super::cards::{Value, heads};
use super::text::{Number, Segment, Why, level, share};
use crate::frame::{Frame, GpuValues, Head, Reading, bytes};
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot};

/// One GPU's card.
#[component]
fn card(data: Data, gpu: &Head) -> NodeHandle {
    let latest = data.latest;
    let key: Rc<str> = Rc::from(gpu.key.as_str());
    let read = {
        let key = Rc::clone(&key);
        move |of: fn(&GpuValues) -> Reading| {
            let key = Rc::clone(&key);
            Memo::new(move || {
                latest.with(|frame: &Frame| {
                    frame
                        .gpus
                        .find(&key)
                        .map_or(Err(None), |gpu| of(&gpu.values))
                })
            })
        }
    };
    let busy = read(|gpu| gpu.busy);
    let vram_used = read(|gpu| gpu.vram.map(|(used, _)| bytes(used)));
    let vram_size = read(|gpu| gpu.vram.map(|(_, size)| bytes(size)));
    let asleep = read(|gpu| if gpu.asleep { Ok(1.0) } else { Err(None) });
    let of_clients = read(|gpu| {
        if gpu.busy_of_clients {
            Ok(1.0)
        } else {
            Err(None)
        }
    });
    let vram_used = Memo::new(move || vram_used.get().ok());
    let vram_why = Memo::new(move || vram_size.get().err().flatten());
    let vram_size = Memo::new(move || vram_size.get().ok());
    let vram_share = Memo::new(move || share(vram_used.get(), vram_size.get()));
    let spec = PlotSpec {
        graphed: Graphed::Gpu(Rc::clone(&key)),
        kind: PlotKind::Lines,
        series: vec![PlotSeries::new("Busy", Colour::Gpu)],
        unit: Unit::Percent,
        interval: data.interval,
        ..PlotSpec::default()
    };
    let (sub, about) = subtitle(gpu);
    rsx! {
        section { class: "rinchmon-panel", "data-area": "gpu",
            header { class: "rinchmon-panel-head",
                h2 { class: "rinchmon-panel-title", {gpu.key.clone()} }
                span { class: "rinchmon-panel-sub", title: {about.clone()}, {sub} }
            }
            div { class: "rinchmon-panel-body",
                div { class: "rinchmon-readout",
                    span {
                        class: "rinchmon-figure",
                        title: {move || Why(busy.get().err().flatten())},
                        {move || Number(busy.get().ok(), 0)}
                    }
                    span { class: "rinchmon-unit", "%" }
                    span {
                        class: "rinchmon-readout-note",
                        title: {move || if of_clients.get().is_ok() { CLIENTS_ONLY } else { "" }},
                        {move || busy_note(asleep.get().is_ok(), of_clients.get().is_ok())}
                    }
                }
                {plot(__scope, &spec, data.store, Memo::new(|| 100.0), Memo::new(|| None))}
                div { class: "rinchmon-meters",
                    div { class: "rinchmon-meter", "data-level": {move || level(vram_share.get())},
                        div { class: "rinchmon-meter-head",
                            span { class: "rinchmon-meter-label", "VRAM" }
                            span { class: "rinchmon-meter-value", title: {move || Why(vram_why.get())},
                                {move || Value(vram_used.get(), Unit::Bytes)} " of " {move || Value(vram_size.get(), Unit::Bytes)}
                            }
                        }
                        div { class: "rinchmon-meter-track",
                            div { class: "rinchmon-meter-fill", style: {move || Segment(vram_share.get(), Colour::Gpu.css())} }
                        }
                    }
                    {clock_line(__scope, read(|gpu| gpu.clock))}
                    {power_meter(__scope, read(|gpu| gpu.power), read(|gpu| gpu.power_limit))}
                }
            }
        }
    }
}

/// A GPU's power meter: its draw, against its limit when it has one.
#[component]
fn power_meter(power: Memo<Reading>, power_limit: Memo<Reading>) -> NodeHandle {
    let limit = Memo::new(move || power_limit.get().ok().filter(|limit| *limit > 0.0));
    // Why the power, or else its limit, could not be read.
    let power_why = Memo::new(move || {
        power
            .get()
            .err()
            .flatten()
            .or_else(|| power_limit.get().err().flatten())
    });
    let power_share = Memo::new(move || share(power.get().ok(), limit.get()));
    rsx! {
        // Power has no level: a GPU at its power cap is working
        // as meant, not in trouble.
        div { class: "rinchmon-meter rinchmon-gpu-power",
            div { class: "rinchmon-meter-head",
                span { class: "rinchmon-meter-label", "Power" }
                span { class: "rinchmon-meter-value", title: {move || Why(power_why.get())},
                    {move || Value(power.get().ok(), Unit::Watts)}
                    {move || OfLimit(limit.get())}
                }
            }
            div { class: "rinchmon-meter-track",
                style: {move || if limit.get().is_some() { "" } else { "display: none" }},
                div { class: "rinchmon-meter-fill", style: {move || Segment(power_share.get(), Colour::Gpu.css())} }
            }
        }
    }
}

/// A GPU's core clock line; hidden for a driver that reports none.
#[component]
fn clock_line(clock: Memo<Reading>) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-meter rinchmon-gpu-clock",
            style: {move || if clock.get() == Err(None) { "display: none" } else { "" }},
            div { class: "rinchmon-meter-head",
                span { class: "rinchmon-meter-label", "Clock" }
                span { class: "rinchmon-meter-value", title: {move || Why(clock.get().err().flatten())},
                    {move || Clock(clock.get().ok())}
                }
            }
        }
    }
}

/// The tooltip of a busy share taken from this user's processes.
const CLIENTS_ONLY: &str = "From the GPU time of your own processes: \
    work by other users' processes, a display server run as root among them, \
    is not counted";

/// What a GPU's busy figure is: not read while it sleeps, and only this
/// user's work when taken from its clients.
fn busy_note(asleep: bool, of_clients: bool) -> &'static str {
    match (asleep, of_clients) {
        (true, _) => "asleep, not read",
        (false, true) => "busy, your processes",
        (false, false) => "busy",
    }
}

/// A clock frequency, from hertz: `2.52 GHz`, `650 MHz`; a dash when there
/// is none.
struct Clock(Option<f64>);

impl fmt::Display for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(hertz) if hertz >= 1e9 => write!(f, "{:.2} GHz", hertz / 1e9),
            Some(hertz) if hertz.is_finite() => write!(f, "{:.0} MHz", hertz / 1e6),
            _ => f.write_str("–"),
        }
    }
}

/// " of" a power limit, when there is one; nothing when there is not.
struct OfLimit(Option<f64>);

impl fmt::Display for OfLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(limit) => write!(f, " of {}", Value(Some(limit), Unit::Watts)),
            None => Ok(()),
        }
    }
}

/// A GPU's driver, and its PCI id when known: `amdgpu, 1002:744c`.
fn driver(gpu: &Head) -> String {
    if gpu.extra.is_empty() {
        gpu.label.clone()
    } else {
        format!("{}, {}", gpu.label, gpu.extra)
    }
}

/// What a GPU is called: its marketing name, or else its driver and PCI
/// id.
pub(super) fn gpu_name(gpu: &Head) -> String {
    if gpu.name.is_empty() {
        driver(gpu)
    } else {
        gpu.name.clone()
    }
}

/// A GPU card's subtitle, and its tooltip: the GPU's marketing name, with
/// its driver and PCI id in the tooltip, or else its driver and PCI id.
fn subtitle(gpu: &Head) -> (String, String) {
    if gpu.name.is_empty() {
        (driver(gpu), String::new())
    } else {
        (gpu.name.clone(), driver(gpu))
    }
}

/// The row of GPU cards; nothing when there is no GPU.
#[component]
pub(super) fn cards(data: Data) -> NodeHandle {
    let gpus = heads(data.latest, |frame| &frame.gpus);
    rsx! {
        div {
            class: "rinchmon-gpus",
            "data-count": {move || gpus.get().len().min(4).to_string()},
            for gpu in gpus.get() {
                div { key: gpu.key.clone(), class: "rinchmon-gpu-slot", {card(__scope, data, &gpu)} }
            }
        }
    }
}
