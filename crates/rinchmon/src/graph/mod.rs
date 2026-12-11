//! Graphs of a few series over time, drawn as inline SVG.
//!
//! [`plot`] builds its elements once: an `<svg>` with its gridlines and
//! one shape per series, the scale marks, and the hover readout. A new
//! sample changes only reactive attributes and text (the shapes' `d`, the
//! marks), never the elements, so rinch restyles and repaints just those
//! nodes. Long histories are drawn in buckets ([`stride`]), so a path never
//! has more than [`MAX_POINTS`] points however much history is kept.

mod biggest;
mod geometry;
mod plot;
mod readout;
mod samples;
mod scale;
mod stack;

use std::rc::Rc;
use std::time::SystemTime;

use crate::history::History;
use crate::store::Store;

pub use biggest::BiggestBy;
pub use geometry::{
    Buckets, MAX_POINTS, SPARK_HEIGHT, VIEW_HEIGHT, line_peak, spark_peak, stride, view_box,
    view_width, write_line_path, write_spark_half, write_stacked_area_path, write_stacked_top_path,
    x_of, y_of,
};
pub use plot::{PlotKind, PlotSeries, PlotSpec, plot};
pub use readout::write_readout;
pub use samples::{Samples, WidthMismatch};
pub use scale::{Mark, Scale, Shown, Unit, nice_ceiling};
pub use stack::Stack;

/// A colour of the stylesheet, which follows the colour scheme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    missing_docs,
    reason = "each variant is the stylesheet colour it names"
)]
pub enum Colour {
    #[default]
    LoadUsing,
    LoadWaiting,
    LoadIo,
    MemUsed,
    MemZram,
    MemCache,
    MemKernel,
    MemFree,
    Swap,
    SwapFile,
    PsiCpu,
    PsiMemory,
    PsiIo,
    IoRead,
    IoWrite,
    Gpu,
    TempCpu,
    TempGpu,
    TempDrive,
    TempMem,
    TempOther,
    GaugeTrack,
    GaugeOk,
    GaugeWarm,
    GaugeHot,
}

impl Colour {
    /// The stylesheet's custom property for this colour, as a `var()` to
    /// put in a style.
    #[must_use]
    pub fn css(self) -> &'static str {
        match self {
            Self::LoadUsing => "var(--rinchmon-color-load-using)",
            Self::LoadWaiting => "var(--rinchmon-color-load-waiting)",
            Self::LoadIo => "var(--rinchmon-color-load-io)",
            Self::MemUsed => "var(--rinchmon-color-mem-used)",
            Self::MemZram => "var(--rinchmon-color-mem-zram)",
            Self::MemCache => "var(--rinchmon-color-mem-cache)",
            Self::MemKernel => "var(--rinchmon-color-mem-kernel)",
            Self::MemFree => "var(--rinchmon-color-mem-free)",
            Self::Swap => "var(--rinchmon-color-swap)",
            Self::SwapFile => "var(--rinchmon-color-swap-file)",
            Self::PsiCpu => "var(--rinchmon-color-psi-cpu)",
            Self::PsiMemory => "var(--rinchmon-color-psi-memory)",
            Self::PsiIo => "var(--rinchmon-color-psi-io)",
            Self::IoRead => "var(--rinchmon-color-io-read)",
            Self::IoWrite => "var(--rinchmon-color-io-write)",
            Self::Gpu => "var(--rinchmon-color-gpu)",
            Self::TempCpu => "var(--rinchmon-color-temp-cpu)",
            Self::TempGpu => "var(--rinchmon-color-temp-gpu)",
            Self::TempDrive => "var(--rinchmon-color-temp-drive)",
            Self::TempMem => "var(--rinchmon-color-temp-mem)",
            Self::TempOther => "var(--rinchmon-color-temp-other)",
            Self::GaugeTrack => "var(--rinchmon-color-gauge-track)",
            Self::GaugeOk => "var(--rinchmon-color-gauge-ok)",
            Self::GaugeWarm => "var(--rinchmon-color-gauge-warm)",
            Self::GaugeHot => "var(--rinchmon-color-gauge-hot)",
        }
    }

    /// A `background` style of this colour, for a swatch or a bar.
    #[must_use]
    pub fn background(self) -> &'static str {
        match self {
            Self::LoadUsing => "background: var(--rinchmon-color-load-using)",
            Self::LoadWaiting => "background: var(--rinchmon-color-load-waiting)",
            Self::LoadIo => "background: var(--rinchmon-color-load-io)",
            Self::MemUsed => "background: var(--rinchmon-color-mem-used)",
            Self::MemZram => "background: var(--rinchmon-color-mem-zram)",
            Self::MemCache => "background: var(--rinchmon-color-mem-cache)",
            Self::MemKernel => "background: var(--rinchmon-color-mem-kernel)",
            Self::MemFree => "background: var(--rinchmon-color-mem-free)",
            Self::Swap => "background: var(--rinchmon-color-swap)",
            Self::SwapFile => "background: var(--rinchmon-color-swap-file)",
            Self::PsiCpu => "background: var(--rinchmon-color-psi-cpu)",
            Self::PsiMemory => "background: var(--rinchmon-color-psi-memory)",
            Self::PsiIo => "background: var(--rinchmon-color-psi-io)",
            Self::IoRead => "background: var(--rinchmon-color-io-read)",
            Self::IoWrite => "background: var(--rinchmon-color-io-write)",
            Self::Gpu => "background: var(--rinchmon-color-gpu)",
            Self::TempCpu => "background: var(--rinchmon-color-temp-cpu)",
            Self::TempGpu => "background: var(--rinchmon-color-temp-gpu)",
            Self::TempDrive => "background: var(--rinchmon-color-temp-drive)",
            Self::TempMem => "background: var(--rinchmon-color-temp-mem)",
            Self::TempOther => "background: var(--rinchmon-color-temp-other)",
            Self::GaugeTrack => "background: var(--rinchmon-color-gauge-track)",
            Self::GaugeOk => "background: var(--rinchmon-color-gauge-ok)",
            Self::GaugeWarm => "background: var(--rinchmon-color-gauge-warm)",
            Self::GaugeHot => "background: var(--rinchmon-color-gauge-hot)",
        }
    }
}

