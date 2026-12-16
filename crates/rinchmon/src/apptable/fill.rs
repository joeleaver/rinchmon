//! Filling an [`AppTable`] from a sample's processes.

use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use rinchmon_probe::apps::{self, App, AppKind, CgroupMemory, Label, UnitKind, label};
use rinchmon_probe::process::{Process, clock_ticks_per_second};
use rinchmon_probe::room::make_room;
use rinchmon_probe::sampler::Processes;

use super::text::Shown;
use super::{AppTable, Change, Row, RowId, Text, Twin, Unit, VramSample};

/// What filling keeps between samples so as not to allocate.
#[derive(Debug, Default)]
pub(super) struct Scratch {
    /// Each process's row, in the order of the sample's processes.
    pub(super) rows_of: Vec<u32>,
    /// Processes waiting to be put in rows, parents before children.
    stack: Vec<usize>,
    /// The identity of each app's row, in the sample's order of apps,
    /// then of each process's, in its order of processes.
    ids: Vec<RowId>,
    /// The apps' rows, in order of label, to find those named alike.
    pub(super) twins: Vec<u32>,
    /// What tells each of those apart.
    pub(super) marks: Vec<(u32, Twin)>,
}

/// An identity built from `parts`, the same on every sample of a run.
fn identity(parts: impl Hash) -> RowId {
    // `DefaultHasher::new` has fixed keys: the same parts give the same
    // identity on every call.
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// An app's identity: its desktop entry's when it has one, so that its
/// instances merge into one row, else its unit's or heading process's.
fn app_id(app: &App, processes: &[Box<Process>]) -> RowId {
    if let Some(desktop) = app.desktop_id() {
        return identity(("desktop", desktop));
    }
    match (app.kind(), app.cgroup_path()) {
        (AppKind::Kernel, _) => identity("kernel"),
        (_, Some(cgroup)) => identity(("unit", cgroup)),
        _ => identity((
            "processes",
            app.first_root().map(|root| processes[root].id()),
        )),
    }
}

/// A process's identity.
fn process_id(process: &Process) -> RowId {
    identity(("process", process.id()))
}

/// What an app's kind says, after its name.
fn kind_tag(kind: AppKind) -> &'static str {
    match kind {
        AppKind::Unit(UnitKind::App) => "app",
        AppKind::Unit(UnitKind::UserService) => "service",
        AppKind::Unit(UnitKind::Login) => "login session",
        AppKind::Unit(UnitKind::System) => "system service",
        AppKind::Processes | AppKind::Kernel => "",
    }
}

impl AppTable {
    /// Fills the table from `processes` taken at `at`; an app's memory
    /// change is taken over its last `change_over` samples (ten minutes'
    /// worth), and an app's start is a time of day from `boot_time`, when
    /// the system booted in seconds since the epoch. `None` (the processes
    /// could not be read) leaves only the rows that ended lately. What the
    /// processes hold in VRAM is from `vram`.
    pub fn fill(
        &mut self,
        processes: Option<&Processes<'_>>,
        vram: VramSample<'_>,
        at: Instant,
        change_over: usize,
        boot_time: Option<u64>,
    ) {
        let mut ids = std::mem::take(&mut self.scratch.ids);
        ids.clear();
        if let Some(sample) = processes {
            make_room(&mut ids, sample.apps.len() + sample.processes.len());
            ids.extend(sample.apps.iter().map(|app| app_id(app, sample.processes)));
            ids.extend(sample.processes.iter().map(|process| process_id(process)));
        }
        self.set_ended_aside(&ids, at);
        self.scratch.ids = ids;
        self.rows.clear();
        self.units.clear();
        self.text.clear();
        self.first_app = None;
        self.index.clear();
        self.read = processes.is_some();
        self.io_measured = processes.is_some_and(|processes| processes.delay_accounting);
        if let Some(processes) = processes {
            self.fill_apps(processes, at, change_over);
            for row in &mut self.rows {
                row.memory_age = row
                    .figures
                    .memory_read
                    .map(|read| at.saturating_duration_since(read));
            }
            self.mark_twins(boot_time);
            self.fill_vram(processes, vram.gpus, vram.listed);
        } else {
            self.clear_vram();
        }
        self.add_ended();
    }

