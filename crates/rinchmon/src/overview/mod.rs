//! The overview: every collector's graphs on one scrolling page, fed live by
//! the probe's [`Sampler`].
//!
//! The sampler runs on its own thread. Its callback maps each sample to an
//! owned [`Frame`] there ([`Frame::from_sample`]) and sends it to the UI
//! thread through the `frame` signal; each graph ([`Live`]) picks its row
//! from the frame and appends it to its own fixed-size samples. The lists of
//! disks, interfaces, GPUs and sensor chips are kept apart from the values
//! and change only when an item comes or goes, so a graph is made once per
//! item, not once per sample.
//!
//! Each frame is a few small allocations a second, freed when the next one
//! replaces it: churn, not growth.

pub mod feed;
pub mod frame;
pub mod live;
pub mod sections;
pub mod specs;
#[cfg(test)]
mod tests;

use std::fmt;

use rinch::prelude::*;
use rinch::reactive::{Effect, on_cleanup};
use rinchmon_probe::Source;
use rinchmon_probe::Unavailable;
use rinchmon_probe::sampler::{Config, Sampler};

pub use feed::{Feed, Pick};
pub use frame::{Core, Frame, GpuItem, Head, Item, MemorySummary, Row};
pub use live::Live;

use crate::app::HISTORY_CAPACITY;
use crate::graph::Unit;
use sections::{Cores, GpuSection, ItemSection, Kind, Lists};

/// How many sensor reads fill the time [`HISTORY_CAPACITY`] samples take, so
/// the sensor graphs cover the same span as the others: at least one.
#[must_use]
pub fn sensor_capacity(config: Config) -> usize {
    let span = config
        .interval
        .saturating_mul(u32::try_from(HISTORY_CAPACITY).unwrap_or(u32::MAX));
    if config.sensors_interval.is_zero() {
        return HISTORY_CAPACITY;
    }
    let reads = span.as_nanos().div_ceil(config.sensors_interval.as_nanos());
    usize::try_from(reads).unwrap_or(HISTORY_CAPACITY).max(1)
}

/// The overview of `source`, sampled as `config` says, from a sampler that
/// starts with it and stops when its content goes.
#[component]
pub fn overview(source: &Source, config: Config) -> NodeHandle {
    let frame: Signal<Option<Frame>> = Signal::new(None);
    let started = Sampler::start(source, config, move |sample| {
        frame.send(Some(Frame::from_sample(sample)));
    });
    let failure: Option<NodeHandle> = match started {
        Ok(sampler) => {
            // Stopped (and its thread joined) when this content's owner goes.
            // With no owner the sampler is dropped, and stopped, here.
            let _owned = on_cleanup(move || drop(sampler));
            None
        }
        Err(error) => {
            let message = format!("Sampling could not start: {error}");
            Some(rsx! {
                div { class: "rinchmon-failure", style: "color: var(--rinch-color-red-6)", {message} }
            })
        }
    };
    let lists = Lists::default();
    Effect::new(move || {
        frame.with(|frame| {
            if let Some(frame) = frame {
                lists.sync(frame);
            }
        });
    });
    let sensors_capacity = sensor_capacity(config);

    rsx! {
        div {
            class: "rinchmon",
            style: "height: 100%; overflow-y: auto; padding: 12px; box-sizing: border-box; \
                    display: flex; flex-direction: column; gap: 16px; \
                    background: var(--rinch-color-body); color: var(--rinch-color-text)",
            {failure}
            div { style: "display: grid; grid-template-columns: 1fr 1fr; gap: 12px",
                div { style: "display: flex; flex-direction: column; gap: 6px",
                    Live { spec: specs::cpu(), feed: Feed::Cpu, frame: frame, capacity: HISTORY_CAPACITY }
                    Cores { frame: frame, ids: lists.cores }
                }
                div { style: "display: flex; flex-direction: column; gap: 6px",
                    Live { spec: specs::memory(), feed: Feed::Memory, frame: frame, capacity: HISTORY_CAPACITY }
                    span {
                        class: "rinchmon-memory-summary",
                        style: "font-size: var(--rinch-font-size-sm); color: var(--rinch-color-dimmed)",
                        title: {move || Why(frame.with(|frame| frame.as_ref().and_then(|frame| frame.memory_summary.err())))},
                        {move || Summary(frame.with(|frame| frame.as_ref().map(|frame| frame.memory_summary)))}
                    }
                }
                Live { spec: specs::swap(), feed: Feed::Swap, frame: frame, capacity: HISTORY_CAPACITY }
                Live { spec: specs::pressure(), feed: Feed::Pressure, frame: frame, capacity: HISTORY_CAPACITY }
            }
            ItemSection {
                kind: Kind::Disks, list: lists.disks, frame: frame,
                capacity: HISTORY_CAPACITY,
            }
            ItemSection {
                kind: Kind::Interfaces, list: lists.interfaces, frame: frame,
                capacity: HISTORY_CAPACITY,
            }
            GpuSection { list: lists.gpus, frame: frame }
            ItemSection {
                kind: Kind::Sensors, list: lists.sensors, frame: frame,
                capacity: sensors_capacity,
            }
        }
    }
}

/// The memory facts beside the memory graph, or a dash.
struct Summary(Option<Result<MemorySummary, Unavailable>>);

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(Ok(summary)) => write!(
                f,
                "Available {} of {}",
                Unit::Bytes.show(bytes(summary.available)),
                Unit::Bytes.show(bytes(summary.total)),
            ),
            _ => f.write_str("Available –"),
        }
    }
}

/// A `title` tooltip saying why something is missing; nothing when it is
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Why(pub Option<Unavailable>);

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(reason) => write!(f, "Not available: {reason}"),
            None => Ok(()),
        }
    }
}

/// `bytes` as a value to write.
#[expect(
    clippy::cast_precision_loss,
    reason = "byte counts are far below f64's 2^53 exact range, and a label needs no more"
)]
fn bytes(bytes: u64) -> f64 {
    bytes as f64
}
