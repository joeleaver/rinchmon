//! The Load panel: how many threads are using a CPU, waiting for one, and
//! waiting for I/O, against the threads the CPUs can run; whether they fit;
//! its history; and the app tree's slot (filled by a later card).

use std::fmt;

use rinch::prelude::*;
use rinchmon_probe::load_figures::Verdict;

use super::Data;
use super::apptree::{self, TreeFilter, TreeKind};
use super::cards::{Legend, legend};
use super::text::{Left, Number, Segment, Why};

use crate::frame::{Frame, LoadNow, Reading};
use crate::graph::{BiggestBy, Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot};

/// How far past the threads the CPUs can run the bar's scale reaches, so
/// overload shows past the capacity line.
const HEADROOM: f64 = 1.25;

/// The verdict as the panel writes it: `3.3 over capacity`, `13.5 free`;
/// nothing when it is not known. The second field is whether it counts the
/// threads waiting for a CPU: where the kernel does not count them, it
/// weighs using alone, and says so.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Says(Option<Verdict>, bool);

impl fmt::Display for Says {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.verdict(f)?;
        if self.0.is_some() && !self.1 {
            f.write_str(", waiting not counted")?;
        }
        Ok(())
    }
}

impl Says {
    /// The verdict alone.
    fn verdict(self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            // To the nearest tenth, but never 0.0: being over at all shows
            // as at least 0.1.
            Some(Verdict::OverCapacity(over)) => {
                write!(f, "{:.1} over capacity", over.max(SMALLEST_SHOWN))
            }
            Some(Verdict::Free(free)) => write!(f, "{free:.1} free"),
            None => Ok(()),
        }
    }
}

/// The least overage the verdict writes, which `{:.1}` shows as 0.1.
const SMALLEST_SHOWN: f32 = 0.05;

/// The class of the verdict: only being over capacity stands out.
fn verdict_class(verdict: Option<Verdict>) -> &'static str {
    match verdict {
        Some(Verdict::OverCapacity(_)) => "rinchmon-readout-note rinchmon-verdict",
        _ => "rinchmon-readout-note",
    }
}

/// The Load panel.
#[component]
pub(super) fn panel(data: Data) -> NodeHandle {
    let latest = data.latest;
    let now = Memo::new(move || latest.with(Frame::load));
    let part = move |of: fn(&LoadNow) -> Reading| Memo::new(move || of(&now.get()));
    let using = part(|load| load.using);
    let waiting = part(|load| load.waiting);
    let io = part(|load| load.io);
    let cores = Memo::new(move || now.get().capacity.ok().map(f64::from));
    let total = Memo::new(move || {
        now.get()
            .figures
            .ok()
            .map(|figures| f64::from(figures.total()))
    });
    let why = Memo::new(move || now.get().figures.err().flatten());
    let verdict = Memo::new(move || now.get().figures.ok().map(|figures| figures.verdict()));
    let counts_waiting = Memo::new(move || {
        now.get()
            .figures
            .is_ok_and(|figures| figures.waiting.is_some())
    });
    let scale = Memo::new(move || cores.get().map(|cores| cores * HEADROOM));
    let share = move |part: Reading| match (part, scale.get()) {
        (Ok(part), Some(scale)) if scale > 0.0 => Some(part / scale),
        _ => None,
    };
    let store = data.store;
    let top = Memo::new(move || {
        let peak = store.with(|store| Graphed::Load.stacked_peak(store));
        peak.max(cores.get().unwrap_or(1.0) * HEADROOM)
    });
    let spec = PlotSpec {
        graphed: Graphed::Load,
        kind: PlotKind::Stacked,
        series: vec![
            PlotSeries::new("Using CPU", Colour::LoadUsing),
            PlotSeries::new("Waiting for CPU", Colour::LoadWaiting),
            PlotSeries::new("Waiting for I/O", Colour::LoadIo),
        ],
        unit: Unit::Plain,
        floor: 0.0,
        total: "All".to_owned(),
        wide: true,
        capped: true,
        interval: data.interval,
        biggest: Some(BiggestBy::Using),
    };
    let rows = vec![
        Legend::new("Using CPU", Colour::LoadUsing, using),
        Legend::new("Waiting for CPU", Colour::LoadWaiting, waiting),
        Legend::new("Waiting for I/O", Colour::LoadIo, io),
    ];

    let filter = TreeFilter::new(TreeKind::Load);
    let (field, keys) = apptree::filter_field(filter, __scope);

    rsx! {
        section { class: "rinchmon-panel", "data-area": "load", tabindex: "-1", onkeydown: keys,
            header { class: "rinchmon-panel-head",
                h2 { class: "rinchmon-panel-title", "Load" }
                {field}
                {apptree::mode_switch(__scope, TreeKind::Load)}
            }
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
                                class: {move || verdict_class(verdict.get())},
                                {move || Says(verdict.get(), counts_waiting.get())}
                            }
                        }
                        div { class: "rinchmon-capbar",
                            div { class: "rinchmon-seg", style: {move || Segment(share(using.get()), Colour::LoadUsing.css())} }
                            div { class: "rinchmon-seg", style: {move || Segment(share(waiting.get()), Colour::LoadWaiting.css())} }
                            div { class: "rinchmon-seg", style: {move || Segment(share(io.get()), Colour::LoadIo.css())} }
                            div { class: "rinchmon-capbar-line", style: {move || Left(share(cores.get().ok_or(None)))} }
                        }
                        {legend(__scope, rows)}
                    }
                    {plot(__scope, &spec, store, top, Memo::new(move || cores.get()))}
                }
                {apptree::tree(__scope, data, TreeKind::Load, filter)}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rinchmon_probe::load_figures::{LoadFigures, Verdict};

    use super::{Says, verdict_class};

    #[test]
    fn the_verdict_says_over_or_free() {
        assert_eq!(
            Says(Some(Verdict::OverCapacity(3.26)), true).to_string(),
            "3.3 over capacity"
        );
        // An overage computed in f32 lands just off its tenth: 4 CPUs all
        // busy and 0.3 waiting is 0.3000002 over, and reads 0.3.
        let computed = LoadFigures::new(1.0, 4, Some(0.3), 0).verdict();
        assert_eq!(Says(Some(computed), true).to_string(), "0.3 over capacity");
        assert_eq!(
            Says(Some(Verdict::OverCapacity(0.01)), true).to_string(),
            "0.1 over capacity"
        );
        assert_eq!(
            Says(Some(Verdict::Free(13.46)), true).to_string(),
            "13.5 free"
        );
        assert_eq!(
            Says(Some(Verdict::Free(1.0)), false).to_string(),
            "1.0 free, waiting not counted"
        );
        assert_eq!(Says(None, true).to_string(), "");
        assert_eq!(Says(None, false).to_string(), "");
        assert!(verdict_class(Some(Verdict::OverCapacity(1.0))).contains("rinchmon-verdict"));
        assert!(!verdict_class(Some(Verdict::Free(1.0))).contains("rinchmon-verdict"));
    }
}