    fn fill_apps(&mut self, sample: &Processes<'_>, at: Instant, change_over: usize) {
        let processes = sample.processes;
        self.scratch.rows_of.clear();
        make_room(&mut self.scratch.rows_of, processes.len());
        self.scratch.rows_of.resize(processes.len(), u32::MAX);
        let ticks = clock_ticks_per_second().max(1);
        for (at_app, app) in sample.apps.iter().enumerate() {
            let id = self.scratch.ids[at_app];
            let group = if let Some(&group) = self.index.get(&id) {
                let row = &mut self.rows[group as usize];
                row.figures.add(app.totals());
                // An instance too new for a change leaves its memory out
                // of the sum, so the sum is not the full ten minutes'.
                row.change = match (row.change, app_change(app, change_over)) {
                    (Some(a), Some(b)) => Some(a.and(b)),
                    (a, b) => a.or(b).map(|known| Change {
                        full: false,
                        ..known
                    }),
                };
                if let Some(unit) = row.unit.and_then(|at| self.units.get_mut(at as usize)) {
                    unit.add(app);
                }
                group
            } else {
                let group = self.slot(id, None);
                let row = &mut self.rows[group as usize];
                row.label = whole(&mut self.text, app.name());
                row.tag = whole(&mut self.text, kind_tag(app.kind()));
                row.figures = *app.totals();
                row.change = app_change(app, change_over);
                row.unit = Some(u32::try_from(self.units.len()).unwrap_or(u32::MAX));
                let units = self.units.len();
                make_room(&mut self.units, units + 1);
                let mut unit = Unit::default();
                unit.add(app);
                self.units.push(unit);
                let root = app.first_root().map(|root| &*processes[root]);
                fill_card(&mut row.card, &mut self.text, root, Some(app), ticks);
                group
            };
            self.fill_processes(sample, app, group, at, ticks);
        }
    }

    /// Puts `app`'s processes in rows under the row `group`, their memory
    /// change as of `now`.
    fn fill_processes(
        &mut self,
        sample: &Processes<'_>,
        app: &App,
        group: u32,
        now: Instant,
        ticks: u64,
    ) {
        let (processes, nodes) = (sample.processes, sample.nodes);
        self.scratch.stack.clear();
        let mut root = app.first_root();
        while let Some(at) = root {
            self.scratch.stack.push(at);
            root = nodes[at].next_sibling;
        }
        while let Some(at) = self.scratch.stack.pop() {
            let node = &nodes[at];
            let process = &processes[at];
            let parent_row = node
                .parent
                .map_or(group, |parent| self.scratch.rows_of[parent]);
            let id = self.scratch.ids[sample.apps.len() + at];
            let row_at = self.slot(id, Some(parent_row));
            self.scratch.rows_of[at] = row_at;
            let row = &mut self.rows[row_at as usize];
            row.process = Some(process.id());
            row.figures = node.subtree;
            row.change = process.memory_change(now).map(|change| Change {
                bytes: change.bytes,
                full: change.is_full(),
            });
            let parent = node.parent.map(|parent| &*processes[parent]);
            write_label(row, &mut self.text, label(process, parent));
            fill_card(&mut row.card, &mut self.text, Some(process), None, ticks);
            let mut child = node.first_child;
            while let Some(at) = child {
                self.scratch.stack.push(at);
                child = nodes[at].next_sibling;
            }
        }
    }

    /// Adds a running row `id` under the row `parent` (or among the apps),
    /// using `ram` bytes and `using` CPUs: tables for tests of what reads
    /// them.
    #[cfg(test)]
    pub(crate) fn add_row(&mut self, id: RowId, parent: Option<RowId>, ram: u64, using: f32) {
        self.read = true;
        let parent = parent.map(|parent| self.index[&parent]);
        let at = self.slot(id, parent);
        let row = &mut self.rows[at as usize];
        row.figures.ram = ram;
        row.figures.using = using;
    }

    /// Names the row `id`.
    #[cfg(test)]
    pub(crate) fn set_label(&mut self, id: RowId, label: &str) {
        let index = self.index[&id];
        self.rows[index as usize].label = whole(&mut self.text, label);
    }

    /// Makes the row `id` the process `pid`, run by `command`.
    #[cfg(test)]
    pub(crate) fn set_process(&mut self, id: RowId, pid: u32, command: &str) {
        let index = self.index[&id];
        let row = &mut self.rows[index as usize];
        row.process = Some((pid, 0));
        let mut shown = Shown::new(&mut self.text);
        shown.push(command);
        row.card.command = shown.end();
    }

    /// Ends the row `id` at `at`, as a process that is gone.
    #[cfg(test)]
    pub(crate) fn end_row(&mut self, id: RowId, at: Instant) {
        let index = self.index[&id];
        self.rows[index as usize].ended = Some(at);
    }

    /// Empties the table, as a fill does before adding rows.
    #[cfg(test)]
    pub(crate) fn clear_rows(&mut self) {
        self.rows.clear();
        self.text.clear();
        self.first_app = None;
        self.index.clear();
    }

    /// A row for `id` under `parent` (or among the apps), linked in and
    /// indexed, and otherwise empty: the caller fills the rest.
    pub(super) fn slot(&mut self, id: RowId, parent: Option<u32>) -> u32 {
        let at = u32::try_from(self.rows.len()).unwrap_or(u32::MAX);
        let depth = parent.map_or(0, |parent| {
            self.rows[parent as usize].depth.saturating_add(1)
        });
        let next_sibling = match parent {
            Some(parent) => {
                let parent = &mut self.rows[parent as usize];
                parent.children += 1;
                parent.first_child.replace(at)
            }
            None => self.first_app.replace(at),
        };
        let len = self.rows.len();
        make_room(&mut self.rows, len + 1);
        self.rows.push(Row {
            id,
            parent,
            depth,
            next_sibling,
            ..Row::default()
        });
        self.index.insert(id, at);
        at
    }
}

