//! The detail's History section: the process's CPU, memory, storage I/O
//! and threads over the history kept.
//!
//! Opening a process asks the sampler for its history
//! ([`Demand::history_of`]); the sampler copies it into the frame and the
//! store, and the section graphs the store's. A process that ends keeps its
//! graphs until the dialog is closed.
//!
//! [`Demand::history_of`]: rinchmon_probe::sampler::Demand::history_of

use rinch::prelude::*;

use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Scale, Unit, plot};
use crate::process_graphs;
use crate::store::Store;
use crate::ui::Data;
use crate::ui::cards::auto_top;
use crate::ui::text::Why;

/// The least top of the I/O graph's scale, in bytes a second: an idle
/// process's graph stays flat rather than magnifying a few bytes.
const IO_LEAST: f64 = 64.0 * 1024.0;

/// What the disk I/O graph counts, as its title's tooltip says.
const IO_NOTE: &str = "Bytes the process caused to be read from and written to storage, \
                       a second. Reads served from the page cache are not counted.";

/// The least top of the memory graph's scale, in bytes.
const MEMORY_LEAST: f64 = 1024.0 * 1024.0;

/// The section's graphs, CPU, memory, disk I/O and threads, a point every
/// `interval` seconds.
fn specs(interval: f64) -> [PlotSpec; 4] {
    let using = PlotSpec {
        graphed: Graphed::ProcessUsing,
        series: vec![PlotSeries::new("Using CPU", Colour::LoadUsing)],
        unit: Unit::Plain,
        interval,
        ..PlotSpec::default()
    };
    let memory = PlotSpec {
        graphed: Graphed::ProcessMemory,
        kind: PlotKind::Stacked,
        series: vec![
            PlotSeries::new("RAM", Colour::MemUsed),
            PlotSeries::new("Swap", Colour::Swap),
        ],
        unit: Unit::Bytes,
        total: "Both".to_owned(),
        interval,
        ..PlotSpec::default()
    };
    let io = PlotSpec {
        graphed: Graphed::ProcessIo,
        series: vec![
            PlotSeries::new("Read", Colour::IoRead),
            PlotSeries::new("Write", Colour::IoWrite),
        ],
        unit: Unit::BytesPerSecond,
        interval,
        ..PlotSpec::default()
    };
    let threads = PlotSpec {
        graphed: Graphed::ProcessThreads,
        series: vec![PlotSeries::new("Threads", Colour::LoadWaiting)],
        unit: Unit::Plain,
        interval,
        ..PlotSpec::default()
    };
    [using, memory, io, threads]
}

/// The graphs, shown once `current`, the store following the process open;
/// until then, a note that they are loading.
#[component]
pub(super) fn graphs(data: Data, current: Memo<bool>) -> NodeHandle {
    let store = data.store;
    // A point spans several samples, as many as the history kept needs to
    // fit the points a graph draws.
    let per_point = process_graphs::shape(store.with(Store::capacity)).samples_per_point;
    let [using, memory, io, threads] = specs(data.interval * f64::from(per_point));
    let using_top = auto_top(store, Graphed::ProcessUsing, Unit::Plain, 1.0);
    let memory_top = Memo::new(move || {
        let peak = store.with(|store| Graphed::ProcessMemory.stacked_peak(store));
        Scale::Auto.top(peak.max(MEMORY_LEAST), Unit::Bytes)
    });
    let io_top = auto_top(store, Graphed::ProcessIo, Unit::BytesPerSecond, IO_LEAST);
    let threads_top = auto_top(store, Graphed::ProcessThreads, Unit::Plain, 1.0);
    let none = || Memo::new(|| None);
    let unread = Memo::new(move || store.with(|store| store.process.unread));
    let flag = |yes: bool| if yes { "true" } else { "false" };

    rsx! {
        div { class: "rinchmon-detail-history",
            p {
                class: "rinchmon-process-loading",
                "data-current": {move || flag(current.get())},
                "Loading history…"
            }
            div {
                class: "rinchmon-process-graphs",
                "data-current": {move || flag(current.get())},
                div { class: "rinchmon-process-graph",
                    h3 { class: "rinchmon-process-graph-title", "CPU, in threads" }
                    {plot(__scope, &using, store, using_top, none())}
                }
                div {
                    class: "rinchmon-process-graph",
                    "data-unavailable": {move || flag(unread.get().memory.is_some())},
                    h3 { class: "rinchmon-process-graph-title", "Memory, proportional" }
                    {plot(__scope, &memory, store, memory_top, none())}
                    p { class: "rinchmon-process-unavailable", {move || Why(unread.get().memory)} }
                }
                div {
                    class: "rinchmon-process-graph",
                    "data-unavailable": {move || flag(unread.get().io.is_some())},
                    h3 { class: "rinchmon-process-graph-title", title: IO_NOTE, "Disk I/O" }
                    {plot(__scope, &io, store, io_top, none())}
                    p { class: "rinchmon-process-unavailable", {move || Why(unread.get().io)} }
                }
                div { class: "rinchmon-process-graph",
                    h3 { class: "rinchmon-process-graph-title", "Threads" }
                    {plot(__scope, &threads, store, threads_top, none())}
                }
            }
        }
    }
}
