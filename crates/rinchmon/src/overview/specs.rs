//! How each of the overview's graphs is drawn.

use super::frame::{
    CPU_STATES, DISK_SERIES, Head, MEMORY_BANDS, NET_SERIES, PRESSURE_SERIES, SWAP_SERIES,
    VRAM_BANDS,
};
use crate::graph::{GraphKind, GraphSpec, Palette, Scale, SeriesSpec, Unit};

/// The colours series take in turn when there is no fixed meaning to give
/// each one, such as a chip's temperatures.
const CYCLE: [Palette; 8] = [
    Palette::Blue,
    Palette::Orange,
    Palette::Teal,
    Palette::Grape,
    Palette::Lime,
    Palette::Red,
    Palette::Cyan,
    Palette::Pink,
];

/// A spec titled `title` with `labels` coloured `colours`, in order.
fn spec(
    title: &str,
    kind: GraphKind,
    scale: Scale,
    unit: Unit,
    labels: &[&str],
    colours: &[Palette],
) -> GraphSpec {
    GraphSpec {
        title: title.to_owned(),
        kind,
        scale,
        unit,
        series: labels
            .iter()
            .zip(colours.iter().cycle())
            .map(|(label, &colour)| SeriesSpec {
                label: (*label).to_owned(),
                colour,
            })
            .collect(),
    }
}

/// CPU time by state, stacked to 100%.
#[must_use]
pub fn cpu() -> GraphSpec {
    spec(
        "CPU",
        GraphKind::StackedArea,
        Scale::Fixed(100.0),
        Unit::Percent,
        &CPU_STATES,
        &[
            Palette::Blue,
            Palette::Cyan,
            Palette::Orange,
            Palette::Yellow,
            Palette::Red,
        ],
    )
}

/// Memory's bands, stacked to the RAM there is.
#[must_use]
pub fn memory() -> GraphSpec {
    spec(
        "Memory",
        GraphKind::StackedArea,
        Scale::Peak,
        Unit::Bytes,
        &MEMORY_BANDS,
        &[
            Palette::Blue,
            Palette::Cyan,
            Palette::Orange,
            Palette::Green,
        ],
    )
}

/// Swap and zram.
#[must_use]
pub fn swap() -> GraphSpec {
    spec(
        "Swap and zram",
        GraphKind::Line,
        Scale::Auto,
        Unit::Bytes,
        &SWAP_SERIES,
        &[Palette::Grape, Palette::Teal, Palette::Lime],
    )
}

/// Pressure on each resource.
#[must_use]
pub fn pressure() -> GraphSpec {
    spec(
        "Pressure (some, 10 s)",
        GraphKind::Line,
        Scale::Auto,
        Unit::Percent,
        &PRESSURE_SERIES,
        &[Palette::Blue, Palette::Green, Palette::Orange],
    )
}

/// A disk's reads and writes.
#[must_use]
pub fn disk(head: &Head) -> GraphSpec {
    spec(
        &head.title,
        GraphKind::Line,
        Scale::Auto,
        Unit::BytesPerSecond,
        &DISK_SERIES,
        &[Palette::Teal, Palette::Orange],
    )
}

/// An interface's traffic.
#[must_use]
pub fn interface(head: &Head) -> GraphSpec {
    spec(
        &head.title,
        GraphKind::Line,
        Scale::Auto,
        Unit::BytesPerSecond,
        &NET_SERIES,
        &[Palette::Teal, Palette::Orange],
    )
}

/// How busy a GPU is.
#[must_use]
pub fn gpu_busy() -> GraphSpec {
    spec(
        "Busy",
        GraphKind::Line,
        Scale::Fixed(100.0),
        Unit::Percent,
        &["Busy"],
        &[Palette::Blue],
    )
}

/// A GPU's VRAM, stacked to its size.
#[must_use]
pub fn gpu_vram() -> GraphSpec {
    spec(
        "VRAM",
        GraphKind::StackedArea,
        Scale::Peak,
        Unit::Bytes,
        &VRAM_BANDS,
        &[Palette::Blue, Palette::Green],
    )
}

/// A GPU's temperatures, one per label of its head.
#[must_use]
pub fn gpu_temperatures(head: &Head) -> GraphSpec {
    temperatures("Temperature", head)
}

/// The power a GPU draws.
#[must_use]
pub fn gpu_power() -> GraphSpec {
    spec(
        "Power",
        GraphKind::Line,
        Scale::Auto,
        Unit::Watts,
        &["Power"],
        &[Palette::Orange],
    )
}

/// A sensor chip's temperatures, one per label of its head.
#[must_use]
pub fn sensor(head: &Head) -> GraphSpec {
    temperatures(&head.title, head)
}

/// Temperatures titled `title`, one per label of `head`.
fn temperatures(title: &str, head: &Head) -> GraphSpec {
    let labels: Vec<&str> = head.labels.iter().map(String::as_str).collect();
    spec(
        title,
        GraphKind::Line,
        Scale::Auto,
        Unit::Celsius,
        &labels,
        &CYCLE,
    )
}
