//! What a GPU's sample reads from sysfs: its attributes' paths, found when
//! the card is, and the readings taken from them.
//!
//! - amdgpu writes its busy share and memory pools as device attributes
//!   (`Documentation/gpu/amdgpu/driver-misc.rst`).
//! - i915 writes the GPU's actual frequency as the card's
//!   `gt_act_freq_mhz`, and xe as `device/tile0/gt0/freq0/act_freq`
//!   (see `clock_file`).
//! - The power limit, and on i915 and xe the energy the power is taken from,
//!   are on the card's hwmon chip.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::error::Unavailable;
use crate::gpu::MemoryUse;
use crate::sysfs;

/// The readings of one sample of a card: each `None` when its driver does
/// not provide it, or the card was not read.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Readings {
    pub(crate) busy: Option<Result<f32, Unavailable>>,
    pub(crate) vram: Option<Result<MemoryUse, Unavailable>>,
    pub(crate) gtt: Option<Result<MemoryUse, Unavailable>>,
    pub(crate) power_limit: Option<Result<f64, Unavailable>>,
    pub(crate) power_limit_max: Option<Result<f64, Unavailable>>,
    /// The power drawn, in watts, when it is not a hwmon power input:
    /// from the hwmon energy counter (i915, xe), or from NVML.
    pub(crate) power: Option<Result<f64, Unavailable>>,
    /// The core clock, in hertz, when it is not a hwmon frequency input.
    pub(crate) clock: Option<Result<f64, Unavailable>>,
}

impl Readings {
    /// Every reading the reason a library could not be opened: the driver
    /// reports each of them through it.
    pub(crate) fn all(reason: Unavailable) -> Self {
        Self {
            busy: Some(Err(reason)),
            vram: Some(Err(reason)),
            gtt: None,
            power_limit: Some(Err(reason)),
            power_limit_max: None,
            power: Some(Err(reason)),
            clock: Some(Err(reason)),
        }
    }
}

/// Where a card's attributes are.
#[derive(Debug, Clone)]
pub(crate) struct GpuPaths {
    pub(crate) runtime_status: PathBuf,
    busy_percent: PathBuf,
    vram_used: PathBuf,
    vram_total: PathBuf,
    gtt_used: PathBuf,
    gtt_total: PathBuf,
    /// The hwmon chip's power limit; `None` when the card has no chip, or
    /// its chip has neither attribute.
    power_limit: Option<PowerLimitFiles>,
    /// The driver's file of the GPU's actual frequency, in MHz.
    clock: Option<PathBuf>,
    /// The hwmon chip's energy counter, when it has no power input.
    energy: Option<Energy>,
}

/// A hwmon energy counter (`energyN_input`, microjoules since an arbitrary
/// start), and its reading at the last sample, to take power from.
#[derive(Debug, Clone)]
struct Energy {
    path: PathBuf,
    last: Option<(Instant, u64)>,
}

impl Energy {
    /// The power drawn since the last reading, in watts: `None` on the first
    /// reading, or after the counter went back (the driver was reloaded),
    /// since there is no earlier reading to take it from.
    fn read(&mut self, at: Instant, buf: &mut String) -> Option<Result<f64, Unavailable>> {
        let microjoules = match sysfs::read_value::<u64>(&self.path, buf) {
            Ok(microjoules) => microjoules,
            Err(reason) => {
                self.last = None;
                return Some(Err(reason));
            }
        };
        let last = self.last.replace((at, microjoules));
        let (then, before) = last?;
        let seconds = at.checked_duration_since(then)?.as_secs_f64();
        let used = microjoules.checked_sub(before)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "the energy used in one interval is far below 2^53 microjoules"
        )]
        let watts = (seconds > 0.0).then(|| Ok(used as f64 / 1_000_000.0 / seconds));
        watts
    }

    /// Forgets the last reading: the card slept, so the next has nothing to
    /// be taken against.
    fn forget(&mut self) {
        self.last = None;
    }
}

/// Which file of the GPU's actual frequency the driver writes, in MHz:
/// i915's `gt_act_freq_mhz` on the card
/// (`drivers/gpu/drm/i915/i915_sysfs.c`, `gt/intel_gt_sysfs_pm.c`), or xe's
/// `act_freq` of its first GT (`device/tile0/gt0/freq0/act_freq`,
/// `drivers/gpu/drm/xe/xe_gt_freq.c`). Both read 0 while the GT idles in
/// its power-saving state.
fn clock_file(card: &Path, device: &Path) -> Option<PathBuf> {
    [
        card.join("gt_act_freq_mhz"),
        device.join("tile0/gt0/freq0/act_freq"),
    ]
    .into_iter()
    .find(|path| sysfs::exists(path).unwrap_or(true))
}

/// The hwmon chip in `dir`'s energy counter to take power from, when it
/// has no power input: its first `energyN_input`. i915 writes only
/// `energy1_input`, the card's
/// (`Documentation/ABI/testing/sysfs-driver-intel-i915-hwmon`); xe writes
/// `energy1_input` for the card and `energy2_input` for the GPU package
/// (`Documentation/ABI/testing/sysfs-driver-intel-xe-hwmon`).
fn energy_file(dir: &Path) -> Option<Energy> {
    let names = sysfs::list_dir(dir).ok()?;
    let has_power = names.iter().any(|name| {
        name.strip_prefix("power")
            .is_some_and(|rest| rest.ends_with("_input") || rest.ends_with("_average"))
    });
    if has_power {
        return None;
    }
    let first = names
        .iter()
        .filter_map(|name| {
            let number = name.strip_prefix("energy")?.strip_suffix("_input")?;
            number.parse::<u32>().ok().map(|number| (number, name))
        })
        .min()?;
    Some(Energy {
        path: dir.join(first.1),
        last: None,
    })
}