/// Which of the [`Store`]'s histories a graph draws.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Graphed {
    /// Load, in threads.
    #[default]
    Load,
    /// Memory, in bytes.
    Memory,
    /// Pressure, in percent.
    Pressure,
    /// All disks' rates.
    Disks,
    /// All interfaces' rates.
    Net,
    /// The hottest temperature of each kind of device.
    Temperatures,
    /// How busy the GPU of this card is. Shared, so a reactive closure can
    /// hand it on without copying the name.
    Gpu(Rc<str>),
    /// The open process's CPU, in threads.
    ProcessUsing,
    /// The open process's RAM and swap, in bytes.
    ProcessMemory,
    /// The open process's storage reads and writes, in bytes a second.
    ProcessIo,
    /// The open process's threads.
    ProcessThreads,
}

impl Graphed {
    /// Calls `f` with the histories this graph draws in `store`: none for
    /// a GPU that has gone.
    pub fn with<R>(&self, store: &Store, f: impl FnOnce(&[History<f64>]) -> R) -> R {
        match self {
            Self::Load => f(store.load.series()),
            Self::Memory => f(store.memory.series()),
            Self::Pressure => f(store.pressure.series()),
            Self::Disks => f(store.disks.series()),
            Self::Net => f(store.net.series()),
            Self::Temperatures => f(store.temperatures.series()),
            Self::Gpu(key) => match store.gpu(key) {
                Some(busy) => f(std::slice::from_ref(busy)),
                None => f(&[]),
            },
            Self::ProcessUsing => f(store.process.using.series()),
            Self::ProcessMemory => f(store.process.memory.series()),
            Self::ProcessIo => f(store.process.io.series()),
            Self::ProcessThreads => f(store.process.threads.series()),
        }
    }

    /// How many samples its histories hold: the store's, but for the open
    /// process's, which hold as many points as a graph draws.
    #[must_use]
    pub fn capacity(&self, store: &Store) -> usize {
        self.with(store, |series| {
            series
                .first()
                .map_or_else(|| store.capacity(), History::capacity)
        })
    }

    /// When the newest of its samples was taken: the store's latest, but
    /// for the open process's, whose newest point may have ended a sample
    /// or two before.
    #[must_use]
    pub fn latest(&self, store: &Store) -> Option<SystemTime> {
        match self {
            Self::ProcessUsing | Self::ProcessMemory | Self::ProcessIo | Self::ProcessThreads => {
                store.process.latest
            }
            _ => store.latest,
        }
    }

    /// Which of its series the machine had at each sample, as bits in
    /// series order, for a graph whose series come and go: not a zram store
    /// without zram, nor a kind of device without a temperature sensor, nor
    /// threads waiting for a CPU on a kernel that does not count them.
    /// `None` for a graph that always has all of them.
    #[must_use]
    pub fn had<'a>(&self, store: &'a Store) -> Option<&'a History<u8>> {
        match self {
            Self::Load => Some(&store.load_had),
            Self::Memory => Some(&store.memory_had),
            Self::Temperatures => Some(&store.temperatures_had),
            _ => None,
        }
    }

    /// Its histories in `store` as a stack, with which of them the machine
    /// had.
    pub fn stack<R>(&self, store: &Store, f: impl FnOnce(Stack<'_>) -> R) -> R {
        let had = self.had(store);
        self.with(store, |series| f(Stack::had(series, had)))
    }

    /// The highest top of its stacked bands in `store`: what a stacked
    /// graph's automatic scale must reach ([`Stack::peak`]).
    #[must_use]
    pub fn stacked_peak(&self, store: &Store) -> f64 {
        let had = self.had(store);
        self.with(store, |series| Stack::had(series, had).peak())
    }
}
