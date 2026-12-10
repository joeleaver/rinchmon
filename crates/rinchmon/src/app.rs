//! The rinchmon window and what it shows.

use rinch::prelude::*;

use crate::demo::{DEMO_MEMORY_TOTAL, DemoSource};
use crate::graph::{Graph, GraphKind, GraphSpec, Palette, Samples, Scale, SeriesSpec, Unit};

/// The window's title.
pub const TITLE: &str = "rinchmon";

/// The window's Wayland app id (and X11 `WM_CLASS`), which ties it to its
/// `.desktop` entry and icon: reverse-DNS, as the desktop entry spec asks,
/// and the name that entry will ship under. Set explicitly so it does not
/// follow the executable's name.
pub const APP_ID: &str = "io.github.joeleaver.rinchmon";

/// How many samples each graph keeps: two minutes at one a second.
pub const HISTORY_CAPACITY: usize = 120;

/// How often a sample is taken, in milliseconds.
pub const SAMPLE_PERIOD_MS: u32 = 1000;

/// The window rinchmon opens.
#[must_use]
pub fn window_props() -> WindowProps {
    WindowProps {
        title: TITLE.to_owned(),
        app_id: Some(APP_ID.to_owned()),
        width: 960,
        height: 640,
        ..WindowProps::default()
    }
}

/// The CPU graph: each CPU's busy time.
fn cpu_spec() -> GraphSpec {
    let colours = [
        Palette::Blue,
        Palette::Teal,
        Palette::Orange,
        Palette::Grape,
    ];
    GraphSpec {
        title: "CPU".to_owned(),
        kind: GraphKind::Line,
        scale: Scale::Fixed(100.0),
        unit: Unit::Percent,
        series: colours
            .iter()
            .enumerate()
            .map(|(cpu, &colour)| SeriesSpec {
                label: format!("CPU {cpu}"),
                colour,
            })
            .collect(),
    }
}

/// The memory graph: used, cache and free, stacked to the total.
fn memory_spec() -> GraphSpec {
    GraphSpec {
        title: "Memory".to_owned(),
        kind: GraphKind::StackedArea,
        scale: Scale::Fixed(DEMO_MEMORY_TOTAL),
        unit: Unit::Bytes,
        series: vec![
            series("Used", Palette::Blue),
            series("Cache", Palette::Cyan),
            series("Free", Palette::Green),
        ],
    }
}

/// The network graph: received and sent, on an automatic scale.
fn network_spec() -> GraphSpec {
    GraphSpec {
        title: "Network".to_owned(),
        kind: GraphKind::Line,
        scale: Scale::Auto,
        unit: Unit::BytesPerSecond,
        series: vec![
            series("Received", Palette::Teal),
            series("Sent", Palette::Orange),
        ],
    }
}

/// A series called `label`.
fn series(label: &str, colour: Palette) -> SeriesSpec {
    SeriesSpec {
        label: label.to_owned(),
        colour,
    }
}

/// Appends one sample to a graph's samples.
#[expect(
    clippy::expect_used,
    reason = "every graph's samples are made with the width of the demo array fed to it, so a \
              mismatch is a bug in this file"
)]
fn feed(samples: Signal<Samples>, values: &[f64]) {
    samples.update(|samples| {
        samples
            .push(values)
            .expect("a graph's samples are as wide as its values");
    });
}

/// The window's content: graphs of the made-up [`DemoSource`], half full at
/// once and then one sample every [`SAMPLE_PERIOD_MS`].
#[component]
pub fn root() -> NodeHandle {
    let (cpu, memory, network) = (cpu_spec(), memory_spec(), network_spec());
    let cpu_samples = Signal::new(Samples::new(cpu.series.len(), HISTORY_CAPACITY));
    let memory_samples = Signal::new(Samples::new(memory.series.len(), HISTORY_CAPACITY));
    let network_samples = Signal::new(Samples::new(network.series.len(), HISTORY_CAPACITY));

    let mut source = DemoSource::new();
    let mut take_sample = move || {
        let sample = source.sample();
        feed(cpu_samples, &sample.cpu);
        feed(memory_samples, &sample.memory);
        feed(network_samples, &sample.network);
    };
    for _ in 0..HISTORY_CAPACITY / 2 {
        take_sample();
    }
    // Armed during this render, so it stops when the window's content goes.
    set_interval(SAMPLE_PERIOD_MS, take_sample);

    rsx! {
        div {
            class: "rinchmon",
            style: "height: 100%; padding: 12px; box-sizing: border-box; \
                    background: var(--rinch-color-body); color: var(--rinch-color-text)",
            div { style: "display: grid; grid-template-columns: 1fr 1fr; gap: 12px",
                Graph { spec: cpu, samples: cpu_samples }
                Graph { spec: memory, samples: memory_samples }
                Graph { spec: network, samples: network_samples }
            }
        }
    }
}
