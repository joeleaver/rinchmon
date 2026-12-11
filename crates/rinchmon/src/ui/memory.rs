//! The Memory panel: what programs, the zram store and the page cache hold
//! of the RAM there is, swap by device, their history, and the app tree's
//! slot (filled by a later card).

use std::fmt;

use rinch::prelude::*;

use super::Data;
use super::apptree::{self, TreeFilter, TreeKind};
use super::cards::{Legend, heads, legend};
use super::text::{Segment, Why, Width, share};
use rinchmon_probe::Unavailable;

use crate::frame::{Frame, MemorySplit, bytes};
use crate::graph::{BiggestBy, Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Scale, Unit, plot};

/// A size in GiB with one decimal, as the panel's figure writes it.
struct Gib(Option<f64>);

impl fmt::Display for Gib {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(size) => write!(f, "{:.1}", size / f64::from(1_u32 << 30)),
            None => f.write_str("–"),
        }
    }
}

/// The panel's verdict: how much is swapped out, when anything is.
struct Swapped(Option<f64>);

impl fmt::Display for Swapped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(used) if used > 0.0 => write!(f, "{} swapped out", Unit::Bytes.show(used)),
            _ => Ok(()),
        }
    }
}

/// One swap device's part of the swap bar: as wide as its share of all
/// swap, filled as far as it is used, in zram's colour or a file's.
#[component]
fn swap_part(latest: Signal<Frame>, key: String, all: Memo<Option<f64>>) -> NodeHandle {
    let title = key.clone();
    let swap = Memo::new(move || {
        latest.with(|frame| {
            if frame.swaps.why.is_some() {
                return None;
            }
            let swap = &frame.swaps.find(&key)?.values;
            Some((bytes(swap.used), bytes(swap.size), swap.zram))
        })
    });
    rsx! {
        div {
            class: "rinchmon-capbar-part",
            title: {title.clone()},
            style: {move || Width(share(swap.get().map(|(_, size, _)| size), all.get()))},
            div {
                class: "rinchmon-seg",
                style: {move || {
                    let swap = swap.get();
                    let colour = if swap.is_some_and(|(_, _, zram)| zram) { Colour::Swap } else { Colour::SwapFile };
                    Segment(share(swap.map(|(used, _, _)| used), swap.map(|(_, size, _)| size)), colour.css())
                }},
            }
        }
    }
}

/// How much of a swap device is used, of its size: `15.1 GiB of 15.2 GiB`.
struct UsedOf(Option<(f64, f64)>);

impl fmt::Display for UsedOf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some((used, size)) => write!(
                f,
                "{} of {}",
                Unit::Bytes.show(used),
                Unit::Bytes.show(size)
            ),
            None => f.write_str("–"),
        }
    }
}

/// One swap device's legend entry: zram, or the device's path, and how
/// much of it is used; the path is its tooltip.
#[component]
fn swap_entry(latest: Signal<Frame>, key: String) -> NodeHandle {
    let title = key.clone();
    let swap = Memo::new(move || {
        latest.with(|frame| {
            if frame.swaps.why.is_some() {
                return None;
            }
            let swap = &frame.swaps.find(&key)?.values;
            Some((bytes(swap.used), bytes(swap.size), swap.zram))
        })
    });
    let zram = swap.get().is_some_and(|(_, _, zram)| zram);
    let (label, colour) = if zram {
        ("zram".to_owned(), Colour::Swap)
    } else {
        (title.clone(), Colour::SwapFile)
    };
    rsx! {
        li { class: "rinchmon-legend-item", title: {title.clone()},
            span { class: "rinchmon-swatch", style: {colour.background()} }
            span { class: "rinchmon-legend-label", {label.clone()} }
            span { class: "rinchmon-legend-value", {move || UsedOf(swap.get().map(|(used, size, _)| (used, size)))} }
        }
    }
}

/// How memory splits now, or why that is not known.
type Split = Result<MemorySplit, Option<Unavailable>>;

/// The legend under the memory bar: each part, or a dash with the reason.
fn legend_rows(latest: Signal<Frame>, split: Memo<Split>) -> Vec<Legend> {
    let reading = move |of: fn(MemorySplit) -> u64| {
        Memo::new(move || split.get().map(|split| bytes(of(split))))
    };
    // zram's own failure leaves the rest of memory known.
    let zram_store = Memo::new(move || {
        latest.with(|frame| match frame.zram {
            Err(reason) => Err(Some(reason)),
            Ok(_) => split.get().map(|split| bytes(split.zram)),
        })
    });
    vec![
        Legend::of(
            "Programs",
            Colour::MemUsed,
            reading(|split| split.programs),
            Unit::Bytes,
        ),
        Legend::of("zram store", Colour::MemZram, zram_store, Unit::Bytes)
            .shown_while(Memo::new(move || latest.with(Frame::has_zram))),
        Legend::of(
            "Cache",
            Colour::MemCache,
            reading(|split| split.cache),
            Unit::Bytes,
        ),
        Legend::of(
            "Free",
            Colour::MemFree,
            reading(|split| split.free),
            Unit::Bytes,
        ),
    ]
}