impl Unit {
    /// Adds the instance `app`: one more instance, and what each of its
    /// units' cgroups is charged (a launch split across two has both), all
    /// of it and the page cache and kernel memory in it where a unit's
    /// `memory.stat` was read. A figure is known when any unit's is.
    fn add(&mut self, app: &App) {
        self.instances += 1;
        for stats in app.units().iter().filter_map(apps::Unit::cgroup) {
            self.charged = sum(self.charged, stats.memory.as_ref().ok().copied());
            let stat = stats.memory_stat.as_ref().ok();
            self.cache = sum(self.cache, stat.and_then(|stat| stat.file));
            self.unmapped = sum(self.unmapped, stat.and_then(CgroupMemory::unmapped_file));
            self.kernel = sum(self.kernel, stat.and_then(CgroupMemory::kernel_memory));
        }
    }
}

/// How `app`'s memory changed over its last `samples` samples.
fn app_change(app: &App, samples: usize) -> Option<Change> {
    let history = app.history();
    history.memory_change(samples).map(|bytes| Change {
        bytes,
        full: history.holds(samples),
    })
}

/// The sum of two figures known for some instances: known when either is.
fn sum<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

/// Writes `piece` whole at the end of `text`, the table's: a row's label
/// or tag.
fn whole(text: &mut String, piece: &str) -> Text {
    Text::written(text, |text| text.push_str(piece))
}

/// Writes a process's label and tag at the end of `text`, the table's,
/// pointing `row` at them.
fn write_label(row: &mut Row, text: &mut String, label: Label<'_>) {
    match label {
        Label::Session { project, runs } => {
            row.label = Text::written(text, |text| {
                text.push_str(&project.name);
                if let Some(worktree) = &project.worktree {
                    text.push_str(" › ");
                    text.push_str(worktree);
                }
            });
            row.tag = Text::written(text, |text| {
                // Writing to a `String` cannot fail.
                let _ = write!(text, "{runs}");
            });
        }
        Label::Program { name, role } => {
            row.label = whole(text, name);
            row.tag = whole(text, role.unwrap_or(""));
        }
        Label::Kernel { name, tag } => {
            row.label = whole(text, name);
            row.tag = whole(text, tag);
        }
    }
}

/// Fills a name card's text, start, pid and priority from `process` (an
/// app's first), writing its text into `text`, the table's: its cgroup is
/// its units' when `app` is given and a unit, else the process's. With no
/// process, only the units are known.
fn fill_card(
    card: &mut super::Card,
    text: &mut String,
    process: Option<&Process>,
    app: Option<&App>,
    ticks: u64,
) {
    let units = app.map_or(&[][..], App::units);
    let Some(process) = process else {
        card.folder = Text::default();
        card.command = Text::default();
        card.started = None;
        card.pid = None;
        card.nice = None;
        card.cgroup = unit_names(text, units);
        return;
    };
    card.folder = shown(text, process.cwd().unwrap_or(""));
    let mut command = Shown::new(text);
    for (at, arg) in process.cmdline().unwrap_or("").split('\0').enumerate() {
        if at > 0 {
            command.push(" ");
        }
        command.push(arg);
    }
    if process.cmdline_cut() {
        command.mark();
    }
    card.command = command.end();
    let start = process.stat().start_ticks;
    card.started = Some(Duration::from_secs(start / ticks) + tick_part(start % ticks, ticks));
    card.pid = Some(process.pid());
    card.nice = Some(process.stat().nice);
    card.cgroup = if units.is_empty() {
        let own = process.cgroup().ok().flatten().map(|cgroup| cgroup.path);
        shown(text, last_part(own.unwrap_or("")))
    } else {
        unit_names(text, units)
    };
}

/// Writes the names of `units`, the last part of each one's cgroup path,
/// as much of them as a card keeps, at the end of `text`: `a.scope,
/// b.service` for a launch split across two.
fn unit_names(text: &mut String, units: &[apps::Unit]) -> Text {
    let mut shown = Shown::new(text);
    for (at, unit) in units.iter().enumerate() {
        if at > 0 {
            shown.push(", ");
        }
        shown.push(last_part(unit.path()));
    }
    shown.end()
}

/// The last part of the cgroup path `path`, the one a card shows.
fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// Writes as much of `piece` as a card keeps at the end of `text`.
fn shown(text: &mut String, piece: &str) -> Text {
    let mut shown = Shown::new(text);
    shown.push(piece);
    shown.end()
}

/// `ticks` of a second that has `per_second` of them.
fn tick_part(ticks: u64, per_second: u64) -> Duration {
    Duration::from_nanos(ticks.saturating_mul(1_000_000_000) / per_second)
}
