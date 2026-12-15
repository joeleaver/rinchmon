//! The GPU cards: one per GPU, up to four side by side, then a further row.

use std::fmt;
use std::rc::Rc;

use rinch::prelude::*;

use super::Data;
use super::cards::{Value, heads};
use super::gpu_vram::list;
use super::text::{Number, Room, Segment, Why, level, share};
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
    let asleep = read(|gpu| if gpu.asleep { Ok(1.0) } else { Err(None) });
    let of_clients = read(|gpu| {
        if gpu.busy_of_clients {
            Ok(1.0)
        } else {
            Err(None)
        }
    });
    let pace = Memo::new({
        let key = Rc::clone(&key);
        move || {
            latest.with(|frame: &Frame| {
                frame.gpus.find(&key).map_or(Pace::default(), |gpu| Pace {
                    every: gpu.values.read_every,
                    busy_every: gpu.values.busy_read_every,
                    age: gpu.values.age,
                    waiting: gpu.values.waiting,
                })
            })
        }
    });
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
                div { class: "rinchmon-gpu-columns",
                div { class: "rinchmon-gpu-main",
                div { class: "rinchmon-readout",
                    span {
                        class: "rinchmon-figure rinchmon-num",
                        style: {Room::of(Number(Some(100.0), 0)).to_string()},
                        title: {move || Why(busy.get().err().flatten())},
                        {move || Number(busy.get().ok(), 0)}
                    }
                    span { class: "rinchmon-unit", "%" }
                    span {
                        class: "rinchmon-readout-note",
                        title: {move || BusyAbout(of_clients.get().is_ok(), pace.get())},
                        {move || BusyNote(asleep.get().is_ok(), of_clients.get().is_ok(), pace.get())}
                    }
                }
                {plot(__scope, &spec, data.store, Memo::new(|| 100.0), Memo::new(|| None))}
                div { class: "rinchmon-meters",
                    {vram_meter(
                        __scope,
                        read(|gpu| gpu.vram.map(|(used, _)| bytes(used))),
                        read(|gpu| gpu.vram.map(|(_, size)| bytes(size))),
                    )}
                    {clock_line(__scope, read(|gpu| gpu.clock))}
                    {power_meter(__scope, read(|gpu| gpu.power), read(|gpu| gpu.power_limit))}
                }
                }
                {list(__scope, data, &key)}
                }
                div { class: "rinchmon-gpu-pace",
                    style: {move || if pace.get().is_shown() { "" } else { "display: none" }},
                    title: {move || PaceAbout(pace.get())},
                    {move || PaceNote(pace.get())}
                }
            }
        }
    }
}

/// A GPU's VRAM meter: how much is in use, of how much.
#[component]
fn vram_meter(used: Memo<Reading>, size: Memo<Reading>) -> NodeHandle {
    let used = Memo::new(move || used.get().ok());
    let why = Memo::new(move || size.get().err().flatten());
    let size = Memo::new(move || size.get().ok());
    let vram_share = Memo::new(move || share(used.get(), size.get()));
    rsx! {
        div { class: "rinchmon-meter", "data-level": {move || level(vram_share.get())},
            div { class: "rinchmon-meter-head",
                span { class: "rinchmon-meter-label", "VRAM" }
                span { class: "rinchmon-meter-value", title: {move || Why(why.get())},
                    {move || Value(used.get(), Unit::Bytes)} " of " {move || Value(size.get(), Unit::Bytes)}
                }
            }
            div { class: "rinchmon-meter-track",
                div { class: "rinchmon-meter-fill", style: {move || Segment(vram_share.get(), Colour::Gpu.css())} }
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

/// How often a GPU's values are read, when not every sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Pace {
    /// Its values other than the busy share, in seconds.
    every: Option<u32>,
    /// Its busy share, in seconds.
    busy_every: Option<u32>,
    /// How long ago its values were read, in seconds; `None` when it has
    /// none (asleep, or not read since it woke).
    age: Option<u32>,
    /// Whether its values wait for another GPU, asleep, to wake.
    waiting: bool,
}

impl Pace {
    /// Whether the line that says its values are held is shown.
    fn is_shown(self) -> bool {
        self.every.is_some() || self.waiting
    }
}

/// Why a GPU's values wait.
const WAITING: &str = "Waiting: another NVIDIA GPU is asleep, and reading this one would \
    wake it";

/// What a GPU's busy figure is: not read while it sleeps, only this
/// user's work when taken from its clients, and read only so often under
/// runtime PM.
struct BusyNote(bool, bool, Pace);

impl fmt::Display for BusyNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(asleep, of_clients, pace) = *self;
        if asleep {
            return f.write_str("asleep, not read");
        }
        f.write_str(if of_clients {
            "busy, your processes"
        } else {
            "busy"
        })?;
        match pace.busy_every {
            _ if pace.waiting => f.write_str(", waiting"),
            Some(every) => write!(f, ", every {every} s"),
            None => Ok(()),
        }
    }
}

/// The tooltip of a GPU's busy figure.
struct BusyAbout(bool, Pace);

impl fmt::Display for BusyAbout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(of_clients, pace) = *self;
        if of_clients {
            f.write_str(CLIENTS_ONLY)?;
        }
        let about = Pace {
            every: pace.busy_every,
            ..pace
        };
        if about.is_shown() {
            if of_clients {
                f.write_str(". ")?;
            }
            PaceAbout(about).fmt(f)?;
        }
        Ok(())
    }
}

