//! The Load panel: how many threads are using a CPU or waiting for I/O,
//! against the threads the CPUs can run, its history, and the app tree's
//! slot (filled by a later card).

use rinch::prelude::*;

use super::Data;
use super::cards::{Legend, legend};
use super::text::{Either, Left, Number, Segment, Why};
use rinchmon_probe::Unavailable;

use crate::frame::Frame;
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot, stacked_peak};

/// How far past the threads the CPUs can run the bar's scale reaches, so
/// overload shows past the capacity line.
const HEADROOM: f64 = 1.25;

/// The load now: threads using a CPU, threads blocked on I/O, and the
/// threads the CPUs can run; or why it is not known. Until a second sample
/// there is no rate, and so no reason either.
fn load(frame: &Frame) -> Result<(f64, f64, u32), Option<Unavailable>> {
    let cpu = frame.cpu.as_ref().map_err(|reason| Some(*reason))?;
    let using = cpu.busy.ok_or(None)? / 100.0 * f64::from(cpu.cores);
    // Threads blocked on I/O: never near u32's range, saturating if so.
    let blocked = f64::from(u32::try_from(cpu.blocked).unwrap_or(u32::MAX));
    Ok((using, blocked, cpu.cores))
}

/// The Load panel.
#[component]
pub(super) fn panel(data: Data) -> NodeHandle {
    let latest = data.latest;
    let now = Memo::new(move || latest.with(load));
    let cores = Memo::new(move || now.get().ok().map(|(_, _, cores)| f64::from(cores)));
    let total = Memo::new(move || now.get().ok().map(|(using, io, _)| using + io));
    let why = Memo::new(move || now.get().err().flatten());
    let scale = Memo::new(move || cores.get().map(|cores| cores * HEADROOM));
    let share = move |part: Option<f64>| match (part, scale.get()) {
        (Some(part), Some(scale)) if scale > 0.0 => Some(part / scale),
        _ => None,
    };
    let over = Memo::new(move || match (total.get(), cores.get()) {
        (Some(total), Some(cores)) if total > cores => Some(total - cores),
        _ => None,
    });
    let store = data.store;
    let top = Memo::new(move || {
        let peak = store.with(|store| stacked_peak(store.load.series()));
        peak.max(cores.get().unwrap_or(1.0) * HEADROOM)
    });
    let spec = PlotSpec {
        graphed: Graphed::Load,
        kind: PlotKind::Stacked,
        series: vec![
            PlotSeries::new("Using CPU", Colour::LoadUsing),
            PlotSeries::new("Waiting for I/O", Colour::LoadIo),
        ],
        unit: Unit::Plain,
        floor: 0.0,
        total: "All".to_owned(),
        wide: true,
        capped: true,
        interval: data.interval,
    };
    let rows = vec![
        Legend::new(
            "Using CPU",
            Colour::LoadUsing,
            Memo::new(move || now.get().map(|(using, _, _)| using)),
        ),
        Legend::new(
            "Waiting for I/O",
            Colour::LoadIo,
            Memo::new(move || now.get().map(|(_, io, _)| io)),
        ),
    ];

    rsx! {
        section { class: "rinchmon-panel", "data-area": "load",
            header { class: "rinchmon-panel-head", h2 { class: "rinchmon-panel-title", "Load" } }
            div { class: "rinchmon-panel-body",
                div { class: "rinchmon-wide-top",
                    div { class: "rinchmon-wide-summary",
                        div { class: "rinchmon-readout",
                            span {
                                class: "rinchmon-figure",
                                title: {move || Why(why.get())},
                                {move || Number(total.get(), 1)}
                            }
                            span { class: "rinchmon-unit", "of " {move || Number(cores.get(), 0)} " threads" }
                            span {
                                class: "rinchmon-readout-note rinchmon-verdict",
                                style: {move || Either(over.get().is_some(), "", "display: none")},
                                {move || Number(over.get(), 1)} " over capacity"
                            }
                        }
                        div { class: "rinchmon-capbar",
                            div {
                                class: "rinchmon-seg",
                                style: {move || Segment(share(now.get().ok().map(|(using, _, _)| using)), Colour::LoadUsing.css())},
                            }
                            div {
                                class: "rinchmon-seg",
                                style: {move || Segment(share(now.get().ok().map(|(_, io, _)| io)), Colour::LoadIo.css())},
                            }
                            div { class: "rinchmon-capbar-line", style: {move || Left(share(cores.get()))} }
                        }
                        {legend(__scope, rows)}
                    }
                    {plot(__scope, &spec, store, top, Memo::new(move || cores.get()))}
                }
                div { class: "rinchmon-apptree", "data-kind": "load" }
            }
        }
    }
}
