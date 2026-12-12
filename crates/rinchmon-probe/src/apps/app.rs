//! An app as the tracker keeps it: its name, its units and their cgroup
//! readings, what its processes use, and its history.

use std::time::Instant;

use super::cgroup::CgroupStats;
use super::group::UnitKind;
use super::history::History;
use super::tree::Totals;

/// What sort of app it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppKind {
    /// A systemd unit (or the units of one launch), of the given kind.
    Unit(UnitKind),
    /// Processes outside any unit, grouped under the one that heads them.
    Processes,
    /// The kernel's threads.
    Kernel,
}

/// What identifies an app from one sample to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Key {
    /// Units, each by its cgroup path ([`App::units`]).
    Units,
    /// Processes headed by the process with this pid and start time.
    Root(u32, u64),
    /// The kernel's threads.
    Kernel,
}

/// A systemd unit an app is made of, with its cgroup's readings.
#[derive(Debug, Clone)]
pub struct Unit {
    pub(super) path: String,
    pub(super) stats: Option<CgroupStats>,
    pub(super) last_cpu: Option<(Instant, u64)>,
    /// Whether its cgroup has been read since it appeared.
    pub(super) read: bool,
    /// Whether a process was in it at this update.
    pub(super) seen: bool,
}

impl Unit {
    /// A unit with cgroup path `path`, whose cgroup has accounting files to
    /// read when `accounted`.
    pub(super) fn new(path: &str, accounted: bool) -> Self {
        Self {
            path: path.to_owned(),
            stats: accounted.then(CgroupStats::default),
            last_cpu: None,
            read: false,
            seen: true,
        }
    }

    /// Its cgroup path, such as
    /// `/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.konsole-2574662.scope`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Its cgroup's own accounting at the last sample, in the cgroup v2
    /// hierarchy; `None` on a system without one (cgroup v1 alone, where
    /// systemd's own hierarchy still names the unit).
    #[must_use]
    pub fn cgroup(&self) -> Option<&CgroupStats> {
        self.stats.as_ref()
    }
}

/// An app: a group of processes, named the way people think of it.
#[derive(Debug, Clone)]
pub struct App {
    pub(super) key: Key,
    pub(super) kind: AppKind,
    pub(super) name: String,
    pub(super) desktop_id: Option<String>,
    pub(super) flatpak: bool,
    /// Whether its name is its desktop entry's.
    pub(super) named_by_entry: bool,
    /// Its units, the one it was first seen in first; empty for an app
    /// that is not a unit.
    pub(super) units: Vec<Unit>,
    pub(super) totals: Totals,
    pub(super) first_root: Option<usize>,
    pub(super) history: History,
    pub(super) seen: bool,
}

impl App {
    /// A new app with no units, totals or history yet.
    pub(super) fn new(key: Key, kind: AppKind, name: String) -> Self {
        Self {
            key,
            kind,
            name,
            desktop_id: None,
            flatpak: false,
            named_by_entry: false,
            units: Vec::new(),
            totals: Totals::default(),
            first_root: None,
            history: History::unallocated(),
            seen: false,
        }
    }

    /// Its name: a desktop app's from its desktop entry, a unit's from the
    /// unit, a group of processes' from the program heading it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What sort of app it is.
    #[must_use]
    pub fn kind(&self) -> AppKind {
        self.kind
    }

    /// The cgroup path of its first unit, for a unit: what identifies it.
    #[must_use]
    pub fn cgroup_path(&self) -> Option<&str> {
        self.units.first().map(Unit::path)
    }

    /// The units it is made of, its first first. An app is one unit, or
    /// the units of one launch an app split across: Chromium moves its
    /// browser process into a scope of its own after its first children
    /// started in the launcher's unit. Two app units are one launch when a
    /// process in one is the parent of a process in the other and both are
    /// named the same from their desktop entries; they stay one app while
    /// either has a process. Empty for an app that is not a unit.
    #[must_use]
    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The desktop entry id its unit carries (`org.kde.konsole`), for an
    /// app started from a launcher. Several instances of one app (two
    /// Konsole windows started apart) are apps of their own with the same
    /// id.
    #[must_use]
    pub fn desktop_id(&self) -> Option<&str> {
        self.desktop_id.as_deref()
    }

    /// Whether it is a Flatpak.
    #[must_use]
    pub fn is_flatpak(&self) -> bool {
        self.flatpak
    }

    /// What its processes use, added up.
    #[must_use]
    pub fn totals(&self) -> &Totals {
        &self.totals
    }

    /// Its first root process (one whose parent is outside the app), as an
    /// index into the processes; the others follow through
    /// [`Node::next_sibling`](super::Node::next_sibling).
    #[must_use]
    pub fn first_root(&self) -> Option<usize> {
        self.first_root
    }

    /// Its history: its memory, one value a sample.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The index in [`units`](Self::units) of its unit at `path`.
    pub(super) fn unit_at(&self, path: &str) -> Option<usize> {
        // One unit, nearly always: no need to compare the path.
        if self.units.len() == 1 {
            return Some(0);
        }
        self.units.iter().position(|unit| unit.path == path)
    }
}
