//! The overview's lists: the cores, and the sections of disks, interfaces,
//! GPUs and sensor chips, each made from the items the frames name.

use std::fmt;

use rinch::prelude::*;
use rinchmon_probe::Unavailable;

use super::Why;
use super::feed::Feed;
use super::frame::{Frame, Head, Item};
use super::live::Live;
use super::specs;
use crate::app::HISTORY_CAPACITY;
use crate::graph::{GraphSpec, Unit};

/// The items of one section, and why their collector failed if it did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    /// The items, in the collector's order. Kept through a failure, so
    /// their graphs stay and show the gap.
    pub heads: Vec<Head>,
    /// Why the collector failed at the last read; `None` when it did not.
    pub why: Option<Unavailable>,
}

impl List {
    /// Whether the list already says what `now` does.
    fn holds<'a>(&self, now: &Result<impl Iterator<Item = &'a Head> + Clone, Unavailable>) -> bool {
        match now {
            Ok(heads) => self.why.is_none() && self.heads.iter().eq(heads.clone()),
            Err(reason) => self.why == Some(*reason),
        }
    }
}

/// Every list the overview keeps, updated from each frame only when an item
/// comes or goes or a collector fails or recovers.
#[derive(Debug, Clone, Copy)]
pub struct Lists {
    /// The CPU cores' numbers.
    pub cores: Signal<Vec<u32>>,
    /// The whole disks.
    pub disks: Signal<List>,
    /// The physical interfaces.
    pub interfaces: Signal<List>,
    /// The GPUs.
    pub gpus: Signal<List>,
    /// The sensor chips, but the GPUs' own.
    pub sensors: Signal<List>,
}

impl Default for Lists {
    /// Empty lists, until the first frame.
    fn default() -> Self {
        Self {
            cores: Signal::new(Vec::new()),
            disks: Signal::new(List::default()),
            interfaces: Signal::new(List::default()),
            gpus: Signal::new(List::default()),
            sensors: Signal::new(List::default()),
        }
    }
}

impl Lists {
    /// Brings every list up to `frame`, writing only those that change.
    pub fn sync(self, frame: &Frame) {
        if let Ok(cores) = &frame.cores {
            let ids = cores.iter().map(|core| core.id);
            if !untracked(|| self.cores.with(|now| now.iter().copied().eq(ids.clone()))) {
                self.cores.set(ids.collect());
            }
        }
        sync_list(self.disks, heads(&frame.disks));
        sync_list(self.interfaces, heads(&frame.interfaces));
        sync_list(
            self.gpus,
            frame
                .gpus
                .as_ref()
                .map(|gpus| gpus.iter().map(|gpu| &gpu.head))
                .map_err(|reason| *reason),
        );
        if let Some(sensors) = &frame.sensors {
            sync_list(self.sensors, heads(sensors));
        }
    }
}

/// The heads of `items`.
fn heads(
    items: &Result<Vec<Item>, Unavailable>,
) -> Result<impl Iterator<Item = &Head> + Clone, Unavailable> {
    items
        .as_ref()
        .map(|items| items.iter().map(|item| &item.head))
        .map_err(|reason| *reason)
}

/// Writes `now` to `list` if it says something else.
fn sync_list<'a>(
    list: Signal<List>,
    now: Result<impl Iterator<Item = &'a Head> + Clone, Unavailable>,
) {
    if untracked(|| list.with(|list| list.holds(&now))) {
        return;
    }
    list.update(|list| match now {
        Ok(heads) => {
            list.why = None;
            list.heads = heads.cloned().collect();
        }
        Err(reason) => list.why = Some(reason),
    });
}

/// A section's heading, with a dash whose tooltip says why when its
/// collector failed, and "none" when it found nothing.
#[component]
fn SectionTitle(
    #[doc = "The heading."] title: String,
    #[doc = "The section's items."] list: Signal<List>,
) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-section-title", style: "font-weight: 600; margin-bottom: 8px",
            {title.clone()}
            span {
                class: "rinchmon-section-note",
                style: "margin-left: 8px; font-weight: 400; color: var(--rinch-color-dimmed)",
                title: {move || Why(list.with(|list| list.why))},
                {move || list.with(Note::of)}
            }
        }
    }
}

/// What a section's heading adds about its list.
enum Note {
    /// Nothing: there are items and they are current.
    Nothing,
    /// The collector failed: a dash.
    Failed,
    /// The collector found nothing.
    Empty,
}

impl Note {
    /// The note for `list`.
    fn of(list: &List) -> Self {
        if list.why.is_some() {
            Self::Failed
        } else if list.heads.is_empty() {
            Self::Empty
        } else {
            Self::Nothing
        }
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Nothing => "",
            Self::Failed => "–",
            Self::Empty => "none",
        })
    }
}

/// Which items a section shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    /// The whole disks.
    #[default]
    Disks,
    /// The physical interfaces.
    Interfaces,
    /// The sensor chips.
    Sensors,
}

