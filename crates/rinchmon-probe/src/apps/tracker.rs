//! Grouping each sample's processes into apps, and keeping each app's
//! cgroup readings and history from one sample to the next.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use super::cgroup::{CgroupFiles, CgroupReads, CgroupStats};
use super::desktop::{desktop_dirs, lookup_name};
use super::group::{Grouping, UnitKind, grouping};
use super::history::History;
use super::naming::{desktop_id, fallback_name, program, unit_name};
use super::tree::{self, Node, Totals};
use crate::process::{CgroupHierarchy, Process};
use crate::source::Source;

/// How many histories of apps that went away are kept for new ones.
const SPARE_HISTORIES: usize = 64;

/// What sort of app it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppKind {
    /// A systemd unit, of the given kind.
    Unit(UnitKind),
    /// Processes outside any unit, grouped under the one that heads them.
    Processes,
    /// The kernel's threads.
    Kernel,
}

/// What identifies an app from one sample to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    /// A unit, by its cgroup path.
    Cgroup(String),
    /// Processes headed by the process with this pid and start time.
    Root(u32, u64),
    /// The kernel's threads.
    Kernel,
}

/// An app: a group of processes, named the way people think of it.
#[derive(Debug, Clone)]
pub struct App {
    key: Key,
    kind: AppKind,
    name: String,
    desktop_id: Option<String>,
    flatpak: bool,
    cgroup: Option<CgroupStats>,
    last_cpu: Option<(Instant, u64)>,
    /// Whether its cgroup has been read since it appeared.
    cgroup_read: bool,
    totals: Totals,
    first_root: Option<usize>,
    history: History,
    seen: bool,
}

impl App {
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

    /// Its cgroup path, for a unit.
    #[must_use]
    pub fn cgroup_path(&self) -> Option<&str> {
        match &self.key {
            Key::Cgroup(path) => Some(path),
            Key::Root(..) | Key::Kernel => None,
        }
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

    /// Its cgroup's own accounting at the last sample, for a unit in the
    /// cgroup v2 hierarchy; `None` on a system without one (cgroup v1
    /// alone, where systemd's own hierarchy still names the unit).
    #[must_use]
    pub fn cgroup(&self) -> Option<&CgroupStats> {
        self.cgroup.as_ref()
    }

    /// What its processes use, added up.
    #[must_use]
    pub fn totals(&self) -> &Totals {
        &self.totals
    }

    /// Its first root process (one whose parent is outside the app), as an
    /// index into the processes; the others follow through
    /// [`Node::next_sibling`].
    #[must_use]
    pub fn first_root(&self) -> Option<usize> {
        self.first_root
    }

    /// Its history, one value a sample.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.history
    }
}

/// Groups each sample's processes into apps, and keeps each app's cgroup
/// readings and history.
///
/// While the same apps stay, an update allocates nothing; a new app
/// allocates its name and key once, and reuses the history of one that
/// went away, in an earlier update or the same one.
#[derive(Debug)]
pub struct AppTracker {
    cgroups: CgroupFiles,
    desktop_dirs: Vec<PathBuf>,
    capacity: usize,
    apps: Vec<App>,
    by_cgroup: HashMap<String, usize>,
    by_root: HashMap<(u32, u64), usize>,
    kernel: Option<usize>,
    spare: Vec<History>,
    resolved: Vec<usize>,
    chain: Vec<usize>,
    remap: Vec<usize>,
    nodes: Vec<Node>,
    scratch: tree::Scratch,
}

/// A process not yet put in an app.
const UNRESOLVED: usize = usize::MAX;

impl AppTracker {
    /// A tracker of the apps on `source`, keeping `history` samples of
    /// each, and finding apps' names in the desktop entries the XDG base
    /// directory variables point to.
    #[must_use]
    pub fn new(source: &Source, history: usize) -> Self {
        Self {
            cgroups: CgroupFiles::new(source),
            desktop_dirs: desktop_dirs(source),
            capacity: history,
            apps: Vec::new(),
            by_cgroup: HashMap::new(),
            by_root: HashMap::new(),
            kernel: None,
            spare: Vec::new(),
            resolved: Vec::new(),
            chain: Vec::new(),
            remap: Vec::new(),
            nodes: Vec::new(),
            scratch: tree::Scratch::default(),
        }
    }

