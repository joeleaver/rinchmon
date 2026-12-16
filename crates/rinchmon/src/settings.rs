//! What the user chose in Settings, and the zoom, remembered between runs.
//!
//! They are kept in `rinchmon/settings` under the XDG config directory, one
//! `key = value` line each. A file that is missing, a line that cannot be
//! read and a key that is not known all leave that setting at its default:
//! the window always opens. Saving writes a new file beside the old one and
//! renames it over, so a crash never leaves half a file.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The colour scheme the window is drawn in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scheme {
    /// Breeze's light colours.
    Light,
    /// Breeze Dark's colours.
    #[default]
    Dark,
}

/// How often the window samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Interval {
    /// Twice a second.
    HalfSecond,
    /// Once a second.
    #[default]
    OneSecond,
    /// Every two seconds.
    TwoSeconds,
    /// Every five seconds.
    FiveSeconds,
}

/// How long the graphs reach back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Keep {
    /// Two minutes.
    TwoMinutes,
    /// Ten minutes.
    #[default]
    TenMinutes,
    /// An hour.
    OneHour,
}

/// How much an app tree shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Detail {
    /// The apps only, each with one or two figures.
    #[default]
    Simple,
    /// The apps and the processes in them, with every figure.
    Advanced,
}

impl Detail {
    /// Both choices, in the order the switch shows them.
    pub const ALL: [Self; 2] = [Self::Simple, Self::Advanced];

    /// Its name in the settings file, and the tree's `data-mode`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Advanced => "advanced",
        }
    }

    /// Its name on the switch.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Simple => "Simple",
            Self::Advanced => "Advanced",
        }
    }

    /// The choice called `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }
}

/// Every remembered setting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Settings {
    /// The colour scheme.
    pub scheme: Scheme,
    /// How often to sample.
    pub interval: Interval,
    /// How much history to keep.
    pub keep: Keep,
    /// The zoom the user last left the window at; `None` until they first
    /// zoom, or the window first opens on a screen too small for 100 %.
    pub zoom: Option<f64>,
    /// How much the Load panel's app tree shows.
    pub load_detail: Detail,
    /// How much the Memory panel's app tree shows.
    pub memory_detail: Detail,
}

/// Why the settings, or the layout, could not be saved.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// Neither `XDG_CONFIG_HOME` nor `HOME` is set, so there is nowhere to
    /// keep them.
    #[error("there is no config directory: neither XDG_CONFIG_HOME nor HOME is set")]
    NoConfigDirectory,
    /// The file or its directory could not be written.
    #[error("{path} could not be written: {source}")]
    Write {
        /// What could not be written.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

impl Interval {
    /// Every choice, in the order Settings lists them.
    pub const ALL: [Self; 4] = [
        Self::HalfSecond,
        Self::OneSecond,
        Self::TwoSeconds,
        Self::FiveSeconds,
    ];

    /// The time between samples.
    #[must_use]
    pub fn duration(self) -> Duration {
        match self {
            Self::HalfSecond => Duration::from_millis(500),
            Self::OneSecond => Duration::from_secs(1),
            Self::TwoSeconds => Duration::from_secs(2),
            Self::FiveSeconds => Duration::from_secs(5),
        }
    }

    /// Its name in the settings file, and its `<option>` value.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::HalfSecond => "0.5s",
            Self::OneSecond => "1s",
            Self::TwoSeconds => "2s",
            Self::FiveSeconds => "5s",
        }
    }

    /// How Settings shows it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::HalfSecond => "0.5 s",
            Self::OneSecond => "1 s",
            Self::TwoSeconds => "2 s",
            Self::FiveSeconds => "5 s",
        }
    }

    /// The choice called `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }
}

impl Keep {
    /// Every choice, in the order Settings lists them.
    pub const ALL: [Self; 3] = [Self::TwoMinutes, Self::TenMinutes, Self::OneHour];

    /// How far back the graphs reach.
    #[must_use]
    pub fn duration(self) -> Duration {
        match self {
            Self::TwoMinutes => Duration::from_secs(120),
            Self::TenMinutes => Duration::from_secs(600),
            Self::OneHour => Duration::from_secs(3_600),
        }
    }

    /// Its name in the settings file, and its `<option>` value.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::TwoMinutes => "2min",
            Self::TenMinutes => "10min",
            Self::OneHour => "1h",
        }
    }

    /// How Settings shows it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::TwoMinutes => "2 min",
            Self::TenMinutes => "10 min",
            Self::OneHour => "1 h",
        }
    }

    /// The choice called `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }
}

impl Scheme {
    /// Its name in the settings file, and the root's `data-scheme`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The scheme called `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Light, Self::Dark]
            .into_iter()
            .find(|scheme| scheme.key() == key)
    }
}

