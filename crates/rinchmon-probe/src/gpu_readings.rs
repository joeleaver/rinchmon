//! What a GPU's sample reads: its attributes' paths, found when the card
//! is, and the readings taken from them.

use std::path::{Path, PathBuf};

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
    /// The hwmon chip's power limit, and when it has one, the most it can
    /// be raised to; `None` when the card has no chip, or its chip neither.
    power_limit: Option<(PathBuf, Option<PathBuf>)>,
}

/// Which of a hwmon chip's attributes in `dir` hold its power limit, by the
/// hwmon ABI: `power1_cap` with its `power1_cap_max` (amdgpu, and nouveau
/// on some boards), or else `power1_max` (i915 and xe: the sustained limit,
/// PL1). A chip that cannot say whether it has a cap is read for it, so the
/// failure shows.
fn power_limit_files(dir: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let cap = dir.join("power1_cap");
    if sysfs::exists(&cap).unwrap_or(true) {
        return Some((cap, Some(dir.join("power1_cap_max"))));
    }
    let max = dir.join("power1_max");
    sysfs::exists(&max).unwrap_or(true).then_some((max, None))
}

impl GpuPaths {
    pub(crate) fn new(device: &Path, hwmon_dir: Option<&Path>) -> Self {
        Self {
            power_limit: hwmon_dir.and_then(power_limit_files),
            runtime_status: device.join("power/runtime_status"),
            busy_percent: device.join("gpu_busy_percent"),
            vram_used: device.join("mem_info_vram_used"),
            vram_total: device.join("mem_info_vram_total"),
            gtt_used: device.join("mem_info_gtt_used"),
            gtt_total: device.join("mem_info_gtt_total"),
        }
    }

    /// Reads the card's attributes now. The card must be awake: reading a
    /// sleeping card wakes it.
    pub(crate) fn read(&self, buf: &mut String) -> Readings {
        #[expect(clippy::cast_precision_loss, reason = "a percentage is exact in f32")]
        let busy = sysfs::read_optional::<u32>(&self.busy_percent, buf)
            .map(|busy| busy.map(|percent| percent.min(100) as f32 / 100.0));
        let (power_limit, power_limit_max) = match &self.power_limit {
            Some((limit, max)) => (
                read_watts(limit, buf),
                max.as_ref().and_then(|max| read_watts(max, buf)),
            ),
            None => (None, None),
        };
        Readings {
            busy,
            vram: read_memory(&self.vram_used, &self.vram_total, buf),
            gtt: read_memory(&self.gtt_used, &self.gtt_total, buf),
            power_limit,
            power_limit_max,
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
