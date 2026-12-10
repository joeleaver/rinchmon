//! A hwmon sensor's own limit: its critical limit (`_crit`), or else its
//! maximum (`_max`), by the hwmon ABI
//! (`Documentation/hwmon/sysfs-interface.rst`).

use std::path::{Path, PathBuf};

use crate::sensors::{LimitKind, SensorKind, SensorLimit};
use crate::sysfs;

/// What the NVM Express hwmon driver writes for a temperature threshold
/// the drive leaves unset: `0xFFFF` kelvin, in millidegrees Celsius
/// (65 261.85 °C).
const NVME_UNSET_THRESHOLD: i64 = 65_535_000 - 273_150;

/// Whether a limit the driver wrote is one the device leaves unset rather
/// than a limit: NVM Express's `0xFFFF` kelvin, or a temperature limit at
/// or below 0 °C, which is what Super I/O chips (`nct6775`, `it87`) show
/// for a limit the firmware never set. No hardware protects itself at or
/// below freezing.
fn is_unset(kind: SensorKind, raw: i64) -> bool {
    kind == SensorKind::Temperature && (raw == NVME_UNSET_THRESHOLD || raw <= 0)
}

/// Where one sensor's limits are, and whether its limit is known yet.
#[derive(Debug, Clone)]
pub(crate) struct LimitFiles {
    /// Its `_crit` file, when the driver writes one.
    crit: Option<PathBuf>,
    /// Its `_max` file, when the driver writes one.
    max: Option<PathBuf>,
    /// Whether its limit has been read, or found not to be there: it is
    /// not read again until the chip is found again.
    settled: bool,
}

impl LimitFiles {
    /// The limit files of the input `{prefix}{index}` in `dir`, given the
    /// chip's attribute `names`.
    pub(crate) fn find(dir: &Path, names: &[String], prefix: &str, index: u32) -> Self {
        let file = |suffix: &str| {
            let name = format!("{prefix}{index}_{suffix}");
            names.contains(&name).then(|| dir.join(name))
        };
        let (crit, max) = (file("crit"), file("max"));
        Self {
            settled: crit.is_none() && max.is_none(),
            crit,
            max,
        }
    }

    /// The sensor's limit before it is read: which one it will be, if the
    /// driver writes either.
    pub(crate) fn unread(&self) -> Option<SensorLimit> {
        let kind = if self.crit.is_some() {
            LimitKind::Critical
        } else {
            self.max.as_ref()?;
            LimitKind::Max
        };
        Some(SensorLimit { kind, raw: None })
    }

    /// Reads the limit into `limit`, unless it is settled: the critical
    /// limit, or the maximum when there is no critical limit or it is
    /// unset. A limit that could not be read is read again next time; one
    /// read, or found unset, is kept.
    pub(crate) fn sample(
        &mut self,
        kind: SensorKind,
        limit: &mut Option<SensorLimit>,
        buf: &mut String,
    ) {
        if self.settled {
            return;
        }
        let files = [
            (LimitKind::Critical, &self.crit),
            (LimitKind::Max, &self.max),
        ];
        let mut found = None;
        for (limit_kind, path) in files {
            let Some(path) = path else { continue };
            match sysfs::read_value(path, buf) {
                Ok(raw) if is_unset(kind, raw) => {}
                raw => {
                    found = Some(SensorLimit {
                        kind: limit_kind,
                        raw: Some(raw),
                    });
                    break;
                }
            }
        }
        self.settled = !matches!(
            found,
            Some(SensorLimit {
                raw: Some(Err(_)),
                ..
            })
        );
        *limit = found;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_temperature_limits_are_recognised() {
        assert!(is_unset(SensorKind::Temperature, 65_261_850));
        assert!(is_unset(SensorKind::Temperature, 0));
        assert!(is_unset(SensorKind::Temperature, -5_000));
        assert!(!is_unset(SensorKind::Temperature, 85_000));
        assert!(!is_unset(SensorKind::Fan, 0), "only temperatures");
    }
}
