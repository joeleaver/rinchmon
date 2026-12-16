//! GPUs on NVIDIA's proprietary driver (`nvidia`, and its open kernel
//! modules, which bind under the same name). The driver writes no hwmon
//! chip and no busy or memory attributes: it reports its GPUs only through
//! NVML, the NVIDIA Management Library (`libnvidia-ml.so.1`), which ships in
//! the driver's user-space package.
//!
//! NVML is opened at run time with `dlopen`, through the `nvml-wrapper`
//! crate, and only when a card bound to `nvidia` is awake: it is never a
//! build or link dependency, and a system without it lists its NVIDIA cards
//! with each reading [`Unavailable::NoLibrary`]. It is opened only for the
//! live system, since it reads the hardware, not the [`Source`]'s files.
//!
//! [`Source`]: crate::Source

use std::cell::RefCell;
use std::fmt;
use std::time::{Duration, Instant};

use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::error::NvmlError;

use super::nvml_processes::{self, LibraryProcess, by_process};
use crate::error::Unavailable;
use crate::gpu::MemoryUse;
use crate::gpu::readings::Readings;
use crate::sensors::{LimitKind, Sensor, SensorKind, SensorLimit};

/// The library's name, as an [`Unavailable::NoLibrary`] names it.
pub(crate) const NVML: &str = "NVIDIA NVML (libnvidia-ml.so.1)";

/// The file `dlopen` is given: the versioned name the driver installs.
/// The unversioned `libnvidia-ml.so` is a development link that most
/// distributions put in a separate package.
const LIBRARY_FILE: &str = "libnvidia-ml.so.1";

/// One value NVML is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Query {
    /// The share of the last sample period a kernel ran, in percent.
    Busy,
    /// Framebuffer memory allocated, in bytes.
    VramUsed,
    /// Framebuffer memory installed, in bytes.
    VramTotal,
    /// The power the board draws, in milliwatts.
    Power,
    /// The power limit the driver enforces, in milliwatts.
    PowerLimit,
    /// The most the power limit can be raised to, in milliwatts.
    PowerLimitMax,
    /// The graphics clock, in MHz.
    Clock,
    /// The die's temperature, in degrees Celsius.
    Temperature,
    /// The temperature where the hardware starts to throttle, in degrees
    /// Celsius.
    TemperatureSlowdown,
}

impl Query {
    /// Its bit in a set of queries.
    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// Why a query has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The GPU or this version of the library does not report it, and will
    /// not while the library is loaded: it is not asked again.
    NotSupported,
    /// It could not be read this time.
    Failed(Unavailable),
}

/// A loaded management library: the real NVML, or a stand-in in tests.
pub(crate) trait Library: Send + fmt::Debug {
    /// The library's index of the GPU at the PCI address `pci_slot`
    /// (`0000:01:00.0`), which stays the same while the library is loaded.
    fn index_of(&self, pci_slot: &str) -> Result<u32, Unavailable>;

    /// The value of `query` for the GPU of `index`, in the unit the query
    /// names.
    fn query(&self, index: u32, query: Query) -> Result<u64, Failure>;

    /// The processes running compute or graphics work on the GPU of
    /// `index`, in place of what `into` held, as the library lists them:
    /// a process may be in it more than once (`gpu/nvml_processes.rs`).
    fn processes(&self, index: u32, into: &mut Vec<LibraryProcess>) -> Result<(), Failure>;
}

/// Opens a [`Library`]: [`open_nvml`] on the live system.
pub(crate) type Opener = fn() -> Result<Box<dyn Library>, Unavailable>;

/// Opens NVML, or says why it could not be.
pub(crate) fn open_nvml() -> Result<Box<dyn Library>, Unavailable> {
    let nvml = nvml_wrapper::Nvml::builder()
        .lib_path(LIBRARY_FILE.as_ref())
        .init()
        .map_err(|error| match error {
            NvmlError::LibloadingError(_)
            | NvmlError::FailedToLoadSymbol(_)
            | NvmlError::LibraryNotFound => Unavailable::NoLibrary(NVML),
            other => unavailable(&other),
        })?;
    Ok(Box::new(Nvml {
        nvml,
        scratch: RefCell::default(),
    }))
}