/// The swap bar, split by device, each part as wide as its share of all
/// swap; and a legend of each device's use against its size. Left out
/// when there is known to be no swap.
#[component]
fn swap_meter(latest: Signal<Frame>, swap_size: Memo<Option<f64>>) -> NodeHandle {
    let devices = heads(latest, |frame| &frame.swaps);
    let shown = Memo::new(move || latest.with(Frame::has_swap));
    rsx! {
        div {
            style: {move || if shown.get() { "" } else { "display: none" }},
            div { class: "rinchmon-capbar", "data-kind": "swap",
                for device in devices.get() {
                    div { key: device.key.clone(), class: "rinchmon-slot", {swap_part(__scope, latest, device.key.clone(), swap_size)} }
                }
            }
            ul { class: "rinchmon-legend", "data-kind": "swap",
                for device in devices.get() {
                    div { key: device.key.clone(), class: "rinchmon-slot", {swap_entry(__scope, latest, device.key.clone())} }
                }
            }
        }
    }
}

/// The Memory panel.
#[component]
pub(super) fn panel(data: Data) -> NodeHandle {
    let latest = data.latest;
    let store = data.store;
    let split = Memo::new(move || {
        latest.with(|frame| frame.memory_split().ok_or_else(|| frame.memory.err()))
    });
    let part = move |of: fn(MemorySplit) -> u64| {
        Memo::new(move || split.get().ok().map(|split| bytes(of(split))))
    };
    let why = Memo::new(move || split.get().err().flatten());
    let programs = part(|split| split.programs);
    let zram = part(|split| split.zram);
    let cache = part(|split| split.cache);
    let used = part(MemorySplit::used);
    let total = part(|split| split.total);
    let swap = Memo::new(move || latest.with(Frame::swap_total));
    let swap_used = Memo::new(move || swap.get().map(|(used, _)| bytes(used)));
    let swap_size = Memo::new(move || swap.get().map(|(_, size)| bytes(size)));
    let top = Memo::new(move || {
        let peak = store.with(|store| Graphed::Memory.stacked_peak(store));
        Scale::Peak.top(peak, Unit::Bytes)
    });
    let spec = PlotSpec {
        graphed: Graphed::Memory,
        kind: PlotKind::Stacked,
        series: vec![
            PlotSeries::new("Programs", Colour::MemUsed),
            PlotSeries::new("zram store", Colour::MemZram),
            PlotSeries::new("Cache", Colour::MemCache),
            PlotSeries::hidden(""),
            PlotSeries::new("Swapped out", Colour::Swap),
        ],
        unit: Unit::Bytes,
        wide: true,
        capped: true,
        interval: data.interval,
        biggest: Some(BiggestBy::Ram),
        ..PlotSpec::default()
    };
    let rows = legend_rows(latest, split);

    let filter = TreeFilter::new(TreeKind::Memory);
    let (field, keys) = apptree::filter_field(filter, __scope);

    rsx! {
        section { class: "rinchmon-panel", "data-area": "mem", tabindex: "-1", onkeydown: keys,
            header { class: "rinchmon-panel-head",
                h2 { class: "rinchmon-panel-title", "Memory" }
                {field}
                {apptree::mode_switch(__scope, TreeKind::Memory)}
            }
            div { class: "rinchmon-panel-body",
                div { class: "rinchmon-wide-top",
                    div { class: "rinchmon-wide-summary",
                        div { class: "rinchmon-readout",
                            span { class: "rinchmon-figure", title: {move || Why(why.get())}, {move || Gib(used.get())} }
                            span { class: "rinchmon-unit", "of " {move || Gib(total.get())} " GiB in use" }
                            span { class: "rinchmon-readout-note rinchmon-verdict", {move || Swapped(swap_used.get())} }
                        }
                        div { class: "rinchmon-capbar",
                            div { class: "rinchmon-seg", style: {move || Segment(share(programs.get(), total.get()), Colour::MemUsed.css())} }
                            div { class: "rinchmon-seg", style: {move || Segment(share(zram.get(), total.get()), Colour::MemZram.css())} }
                            div { class: "rinchmon-seg", style: {move || Segment(share(cache.get(), total.get()), Colour::MemCache.css())} }
                        }
                        {legend(__scope, rows)}
                        {swap_meter(__scope, latest, swap_size)}
                    }
                    {plot(__scope, &spec, store, top, Memo::new(move || total.get()))}
                }
                {apptree::tree(__scope, data, TreeKind::Memory, filter)}
            }
        }
    }
}