/// The line that says a GPU's values are held between reads.
struct PaceNote(Pace);

impl fmt::Display for PaceNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.waiting {
            f.write_str("Waiting for another GPU")?;
        } else if let Some(every) = self.0.every {
            write!(f, "Updated every {every} s")?;
        } else {
            return Ok(());
        }
        match self.0.age {
            Some(0) => f.write_str(" \u{b7} now"),
            Some(age) => write!(f, " \u{b7} {age} s ago"),
            None => Ok(()),
        }
    }
}

/// Why a GPU's values are read only so often.
struct PaceAbout(Pace);

impl fmt::Display for PaceAbout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.waiting {
            return f.write_str(WAITING);
        }
        match self.0.every {
            Some(every) => write!(
                f,
                "Read every {every} s while the GPU is awake: reading it more \
                 often would keep it from sleeping"
            ),
            None => Ok(()),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    const PACED: Pace = Pace {
        every: Some(15),
        busy_every: Some(15),
        age: Some(4),
        waiting: false,
    };

    #[test]
    fn a_paced_gpu_says_how_often_and_how_long_ago() {
        assert_eq!(
            PaceNote(PACED).to_string(),
            "Updated every 15 s \u{b7} 4 s ago"
        );
        let now = Pace {
            age: Some(0),
            ..PACED
        };
        assert_eq!(PaceNote(now).to_string(), "Updated every 15 s \u{b7} now");
        assert_eq!(
            BusyNote(false, false, PACED).to_string(),
            "busy, every 15 s"
        );
        assert!(PaceAbout(PACED).to_string().starts_with("Read every 15 s"));
    }

    #[test]
    fn a_gpu_held_by_a_sleeping_sibling_says_why_not_how_often() {
        let waiting = Pace {
            waiting: true,
            ..PACED
        };
        assert_eq!(
            PaceNote(waiting).to_string(),
            "Waiting for another GPU \u{b7} 4 s ago"
        );
        assert_eq!(PaceAbout(waiting).to_string(), WAITING);
        assert_eq!(BusyNote(false, false, waiting).to_string(), "busy, waiting");
        assert_eq!(BusyAbout(false, waiting).to_string(), WAITING);
        // Not paced at all (its runtime PM is off), but still held.
        let unpaced = Pace {
            every: None,
            busy_every: None,
            ..waiting
        };
        assert!(unpaced.is_shown());
        assert_eq!(
            PaceNote(unpaced).to_string(),
            "Waiting for another GPU \u{b7} 4 s ago"
        );
    }

    #[test]
    fn an_unpaced_gpu_shows_no_pace() {
        assert!(!Pace::default().is_shown());
        assert_eq!(PaceNote(Pace::default()).to_string(), "");
        assert_eq!(
            BusyNote(false, true, Pace::default()).to_string(),
            "busy, your processes"
        );
    }
}