/// What a call's failure means for a reading.
pub(crate) fn failure(error: &NvmlError) -> Failure {
    match error {
        NvmlError::NotSupported
        | NvmlError::FunctionNotFound
        | NvmlError::FailedToLoadSymbol(_) => Failure::NotSupported,
        other => Failure::Failed(unavailable(other)),
    }
}

/// A failure of the library as an [`Unavailable`]: NVML's codes are not
/// I/O errors, so they are told apart only where a person can act on them.
fn unavailable(error: &NvmlError) -> Unavailable {
    use std::io::ErrorKind;
    Unavailable::Unreadable(match error {
        NvmlError::NoPermission => ErrorKind::PermissionDenied,
        NvmlError::GpuLost | NvmlError::NotFound => ErrorKind::NotFound,
        NvmlError::Timeout => ErrorKind::TimedOut,
        _ => ErrorKind::Other,
    })
}

/// NVML, loaded, and the buffer its process lists are read into.
struct Nvml {
    nvml: nvml_wrapper::Nvml,
    scratch: RefCell<Vec<nvml_wrapper_sys::bindings::nvmlProcessInfo_t>>,
}

impl fmt::Debug for Nvml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Nvml")
    }
}

impl Library for Nvml {
    fn index_of(&self, pci_slot: &str) -> Result<u32, Unavailable> {
        let device = self
            .nvml
            .device_by_pci_bus_id(pci_slot)
            .map_err(|error| unavailable(&error))?;
        device.index().map_err(|error| unavailable(&error))
    }

    fn query(&self, index: u32, query: Query) -> Result<u64, Failure> {
        // A handle by index is a lookup in the library's table: no call to
        // the driver, and nothing allocated.
        let device = self.nvml.device_by_index(index).map_err(|e| failure(&e))?;
        let value = match query {
            Query::Busy => device.utilization_rates().map(|u| u.gpu.into()),
            Query::VramUsed => device.memory_info().map(|m| m.used),
            Query::VramTotal => device.memory_info().map(|m| m.total),
            Query::Power => device.power_usage().map(u64::from),
            Query::PowerLimit => device.enforced_power_limit().map(u64::from),
            Query::PowerLimitMax => device
                .power_management_limit_constraints()
                .map(|limits| limits.max_limit.into()),
            Query::Clock => device.clock_info(Clock::Graphics).map(u64::from),
            Query::Temperature => device.temperature(TemperatureSensor::Gpu).map(u64::from),
            Query::TemperatureSlowdown => device
                .temperature_threshold(TemperatureThreshold::Slowdown)
                .map(u64::from),
        };
        value.map_err(|error| failure(&error))
    }

    fn processes(&self, index: u32, into: &mut Vec<LibraryProcess>) -> Result<(), Failure> {
        into.clear();
        let device = self.nvml.device_by_index(index).map_err(|e| failure(&e))?;
        // SAFETY: the handle is only passed back to the library that gave
        // it, while it is open (`self.nvml` outlives this call).
        #[expect(unsafe_code, reason = "a raw handle for the raw process lists")]
        let handle = unsafe { device.handle() };
        let lib = self.nvml.lib();
        let mut scratch = self.scratch.borrow_mut();
        for list in [
            &lib.nvmlDeviceGetComputeRunningProcesses_v3,
            &lib.nvmlDeviceGetGraphicsRunningProcesses_v3,
        ] {
            // A library older than the `_v3` functions (before driver
            // 510) does not list processes.
            let list = *list.as_ref().map_err(|_| Failure::NotSupported)?;
            nvml_processes::append(list, handle, &mut scratch, into)?;
        }
        Ok(())
    }
}

/// How long a library that loaded but could not start is left before it
/// is tried again.
pub(crate) const RETRY_AFTER: Duration = Duration::from_secs(10);

