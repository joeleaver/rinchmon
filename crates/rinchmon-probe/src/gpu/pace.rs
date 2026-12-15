//! How often a card's reads that take a runtime-PM reference may be made,
//! so that rinchmon is never what keeps a GPU awake.
//!
//! A card under runtime PM suspends once it has been idle for its
//! autosuspend delay. Many of a GPU driver's attributes take a runtime-PM
//! reference to answer, and dropping it (`pm_runtime_put_autosuspend`)
//! marks the card busy, so the delay starts again: a monitor reading them
//! every second would keep the card awake for good. Which reads take one,
//! from the drivers' source:
//!
//! - **amdgpu:** every sensor, `pp_*` and hwmon read, through
//!   `amdgpu_pm_get_access_if_active` (`drivers/gpu/drm/amd/pm/amdgpu_pm.c`).
//!   Its `mem_info_*` reads take none.
//! - **i915:** `gt_act_freq_mhz` (`intel_rps_read_actual_frequency`) and its
//!   hwmon reads (`i915_hwmon.c`, `with_intel_runtime_pm`). Its clients'
//!   `fdinfo` takes none (`i915_drm_client.c`).
//! - **xe:** `act_freq` (`xe_gt_freq.c`), its hwmon reads (`xe_hwmon.c`),
//!   and its clients' `fdinfo` (`xe_drm_client.c`, `show_run_ticks`).
//! - **nouveau:** its hwmon reads take none (`nouveau_hwmon.c`).
//! - **nvidia:** NVML; see `gpu/nvml.rs`.
//!
//! Any other driver is taken to: a monitor that wrongly holds back a read
//! shows a slower figure, one that wrongly makes it drains a battery.
//!
//! The rule: on a card whose `power/control` is `auto` and which has an
//! autosuspend delay, those reads are made only while it is awake
//! (`power/runtime_status`, which takes no reference, is read every
//! sample), and no sooner than [`interval`] after the last. By then a card
//! nothing else uses has suspended. The values read are held, with their
//! age, in between. A card whose `power/control` is `on`, or with no
//! autosuspend delay (`autosuspend_delay_ms` negative or not written),
//! cannot be kept from suspending by a read, and is read every sample.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::sysfs;

/// How often a card's runtime-PM policy is read again: the user can change
/// it at any time.
pub(crate) const POLICY_EVERY: Duration = Duration::from_secs(10);

/// The least time added to a card's autosuspend delay before it is read
/// again: reading at the delay itself would race the card's timer.
const MARGIN: Duration = Duration::from_secs(1);

/// Which of a driver's reads take a runtime-PM reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Takes {
    /// Its sysfs attributes and hwmon chip.
    pub(crate) device: bool,
    /// Its DRM clients' `fdinfo`.
    pub(crate) clients: bool,
}

/// Which of `driver`'s reads take a runtime-PM reference, as the module
/// documentation gives them from the drivers' source.
pub(crate) fn takes(driver: Option<&str>) -> Takes {
    match driver {
        // amdgpu: every sensor and hwmon read (`amd/pm/amdgpu_pm.c`); its
        // clients are read for their VRAM (its busy share is its own) and,
        // as the module documentation does not list them as taking none,
        // are presumed to take one, as any other driver's.
        // xe: `xe_gt_freq.c`, `xe_hwmon.c`, `xe_drm_client.c`.
        // Any other driver: presumed to take a reference.
        // i915: `i915_hwmon.c` and `gt/intel_rps.c` take one;
        // `i915_drm_client.c` takes none.
        Some("i915") => Takes {
            device: true,
            clients: false,
        },
        // nouveau: `nouveau_hwmon.c` takes none.
        Some("nouveau") => Takes {
            device: false,
            clients: true,
        },
        _ => Takes {
            device: true,
            clients: true,
        },
    }
}

/// The least time between reads that take a runtime-PM reference, for a
/// card whose `power/control` reads `control` and `autosuspend_delay_ms`
/// reads `delay`: about one and a half delays, and at least a second more
/// than one. `None` when a read cannot keep the card awake, so it may be
/// read every sample: its runtime PM is off (`on`, or no `power/control`),
/// or it has no autosuspend delay to restart (a negative delay, which
/// stops it suspending at all, or none written).
pub(crate) fn interval(control: Option<&str>, delay: Option<i64>) -> Option<Duration> {
    if control.map(str::trim) != Some("auto") {
        return None;
    }
    let delay = Duration::from_millis(u64::try_from(delay?).ok()?);
    Some((delay + delay / 2).max(delay + MARGIN))
}