/// Which of a hwmon chip's attributes hold its power limit.
#[derive(Debug, Clone)]
enum PowerLimitFiles {
    /// `power1_cap`, with `power1_cap_max`, the most it can be raised to
    /// (amdgpu).
    Cap { cap: PathBuf, cap_max: PathBuf },
    /// `power1_max`: the sustained limit, PL1, on i915 and xe, where 0
    /// means the limit is switched off; the board's maximum from its VBIOS
    /// on nouveau.
    Max(PathBuf),
}

/// Which of a hwmon chip's attributes in `dir` hold its power limit, by the
/// hwmon ABI: `power1_cap`, or else `power1_max`. A chip that cannot say
/// whether it has a cap is read for it, so the failure shows.
fn power_limit_files(dir: &Path) -> Option<PowerLimitFiles> {
    let cap = dir.join("power1_cap");
    if sysfs::exists(&cap).unwrap_or(true) {
        let cap_max = dir.join("power1_cap_max");
        return Some(PowerLimitFiles::Cap { cap, cap_max });
    }
    let max = dir.join("power1_max");
    sysfs::exists(&max)
        .unwrap_or(true)
        .then_some(PowerLimitFiles::Max(max))
}

impl GpuPaths {
    pub(crate) fn new(card: &Path, device: &Path, hwmon_dir: Option<&Path>) -> Self {
        Self {
            power_limit: hwmon_dir.and_then(power_limit_files),
            clock: clock_file(card, device),
            energy: hwmon_dir.and_then(energy_file),
            runtime_status: device.join("power/runtime_status"),
            busy_percent: device.join("gpu_busy_percent"),
            vram_used: device.join("mem_info_vram_used"),
            vram_total: device.join("mem_info_vram_total"),
            gtt_used: device.join("mem_info_gtt_used"),
            gtt_total: device.join("mem_info_gtt_total"),
        }
    }

    /// Forgets what a reading is taken against: the card is asleep.
    pub(crate) fn sleep(&mut self) {
        if let Some(energy) = &mut self.energy {
            energy.forget();
        }
    }

    /// Reads the card's attributes now, `at`. The card must be awake:
    /// reading a sleeping card wakes it.
    pub(crate) fn read(&mut self, at: Instant, buf: &mut String) -> Readings {
        #[expect(clippy::cast_precision_loss, reason = "a percentage is exact in f32")]
        let busy = sysfs::read_optional::<u32>(&self.busy_percent, buf)
            .map(|busy| busy.map(|percent| percent.min(100) as f32 / 100.0));
        let (power_limit, power_limit_max) = match &self.power_limit {
            Some(PowerLimitFiles::Cap { cap, cap_max }) => {
                (read_watts(cap, buf), read_watts(cap_max, buf))
            }
            // A `power1_max` of 0 is a limit switched off: there is none.
            Some(PowerLimitFiles::Max(max)) => {
                (read_watts(max, buf).filter(|watts| *watts != Ok(0.0)), None)
            }
            None => (None, None),
        };
        Readings {
            busy,
            vram: read_memory(&self.vram_used, &self.vram_total, buf),
            gtt: read_memory(&self.gtt_used, &self.gtt_total, buf),
            power_limit,
            power_limit_max,
            power: self.energy.as_mut().and_then(|energy| energy.read(at, buf)),
            clock: self.clock.as_ref().and_then(|path| {
                #[expect(clippy::cast_precision_loss, reason = "a clock in MHz is exact in f64")]
                let hertz = sysfs::read_optional::<u64>(path, buf)
                    .map(|mhz| mhz.map(|mhz| mhz as f64 * 1_000_000.0));
                hertz
            }),
        }
    }
}

/// A power attribute in watts: the kernel writes microwatts. `None` when
/// the driver does not write it.
fn read_watts(path: &Path, buf: &mut String) -> Option<Result<f64, Unavailable>> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a GPU's power in microwatts is far below f64's 2^53 exact range"
    )]
    let watts = sysfs::read_optional::<u64>(path, buf)
        .map(|microwatts| microwatts.map(|microwatts| microwatts as f64 / 1_000_000.0));
    watts
}

/// A memory pool's use from its two attributes: `None` when the driver
/// writes neither, and the first failure when one cannot be read or parsed
/// (one written without the other is missing, so unavailable).
fn read_memory(
    used: &Path,
    total: &Path,
    buf: &mut String,
) -> Option<Result<MemoryUse, Unavailable>> {
    let used = sysfs::read_optional(used, buf);
    let total = sysfs::read_optional(total, buf);
    if used.is_none() && total.is_none() {
        return None;
    }
    let missing = Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
    Some(used.unwrap_or(missing).and_then(|used| {
        Ok(MemoryUse {
            used,
            total: total.unwrap_or(missing)?,
        })
    }))
}