/// Whether a library is open, for the cards that need it.
///
/// It is opened only for a read, while every card it serves is awake and
/// due one (NVML attaches every GPU it finds, which would wake a sleeping
/// one and restart an awake one's autosuspend timer), and closed again
/// ([`close`](Self::close)) as soon as one of them may sleep: the reader
/// keeps it open only while none of them can runtime suspend. A library
/// that is not installed is not looked for again; one that loaded but
/// failed to start is tried again after [`RETRY_AFTER`].
///
/// Opening it allocates (the library's handle, and whatever NVML itself
/// does in `nvmlInit`), so a sample that opens it is not free of
/// allocation as other samples are. That is the price of letting the cards
/// sleep, paid once per pace, every 15 s for a 10 s autosuspend delay.
#[derive(Debug, Default)]
pub(crate) enum LibraryState {
    /// Not open.
    #[default]
    Closed,
    /// Open.
    Open(Box<dyn Library>),
    /// Not installed, for the rest of the session.
    Missing,
    /// Loaded, but could not start, at the time given.
    Failed(Unavailable, Instant),
}

impl LibraryState {
    /// The library, opened `at` with `open` if it is closed, or why there
    /// is none.
    pub(crate) fn get(&mut self, at: Instant, open: Opener) -> Result<&dyn Library, Unavailable> {
        let retry = match self {
            Self::Closed => true,
            Self::Failed(_, when) => at
                .checked_duration_since(*when)
                .is_none_or(|since| since >= RETRY_AFTER),
            Self::Open(_) | Self::Missing => false,
        };
        if retry {
            *self = match open() {
                Ok(library) => Self::Open(library),
                Err(Unavailable::NoLibrary(_)) => Self::Missing,
                Err(reason) => Self::Failed(reason, at),
            };
        }
        match self {
            Self::Open(library) => Ok(&**library),
            Self::Failed(reason, _) => Err(*reason),
            Self::Missing | Self::Closed => Err(Unavailable::NoLibrary(NVML)),
        }
    }

    /// Closes the library if it is open (`nvmlShutdown`, when NVML's is
    /// dropped), so that it holds no GPU.
    pub(crate) fn close(&mut self) {
        if matches!(self, Self::Open(_)) {
            *self = Self::Closed;
        }
    }

    /// Whether it is open.
    pub(crate) fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }
}

/// One card read through the library: which GPU it is to the library, and
/// which queries it has turned out not to support.
#[derive(Debug, Clone)]
pub(crate) struct LibraryCard {
    /// The card's PCI address, by which the library is asked for it.
    pci_slot: Result<String, Unavailable>,
    /// The library's index of it, once found.
    index: Option<Result<u32, Unavailable>>,
    /// The queries the GPU does not support, one bit each.
    unsupported: u16,
    /// Its temperature, as a sensor like a hwmon chip's.
    temperature: Sensor,
    /// The processes the library listed on it at the last read, one each,
    /// by pid, when [`listed`](Self::listed).
    processes: Vec<LibraryProcess>,
    /// Whether the last read listed its processes: not when the library
    /// does not support it, or the read failed.
    listed: bool,
    /// Whether the library does not list its processes.
    processes_unsupported: bool,
}

impl LibraryCard {
    /// A card at `pci_slot`, not yet looked up.
    pub(crate) fn new(pci_slot: Result<String, Unavailable>) -> Self {
        Self {
            pci_slot,
            index: None,
            unsupported: 0,
            temperature: Sensor {
                kind: SensorKind::Temperature,
                index: 1,
                label: None,
                raw: None,
                limit: None,
            },
            processes: Vec::new(),
            listed: false,
            processes_unsupported: false,
        }
    }

    /// The processes the library listed on it at the last read, each once,
    /// by pid, with the GPU memory it uses. `None` when it lists none.
    pub(crate) fn processes(&self) -> Option<&[LibraryProcess]> {
        self.listed.then_some(self.processes.as_slice())
    }

    /// Its sensors: the die's temperature, once the library has said it
    /// reports one; none before or without.
    pub(crate) fn sensors(&self) -> &[Sensor] {
        if self.unsupported & Query::Temperature.bit() == 0 && self.temperature.raw.is_some() {
            std::slice::from_ref(&self.temperature)
        } else {
            &[]
        }
    }

    /// Forgets what was read: the card is asleep, or there is no library.
    pub(crate) fn clear(&mut self) {
        self.temperature.raw = None;
        self.processes.clear();
        self.listed = false;
    }

    /// Forgets the library's index of it: the library was closed, and the
    /// next one opened may number the GPUs differently.
    pub(crate) fn closed(&mut self) {
        self.index = None;
    }