impl Kind {
    /// The section's heading.
    fn title(self) -> &'static str {
        match self {
            Self::Disks => "Disks",
            Self::Interfaces => "Network",
            Self::Sensors => "Sensors",
        }
    }

    /// The section's class.
    fn class(self) -> &'static str {
        match self {
            Self::Disks => "rinchmon-disks",
            Self::Interfaces => "rinchmon-interfaces",
            Self::Sensors => "rinchmon-sensors",
        }
    }

    /// How an item's graph is drawn.
    fn spec(self, head: &Head) -> GraphSpec {
        match self {
            Self::Disks => specs::disk(head),
            Self::Interfaces => specs::interface(head),
            Self::Sensors => specs::sensor(head),
        }
    }

    /// Which row of each frame an item's graph draws.
    fn feed(self, head: &Head) -> Feed {
        let key = head.key.clone();
        match self {
            Self::Disks => Feed::Disk(key),
            Self::Interfaces => Feed::Interface(key),
            Self::Sensors => Feed::Sensor(key),
        }
    }
}

/// A section of one graph per item of `list`.
#[component]
pub fn ItemSection(
    #[doc = "Which items it shows."] kind: Kind,
    #[doc = "The items."] list: Signal<List>,
    #[doc = "The latest frame."] frame: Signal<Option<Frame>>,
    #[doc = "How many samples each graph keeps."] capacity: usize,
) -> NodeHandle {
    rsx! {
        div { class: {kind.class()},
            SectionTitle { title: kind.title(), list: list }
            div { style: "display: grid; grid-template-columns: 1fr 1fr; gap: 12px",
                for head in list.with(|list| list.heads.clone()) {
                    div { key: head.signature(),
                        Live { spec: kind.spec(&head), feed: kind.feed(&head), frame: frame, capacity: capacity }
                    }
                }
            }
        }
    }
}

/// The GPUs: four graphs each.
#[component]
pub fn GpuSection(
    #[doc = "The GPUs."] list: Signal<List>,
    #[doc = "The latest frame."] frame: Signal<Option<Frame>>,
) -> NodeHandle {
    rsx! {
        div { class: "rinchmon-gpus",
            SectionTitle { title: "GPUs", list: list }
            for head in list.with(|list| list.heads.clone()) {
                div { key: head.signature(), class: "rinchmon-gpu", style: "margin-bottom: 12px",
                    div { class: "rinchmon-gpu-title", style: "margin-bottom: 6px", {head.title.clone()} }
                    div { style: "display: grid; grid-template-columns: 1fr 1fr; gap: 12px",
                        Live { spec: specs::gpu_busy(), feed: Feed::GpuBusy(head.key.clone()), frame: frame, capacity: HISTORY_CAPACITY }
                        Live { spec: specs::gpu_vram(), feed: Feed::GpuVram(head.key.clone()), frame: frame, capacity: HISTORY_CAPACITY }
                        Live { spec: specs::gpu_temperatures(&head), feed: Feed::GpuTemperatures(head.key.clone()), frame: frame, capacity: HISTORY_CAPACITY }
                        Live { spec: specs::gpu_power(), feed: Feed::GpuPower(head.key.clone()), frame: frame, capacity: HISTORY_CAPACITY }
                    }
                }
            }
        }
    }
}

/// Each core's busy share, as a strip of bars with the number in a tooltip.
#[component]
pub fn Cores(
    #[doc = "The latest frame."] frame: Signal<Option<Frame>>,
    #[doc = "The cores' numbers."] ids: Signal<Vec<u32>>,
) -> NodeHandle {
    rsx! {
        div {
            class: "rinchmon-cores",
            style: "display: flex; gap: 2px; height: 36px; padding: 4px; \
                    border: 1px solid var(--rinch-color-default-border); border-radius: 8px; \
                    background: var(--rinch-color-default)",
            title: {move || Why(frame.with(|frame| frame.as_ref().and_then(|frame| frame.cores.as_ref().err().copied())))},
            for id in ids.get() {
                div {
                    key: id,
                    class: "rinchmon-core",
                    style: "flex: 1; height: 100%; display: flex; flex-direction: column; \
                            justify-content: flex-end; background: var(--rinch-color-default-border)",
                    title: {move || CoreTitle { busy: busy(frame, id), id }},
                    div { style: {move || BarStyle(busy(frame, id))} }
                }
            }
        }
    }
}

/// Core `id`'s busy share in the latest frame, NaN when it has none.
fn busy(frame: Signal<Option<Frame>>, id: u32) -> f64 {
    frame.with(|frame| {
        frame
            .as_ref()
            .and_then(|frame| frame.cores.as_ref().ok())
            .and_then(|cores| cores.iter().find(|core| core.id == id))
            .map_or(f64::NAN, |core| core.busy)
    })
}

/// A core's tooltip: its number and busy share.
struct CoreTitle {
    /// Its busy share, in percent.
    busy: f64,
    /// Its number.
    id: u32,
}

impl fmt::Display for CoreTitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CPU {}: {}", self.id, Unit::Percent.show(self.busy))
    }
}

/// A core's bar, as tall as its busy share.
struct BarStyle(f64);

impl fmt::Display for BarStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let height = if self.0.is_finite() {
            self.0.clamp(0.0, 100.0)
        } else {
            0.0
        };
        write!(
            f,
            "height: {height:.1}%; background: var(--rinch-color-blue-6)"
        )
    }
}
