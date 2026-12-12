//! Grouping each sample's processes into apps, and keeping each app's
//! cgroup readings and history from one sample to the next.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use super::app::{App, AppKind, Key, Unit};
use super::cgroup::{CgroupFiles, CgroupReads};
use super::desktop::{desktop_dirs, lookup_name};
use super::group::{Grouping, UnitKind, grouping};
use super::history::History;
use super::naming::{desktop_id, fallback_name, program, unit_name};
use super::tree::{self, Node, Totals};
use crate::process::{CgroupHierarchy, Process};
use crate::room::make_room;
use crate::source::Source;

/// How many histories of apps that went away are kept for new ones.
const SPARE_HISTORIES: usize = 64;

/// Groups each sample's processes into apps, and keeps each app's cgroup
/// readings and history.
///
/// An app started from a launcher is the units of one launch: its own,
/// and any other app unit of the same name that one of its processes is
/// the parent of a process in ([`App::units`]).
///
/// While the same apps stay, an update allocates nothing; a new app
/// allocates its name and key once, and reuses the history of one that
/// went away, in an earlier update or the same one.
#[derive(Debug)]
pub struct AppTracker {
    cgroups: CgroupFiles,
    desktop_dirs: Vec<PathBuf>,
    capacity: usize,
    pub(super) apps: Vec<App>,
    /// Each unit's app, by the unit's cgroup path.
    pub(super) by_cgroup: HashMap<String, usize>,
    by_root: HashMap<(u32, u64), usize>,
    kernel: Option<usize>,
    pub(super) spare: Vec<History>,
    /// Each process's app, in the order of the processes.
    pub(super) resolved: Vec<usize>,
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
    /// [`CgroupStats::cpu_using`](super::CgroupStats::cpu_using) is taken over.
    pub fn update(&mut self, processes: &[Box<Process>], at: Instant, reads: CgroupReads) {
        for app in &mut self.apps {
            app.seen = false;
            for unit in &mut app.units {
                unit.seen = false;
            }
        }
        self.resolve(processes);
        self.join_launches(processes);
        self.drop_empty_units();
        self.drop_unseen();
        self.give_histories();
        self.nodes.clear();
        make_room(&mut self.nodes, self.resolved.len());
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
            for unit in &mut app.units {
                if let Some(stats) = &mut unit.stats
                    && (reads != CgroupReads::New || !unit.read)
                {
                    let memory_stat = reads == CgroupReads::All || !unit.read;
                    self.cgroups
                        .read(&unit.path, stats, &mut unit.last_cpu, at, memory_stat);
                    unit.read = true;
                }
            }
            app.history.push(&app.totals);
        }
    }

    /// Puts each process in an app, making the apps not seen before.
    fn resolve(&mut self, processes: &[Box<Process>]) {
        self.resolved.clear();
        make_room(&mut self.resolved, processes.len());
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
                    .binary_search_by_key(&ppid, |process| process.pid())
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
                    App::new(Key::Kernel, AppKind::Kernel, "Kernel".to_owned()),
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
            let at = &mut self.apps[app];
            if let Some(unit) = at.unit_at(cgroup) {
                at.units[unit].seen = true;
            }
            app
        } else {
            let named = self.name_unit(unit, kind);
            let mut new = App::new(Key::Units, AppKind::Unit(kind), named.name);
            new.desktop_id = named.desktop_id;
            new.flatpak = named.flatpak;
            new.named_by_entry = named.from_entry;
            new.units.push(Unit::new(cgroup, accounted));
            let app = push_app(&mut self.apps, new);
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
                App::new(Key::Root(id.0, id.1), AppKind::Processes, name),
            );
            self.by_root.insert(id, app);
            app
        };
        self.apps[app].seen = true;
        app
    }

    /// Removes from each app the units no process was in at this update,
    /// such as a scope whose processes all ended while another unit of its
    /// launch lives on. An app left with no unit had no process either,
    /// and goes in [`drop_unseen`](Self::drop_unseen).
    fn drop_empty_units(&mut self) {
        for app in &mut self.apps {
            if app.units.iter().all(|unit| unit.seen) {
                continue;
            }
            app.units.retain(|unit| {
                if !unit.seen {
                    self.by_cgroup.remove(unit.path.as_str());
                }
                unit.seen
            });
        }
    }

    /// A unit's name, its desktop entry id, whether it is a Flatpak, and
    /// whether its name is its desktop entry's.
    fn name_unit(&self, unit: &str, kind: UnitKind) -> UnitName {
        if kind == UnitKind::App
            && let Some((id, flatpak)) = desktop_id(unit)
        {
            let entry = lookup_name(&self.desktop_dirs, &id);
            let from_entry = entry.is_some();
            return UnitName {
                name: entry.unwrap_or_else(|| fallback_name(&id).to_owned()),
                desktop_id: Some(id),
                flatpak,
                from_entry,
            };
        }
        UnitName {
            name: unit_name(unit),
            desktop_id: None,
            flatpak: false,
            from_entry: false,
        }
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
                    None => History::new(self.capacity),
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
                // Its units went in `drop_empty_units`, or to the app it
                // was joined to, and their paths with them.
                Key::Units => debug_assert!(app.units.is_empty()),
                Key::Root(pid, start) => {
                    self.by_root.remove(&(*pid, *start));
                }
                Key::Kernel => self.kernel = None,
            }
            if self.spare.len() < SPARE_HISTORIES && app.history.capacity() == self.capacity.max(1)
            {
                self.spare.push(app.history);
            }
        }
        for (index, app) in self.apps.iter().enumerate() {
            let slot = match &app.key {
                Key::Units => {
                    for unit in &app.units {
                        if let Some(slot) = self.by_cgroup.get_mut(unit.path.as_str()) {
                            *slot = index;
                        }
                    }
                    None
                }
                Key::Root(pid, start) => self.by_root.get_mut(&(*pid, *start)),
                Key::Kernel => self.kernel.as_mut(),
            };
            if let Some(slot) = slot {
                *slot = index;
            }
        }
    }
}

/// What a unit is named.
struct UnitName {
    name: String,
    desktop_id: Option<String>,
    flatpak: bool,
    /// Whether `name` is its desktop entry's, rather than made from its id
    /// or the unit's name.
    from_entry: bool,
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