    /// Finds apps' names in the desktop entries in `dirs`, in order,
    /// instead.
    #[must_use]
    pub fn with_desktop_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.desktop_dirs = dirs;
        self
    }

    /// The apps at the last update, in the order they were first seen.
    #[must_use]
    pub fn apps(&self) -> &[App] {
        &self.apps
    }

    /// Each process's place in its app's tree at the last update, in the
    /// order of the processes it was given.
    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Groups `processes` (in order of pid, as a
    /// [`ProcessReader`](crate::process::ProcessReader) gives them) into
    /// apps, and adds a value to each app's history. `at` is when the
    /// processes were read.
    ///
    /// `reads` says which of each unit's cgroup files are read again (six
    /// files an app, a third of the cost of an update on a desktop). An
    /// app that appeared since the last update has them all read; the
    /// others keep what they last read, which their
    /// [`CgroupStats::cpu_using`] is taken over.
    pub fn update(&mut self, processes: &[Process], at: Instant, reads: CgroupReads) {
        for app in &mut self.apps {
            app.seen = false;
        }
        self.resolve(processes);
        self.drop_unseen();
        self.give_histories();
        self.nodes.clear();
        self.nodes.extend(self.resolved.iter().map(|&app| Node {
            app: self.remap[app],
            ..Node::default()
        }));
        tree::link(processes, &mut self.nodes, &mut self.scratch);
        for app in &mut self.apps {
            app.totals = Totals::default();
            app.first_root = None;
        }
        for index in (0..self.nodes.len()).rev() {
            let node = &mut self.nodes[index];
            if node.parent.is_none() {
                let app = &mut self.apps[node.app];
                node.next_sibling = app.first_root;
                app.first_root = Some(index);
                app.totals.add(&node.subtree);
            }
        }
        for app in &mut self.apps {
            if let (Key::Cgroup(path), Some(stats)) = (&app.key, &mut app.cgroup)
                && (reads != CgroupReads::New || !app.cgroup_read)
            {
                let memory_stat = reads == CgroupReads::All || !app.cgroup_read;
                self.cgroups
                    .read(path, stats, &mut app.last_cpu, at, memory_stat);
                app.cgroup_read = true;
            }
            let totals = &app.totals;
            app.history.ram.push(totals.ram);
            app.history.swap.push(totals.swap);
            app.history.using.push(totals.using);
        }
    }

    /// Puts each process in an app, making the apps not seen before.
    fn resolve(&mut self, processes: &[Process]) {
        self.resolved.clear();
        self.resolved.resize(processes.len(), UNRESOLVED);
        for start in 0..processes.len() {
            self.chain.clear();
            let mut at = start;
            let app = loop {
                if self.resolved[at] != UNRESOLVED {
                    break self.resolved[at];
                }
                if let Some(app) = self.own_app(&processes[at]) {
                    self.resolved[at] = app;
                    break app;
                }
                self.chain.push(at);
                let ppid = processes[at].stat().ppid;
                let parent = processes
                    .binary_search_by_key(&ppid, Process::pid)
                    .ok()
                    .filter(|&parent| {
                        ppid > 1
                            && parent != at
                            && !processes[parent].stat().kernel_thread
                            && self.chain.len() <= processes.len()
                    });
                match parent {
                    Some(parent) => at = parent,
                    None => break self.root_app(&processes[at]),
                }
            };
            for &index in &self.chain {
                self.resolved[index] = app;
            }
        }
    }

    /// The app a process is in by itself: the kernel's, or its unit's.
    /// `None` when it is grouped by its parents.
    fn own_app(&mut self, process: &Process) -> Option<usize> {
        if process.stat().kernel_thread {
            let app = *self.kernel.get_or_insert_with(|| {
                push_app(
                    &mut self.apps,
                    App {
                        key: Key::Kernel,
                        kind: AppKind::Kernel,
                        name: "Kernel".to_owned(),
                        desktop_id: None,
                        flatpak: false,
                        cgroup: None,
                        last_cpu: None,
                        cgroup_read: false,
                        totals: Totals::default(),
                        first_root: None,
                        history: History::unallocated(),
                        seen: false,
                    },
                )
            });
            self.apps[app].seen = true;
            return Some(app);
        }
        let Ok(Some(path)) = process.cgroup() else {
            return None;
        };
        // Only a cgroup in the v2 hierarchy has accounting files to read.
        let accounted = path.hierarchy == CgroupHierarchy::Unified && self.cgroups.has_hierarchy();
        let Grouping::Unit { cgroup, unit, kind } = grouping(path.path) else {
            return None;
        };
        let app = if let Some(&app) = self.by_cgroup.get(cgroup) {
            app
        } else {
            let (name, desktop_id, flatpak) = self.name_unit(unit, kind);
            let app = push_app(
                &mut self.apps,
                App {
                    key: Key::Cgroup(cgroup.to_owned()),
                    kind: AppKind::Unit(kind),
                    name,
                    desktop_id,
                    flatpak,
                    cgroup: accounted.then(CgroupStats::default),
                    last_cpu: None,
                    cgroup_read: false,
                    totals: Totals::default(),
                    first_root: None,
                    history: History::unallocated(),
                    seen: false,
                },
            );
            self.by_cgroup.insert(cgroup.to_owned(), app);
            app
        };
        self.apps[app].seen = true;
        Some(app)
    }

    /// The app headed by `process`, which is outside any unit and has no
    /// parent but the first process.
    fn root_app(&mut self, process: &Process) -> usize {
        let id = process.id();
        let app = if let Some(&app) = self.by_root.get(&id) {
            app
        } else {
            let name = program(process.args(), process.comm()).0.to_owned();
            let app = push_app(
                &mut self.apps,
                App {
                    key: Key::Root(id.0, id.1),
                    kind: AppKind::Processes,
                    name,
                    desktop_id: None,
                    flatpak: false,
                    cgroup: None,
                    last_cpu: None,
                    cgroup_read: false,
                    totals: Totals::default(),
                    first_root: None,
                    history: History::unallocated(),
                    seen: false,
                },
            );
            self.by_root.insert(id, app);
            app
        };
        self.apps[app].seen = true;
        app
    }

    /// A unit's name, its desktop entry id and whether it is a Flatpak.
    fn name_unit(&self, unit: &str, kind: UnitKind) -> (String, Option<String>, bool) {
        if kind == UnitKind::App
            && let Some((id, flatpak)) = desktop_id(unit)
        {
            let name = lookup_name(&self.desktop_dirs, &id)
                .unwrap_or_else(|| fallback_name(&id).to_owned());
            return (name, Some(id), flatpak);
        }
        (unit_name(unit), None, false)
    }

    /// Gives each app made in this update a history of `capacity` samples:
    /// one kept from an app that went away, in this update or an earlier
    /// one, or a new one when none is kept. Run after
    /// [`drop_unseen`](Self::drop_unseen), so that an app that takes the
    /// place of one going away in the same update takes its history too:
    /// the histories held are then as many as the most apps there have been
    /// at once, rather than that plus the apps new in any one update.
    fn give_histories(&mut self) {
        for app in &mut self.apps {
            if !app.history.is_allocated() {
                app.history = match self.spare.pop() {
                    Some(mut history) => {
                        history.clear();
                        history
                    }
                    None => {
                        eprintln!(
                            "DIAG new history for {:?} {:?}; apps now: {:?}",
                            app.name,
                            app.key,
                            names(&self.by_cgroup, &self.by_root, self.kernel)
                        );
                        History::new(self.capacity)
                    }
                };
            }
        }
    }

    /// Removes the apps no process is in any more, keeping their histories
    /// for new apps, and fills `remap` with each app's new index.
    fn drop_unseen(&mut self) {
        self.remap.clear();
        let mut kept = 0;
        for index in 0..self.apps.len() {
            if self.apps[index].seen {
                self.apps.swap(kept, index);
                self.remap.push(kept);
                kept += 1;
            } else {
                self.remap.push(UNRESOLVED);
            }
        }
        // Each index moved by the swaps above held an app that was kept;
        // the apps past `kept` are the ones to drop.
        for app in self.apps.drain(kept..) {
            match &app.key {
                Key::Cgroup(path) => {
                    self.by_cgroup.remove(path.as_str());
                }
                Key::Root(pid, start) => {
                    self.by_root.remove(&(*pid, *start));
                }
                Key::Kernel => self.kernel = None,
            }
            if self.spare.len() < SPARE_HISTORIES
                && app.history.ram.capacity() == self.capacity.max(1)
            {
                self.spare.push(app.history);
            }
        }
        for (index, app) in self.apps.iter().enumerate() {
            let slot = match &app.key {
                Key::Cgroup(path) => self.by_cgroup.get_mut(path.as_str()),
                Key::Root(pid, start) => self.by_root.get_mut(&(*pid, *start)),
                Key::Kernel => self.kernel.as_mut(),
            };
            if let Some(slot) = slot {
                *slot = index;
            }
        }
    }
}

/// Adds `app`, returning its index. Its history is given after the apps
/// that went away have given theirs back
/// ([`AppTracker::give_histories`]).
fn push_app(apps: &mut Vec<App>, app: App) -> usize {
    apps.push(app);
    apps.len() - 1
}

#[cfg(test)]
#[path = "tracker_tests.rs"]
mod tests;

fn names(
    by_cgroup: &HashMap<String, usize>,
    by_root: &HashMap<(u32, u64), usize>,
    kernel: Option<usize>,
) -> String {
    format!(
        "cgroups {:?} roots {:?} kernel {:?}",
        by_cgroup.keys().map(|k| k.rsplit('/').next().unwrap_or(k)).collect::<Vec<_>>(),
        by_root.keys().collect::<Vec<_>>(),
        kernel
    )
}