/// When one card's paced reads may be made.
#[derive(Debug, Clone)]
pub(crate) struct Pace {
    control: PathBuf,
    delay: PathBuf,
    /// The least time between paced reads; `None`: every sample.
    every: Option<Duration>,
    /// Whether the card can runtime suspend: its runtime PM is on and no
    /// negative delay stops it. A card with no delay written suspends as
    /// soon as it is idle, so its reads are not paced, but nothing may be
    /// held open on it.
    may_suspend: bool,
    /// When the policy is next read.
    next_policy: Option<Instant>,
    /// When the paced reads were last made.
    last: Option<Instant>,
}

impl Pace {
    /// The pace of the device at `device`, whose policy is read at the
    /// first [`update`](Self::update).
    pub(crate) fn new(device: &Path) -> Self {
        Self {
            control: device.join("power/control"),
            delay: device.join("power/autosuspend_delay_ms"),
            every: None,
            may_suspend: false,
            next_policy: None,
            last: None,
        }
    }

    /// Reads the card's policy again, `at`, when it is due. An attribute
    /// that cannot be read is taken as not written: a card whose runtime
    /// PM cannot be read has none the probe can see.
    pub(crate) fn update(&mut self, at: Instant, buf: &mut String) {
        if self.next_policy.is_some_and(|due| at < due) {
            return;
        }
        self.next_policy = Some(at + POLICY_EVERY);
        let control = sysfs::read_attr(&self.control, buf).is_ok();
        let auto = control && buf.trim() == "auto";
        let delay = sysfs::read_value::<i64>(&self.delay, buf).ok();
        self.every = interval(auto.then_some("auto"), delay);
        self.may_suspend = auto && delay.is_none_or(|delay| delay >= 0);
    }

    /// Whether the paced reads may be made `at`: they are not paced, have
    /// not been made, or were last made at least the interval before.
    pub(crate) fn due(&self, at: Instant) -> bool {
        match (self.every, self.last) {
            (Some(every), Some(last)) => at
                .checked_duration_since(last)
                .is_none_or(|since| since >= every),
            _ => true,
        }
    }

    /// Records that the paced reads were made `at`.
    pub(crate) fn made(&mut self, at: Instant) {
        self.last = Some(at);
    }

    /// The least time between paced reads, when they are paced.
    pub(crate) fn every(&self) -> Option<Duration> {
        self.every
    }

    /// Whether the card can runtime suspend, as its policy was last read.
    pub(crate) fn may_suspend(&self) -> bool {
        self.may_suspend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_under_runtime_pm_is_read_after_one_and_a_half_delays() {
        assert_eq!(
            interval(Some("auto\n"), Some(10_000)),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            interval(Some("auto"), Some(500)),
            Some(Duration::from_millis(1_500)),
            "at least a second more than the delay"
        );
        assert_eq!(
            interval(Some("auto"), Some(0)),
            Some(Duration::from_secs(1))
        );
    }

    #[test]
    fn a_card_a_read_cannot_keep_awake_is_read_every_sample() {
        assert_eq!(interval(Some("on"), Some(10_000)), None, "runtime PM off");
        assert_eq!(interval(None, Some(10_000)), None, "no runtime PM");
        assert_eq!(interval(Some("auto"), Some(-1)), None, "never suspends");
        assert_eq!(interval(Some("auto"), None), None, "no autosuspend");
    }

    #[test]
    fn a_due_read_waits_out_the_interval() {
        let dir = tempfile::tempdir().expect("a directory");
        let power = dir.path().join("power");
        std::fs::create_dir(&power).expect("a directory");
        std::fs::write(power.join("control"), "auto\n").expect("a file");
        std::fs::write(power.join("autosuspend_delay_ms"), "10000\n").expect("a file");
        let mut pace = Pace::new(dir.path());
        let mut buf = String::new();
        let start = Instant::now();
        pace.update(start, &mut buf);
        assert_eq!(pace.every(), Some(Duration::from_secs(15)));
        assert!(pace.due(start), "never read");
        pace.made(start);
        assert!(!pace.due(start + Duration::from_secs(14)));
        assert!(pace.due(start + Duration::from_secs(15)));

        // The user switches runtime PM off: seen at the next policy read.
        std::fs::write(power.join("control"), "on\n").expect("a file");
        pace.update(start + Duration::from_secs(5), &mut buf);
        assert_eq!(pace.every(), Some(Duration::from_secs(15)), "not due yet");
        pace.update(start + POLICY_EVERY, &mut buf);
        assert_eq!(pace.every(), None);
        assert!(pace.due(start + POLICY_EVERY));
    }
}