impl Settings {
    /// How many samples a history keeps: as many as `keep` holds at
    /// `interval`.
    #[must_use]
    pub fn capacity(self) -> usize {
        let samples = self.keep.duration().as_millis() / self.interval.duration().as_millis();
        usize::try_from(samples).unwrap_or(usize::MAX).max(1)
    }

    /// Settings read from `text`, a settings file's contents.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "scheme" => settings.scheme = Scheme::from_key(value).unwrap_or_default(),
                "interval" => settings.interval = Interval::from_key(value).unwrap_or_default(),
                "keep" => settings.keep = Keep::from_key(value).unwrap_or_default(),
                "load_detail" => settings.load_detail = Detail::from_key(value).unwrap_or_default(),
                "memory_detail" => {
                    settings.memory_detail = Detail::from_key(value).unwrap_or_default();
                }
                "zoom" => {
                    settings.zoom = value
                        .parse::<f64>()
                        .ok()
                        .filter(|zoom| zoom.is_finite() && *zoom > 0.0);
                }
                _ => {}
            }
        }
        settings
    }

    /// The settings kept in `path`, or the defaults where it has none.
    #[must_use]
    pub fn read(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    /// Writes them to `path`, replacing what was there in one step.
    ///
    /// # Errors
    ///
    /// [`SaveError::Write`] when the directory, the new file or the rename
    /// fails.
    pub fn write(self, path: &Path) -> Result<(), SaveError> {
        write_atomically(path, &self.to_string()).map_err(|source| SaveError::Write {
            path: path.to_owned(),
            source,
        })
    }

    /// The settings kept for this user, or the defaults.
    #[must_use]
    pub fn load() -> Self {
        file().map_or_else(Self::default, |path| Self::read(&path))
    }

    /// Keeps them for this user.
    ///
    /// # Errors
    ///
    /// [`SaveError::NoConfigDirectory`] when there is nowhere to keep them,
    /// and what [`Settings::write`] returns.
    pub fn save(self) -> Result<(), SaveError> {
        self.write(&file().ok_or(SaveError::NoConfigDirectory)?)
    }
}

impl fmt::Display for Settings {
    /// The settings file's contents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "scheme = {}", self.scheme.key())?;
        writeln!(f, "interval = {}", self.interval.key())?;
        writeln!(f, "keep = {}", self.keep.key())?;
        writeln!(f, "load_detail = {}", self.load_detail.key())?;
        writeln!(f, "memory_detail = {}", self.memory_detail.key())?;
        if let Some(zoom) = self.zoom {
            writeln!(f, "zoom = {zoom}")?;
        }
        Ok(())
    }
}

/// Writes `text` to `path` in one step: to a new file beside it, renamed
/// over it, so a crash never leaves half a file. Makes the directory first.
pub(crate) fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// Where this user's settings are kept: `$XDG_CONFIG_HOME/rinchmon/settings`,
/// or `~/.config/rinchmon/settings`.
#[must_use]
pub fn file() -> Option<PathBuf> {
    let absolute = |value: std::ffi::OsString| {
        let path = PathBuf::from(value);
        path.is_absolute().then_some(path)
    };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .and_then(absolute)
        .or_else(|| {
            std::env::var_os("HOME")
                .and_then(absolute)
                .map(|home| home.join(".config"))
        })?;
    Some(config.join("rinchmon").join("settings"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            Settings::read(&root.path().join("settings")),
            Settings::default()
        );
    }

    #[test]
    fn settings_written_are_read_back() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rinchmon").join("settings");
        let settings = Settings {
            scheme: Scheme::Light,
            interval: Interval::HalfSecond,
            keep: Keep::OneHour,
            zoom: Some(0.9),
            load_detail: Detail::Advanced,
            memory_detail: Detail::Simple,
        };
        settings.write(&path).unwrap();
        assert_eq!(Settings::read(&path), settings);
        assert!(!root.path().join("rinchmon").join("settings.new").exists());
    }

    #[test]
    fn what_cannot_be_read_is_left_at_its_default() {
        let settings = Settings::parse(
            "scheme = mauve\ninterval=2s\nnonsense\nkeep = forever\nzoom = -1\nfuture = 3\nload_detail = all\nmemory_detail = advanced\n",
        );
        assert_eq!(
            settings,
            Settings {
                interval: Interval::TwoSeconds,
                memory_detail: Detail::Advanced,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn the_history_holds_the_time_kept() {
        let at = |interval, keep| {
            Settings {
                interval,
                keep,
                ..Settings::default()
            }
            .capacity()
        };
        assert_eq!(at(Interval::OneSecond, Keep::TenMinutes), 600);
        assert_eq!(at(Interval::HalfSecond, Keep::OneHour), 7_200);
        assert_eq!(at(Interval::FiveSeconds, Keep::TwoMinutes), 24);
    }
}
