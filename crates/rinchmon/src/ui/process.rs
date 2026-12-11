//! A process's history: its CPU, memory, storage I/O and threads over the
//! history kept, in a dialog opened from its row in an app tree.
//!
//! Opening a process asks the sampler for its history
//! ([`Demand::history_of`]); the sampler copies it into the frame and the
//! store, and the dialog graphs the store's. A process that ends keeps its
//! graphs, marked ended, until the dialog is closed, by its ✕ or Esc.
//!
//! [`Demand::history_of`]: rinchmon_probe::sampler::Demand::history_of

use std::fmt;

use rinch::prelude::*;
use rinch::reactive::Effect;
use rinchmon_probe::sampler::SharedDemand;

use super::Data;
use super::cards::auto_top;
use super::text::Why;
use crate::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Scale, Unit, plot};
use crate::process_graphs;
use crate::store::Store;

/// The least top of the I/O graph's scale, in bytes a second: an idle
/// process's graph stays flat rather than magnifying a few bytes.
const IO_LEAST: f64 = 64.0 * 1024.0;

/// What the disk I/O graph counts, as its title's tooltip says.
const IO_NOTE: &str = "Bytes the process caused to be read from and written to storage, \
                       a second. Reads served from the page cache are not counted.";

/// The least top of the memory graph's scale, in bytes.
const MEMORY_LEAST: f64 = 1024.0 * 1024.0;

/// The process the dialog shows, as its row named it when it was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Opening {
    /// Its pid and start time.
    pub(super) process: (u32, u64),
    /// Its row's name.
    pub(super) label: String,
}

/// Which process's history is open, shared by the trees and the dialog.
#[derive(Debug, Clone, Copy)]
pub(super) struct Open(Signal<Option<Opening>>);

impl Open {
    /// None open.
    pub(super) fn new() -> Self {
        Self(Signal::new(None))
    }

    /// Opens `process`'s history, named `label`.
    pub(super) fn open(self, process: (u32, u64), label: String) {
        self.0.set(Some(Opening { process, label }));
    }

    /// Closes the history.
    pub(super) fn close(self) {
        self.0.set(None);
    }

    /// Whether a history is open.
    pub(super) fn is_open(self) -> bool {
        self.0.with(Option::is_some)
    }

    /// The process open, if one is.
    fn process(self) -> Option<(u32, u64)> {
        self.0.with(|open| open.as_ref().map(|open| open.process))
    }

    /// Asks the sampler for the open process's history, and for none once
    /// it is closed, from now on.
    pub(super) fn ask(self, demand: SharedDemand) {
        Effect::new(move || {
            let process = self.process();
            demand.set(|demand| demand.history_of = process);
        });
    }
}

/// The dialog's title: the process's name and pid.
struct Title<'a>(Option<&'a Opening>);

impl fmt::Display for Title<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(open) => write!(f, "{} · pid {}", open.label, open.process.0),
            None => Ok(()),
        }
    }
}

/// The dialog's graphs, CPU, memory, disk I/O and threads, a point every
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

/// The history dialog, over the window while `open` names a process.
#[component]
pub(super) fn dialog(data: Data, open: Open) -> NodeHandle {
    let store = data.store;
    // A point spans several samples, as many as the history kept needs to
    // fit the points a graph draws.
    let per_point = process_graphs::shape(store.with(Store::capacity)).samples_per_point;
    // The store follows the process asked for a sample later: until then
    // it still holds the one before.
    let current = Memo::new(move || {
        let shown = store.with(|store| store.process.process);
        shown.is_some() && shown == open.process()
    });
    let ended = Memo::new(move || current.get() && store.with(|store| store.process.ended));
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
    // Esc closes it, wherever the focus is; the listener goes with it.
    on_app_key(move |key| {
        if key.key != "Escape" || !key.is_down() {
            return false;
        }
        open.close();
        true
    });

    rsx! {
        div {
            div { class: "rinchmon-scrim", onclick: move || open.close() }
            div {
                class: "rinchmon-dialog rinchmon-process", role: "dialog", "aria-labelledby": "rinchmon-process-title",
                header { class: "rinchmon-dialog-head rinchmon-process-head",
                    h2 { id: "rinchmon-process-title", class: "rinchmon-dialog-title", {move || open.0.with(|open| Title(open.as_ref()).to_string())} }
                    span {
                        class: "rinchmon-process-ended",
                        "data-ended": {move || if ended.get() { "true" } else { "false" }},
                        "ended"
                    }
                    button {
                        class: "rinchmon-process-close", title: "Close (Esc)", "aria-label": "Close",
                        onclick: move || open.close(),
                        "✕"
                    }
                }
                p {
                    class: "rinchmon-process-loading",
                    "data-current": {move || flag(current.get())},
                    "Loading history…"
                }
                div {
                    class: "rinchmon-dialog-body rinchmon-process-graphs",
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
}

#[cfg(test)]
mod tests {
    use super::{Opening, Title};

    #[test]
    fn the_title_names_the_process_and_its_pid() {
        let open = Opening {
            process: (4_242, 77),
            label: "firefox".to_owned(),
        };
        assert_eq!(Title(Some(&open)).to_string(), "firefox · pid 4242");
        assert_eq!(Title(None).to_string(), "");
    }
}