    /// Reads the card through `library`. The card must be awake: NVML wakes
    /// a sleeping GPU to answer.
    pub(crate) fn read(&mut self, library: &dyn Library) -> Result<Readings, Unavailable> {
        let index = match (&self.index, &self.pci_slot) {
            (Some(index), _) => *index,
            (None, Ok(slot)) => *self.index.insert(library.index_of(slot)),
            (None, Err(reason)) => Err(*reason),
        }?;
        let mut ask = |query: Query| -> Option<Result<u64, Unavailable>> {
            if self.unsupported & query.bit() != 0 {
                return None;
            }
            match library.query(index, query) {
                Ok(value) => Some(Ok(value)),
                Err(Failure::NotSupported) => {
                    self.unsupported |= query.bit();
                    None
                }
                Err(Failure::Failed(reason)) => Some(Err(reason)),
            }
        };
        let busy = ask(Query::Busy).map(|busy| busy.map(percent));
        let vram = both(ask(Query::VramUsed), ask(Query::VramTotal));
        let power = ask(Query::Power).map(|power| power.map(milli));
        let power_limit = ask(Query::PowerLimit).map(|limit| limit.map(milli));
        let power_limit_max = ask(Query::PowerLimitMax).map(|max| max.map(milli));
        let clock = ask(Query::Clock).map(|mhz| mhz.map(megahertz));
        let temperature = ask(Query::Temperature);
        // The throttle point is set by the board: read once, until it is.
        let slowdown = match self.temperature.limit {
            Some(SensorLimit {
                raw: Some(Ok(_)), ..
            }) => None,
            _ => ask(Query::TemperatureSlowdown),
        };
        self.temperature.raw = temperature.map(|celsius| celsius.map(millidegrees));
        self.list_processes(library, index);
        if let Some(slowdown) = slowdown {
            self.temperature.limit = Some(SensorLimit {
                kind: LimitKind::Critical,
                raw: Some(slowdown.map(millidegrees)),
            });
        }
        Ok(Readings {
            busy,
            vram,
            gtt: None,
            power_limit,
            power_limit_max,
            power,
            clock,
        })
    }
}

impl LibraryCard {
    /// Lists the processes on the card, the GPU of `index` to `library`,
    /// unless the library has said it does not.
    fn list_processes(&mut self, library: &dyn Library, index: u32) {
        self.listed = false;
        if self.processes_unsupported {
            return;
        }
        match library.processes(index, &mut self.processes) {
            Ok(()) => {
                by_process(&mut self.processes);
                self.listed = true;
            }
            Err(Failure::NotSupported) => self.processes_unsupported = true,
            Err(Failure::Failed(_)) => {}
        }
        if !self.listed {
            self.processes.clear();
        }
    }
}

/// A percentage as a share from 0 to 1.
#[expect(clippy::cast_precision_loss, reason = "a percentage is exact in f32")]
fn percent(value: u64) -> f32 {
    value.min(100) as f32 / 100.0
}

/// Milliwatts in watts.
#[expect(clippy::cast_precision_loss, reason = "milliwatts are far below 2^53")]
fn milli(value: u64) -> f64 {
    value as f64 / 1000.0
}

/// Megahertz in hertz.
#[expect(
    clippy::cast_precision_loss,
    reason = "a clock in MHz is far below 2^53"
)]
fn megahertz(value: u64) -> f64 {
    value as f64 * 1_000_000.0
}

/// Degrees Celsius in millidegrees, the unit hwmon writes temperatures in.
fn millidegrees(value: u64) -> i64 {
    i64::try_from(value).map_or(i64::MAX, |celsius| celsius.saturating_mul(1000))
}

/// Memory use from its two queries: `None` when neither is reported, and
/// the first failure when one is missing or failed.
fn both(
    used: Option<Result<u64, Unavailable>>,
    total: Option<Result<u64, Unavailable>>,
) -> Option<Result<MemoryUse, Unavailable>> {
    if used.is_none() && total.is_none() {
        return None;
    }
    let missing = Err(Unavailable::NotProvided);
    Some(used.unwrap_or(missing).and_then(|used| {
        Ok(MemoryUse {
            used,
            total: total.unwrap_or(missing)?,
        })
    }))
}

#[cfg(test)]
#[path = "nvml_tests.rs"]
pub(crate) mod tests;
