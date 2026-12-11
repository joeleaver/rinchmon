//! Filling an [`AppTable`] from a sample's processes.

use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use rinchmon_probe::apps::{App, AppKind, Label, UnitKind, label};
use rinchmon_probe::process::{Process, clock_ticks_per_second};
use rinchmon_probe::room::make_room;
use rinchmon_probe::sampler::Processes;

use super::text::Shown;
use super::{AppTable, Change, ENDED_FOR, Row, RowId, Text};

/// What filling keeps between samples so as not to allocate.
#[derive(Debug, Default)]
pub(super) struct Scratch {
    /// Each process's row, in the order of the sample's processes.
    rows_of: Vec<u32>,
    /// Processes waiting to be put in rows, parents before children.
    stack: Vec<usize>,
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
    /// worth). `None` (the processes could not be read) leaves only the
    /// rows that ended lately.
    pub fn fill(&mut self, processes: Option<&Processes<'_>>, at: Instant, change_over: usize) {
        std::mem::swap(&mut self.rows, &mut self.previous);
        std::mem::swap(&mut self.text, &mut self.previous_text);
        self.text.clear();
        self.previous_len = self.len;
        self.len = 0;
        self.first_app = None;
        self.index.clear();
        self.read = processes.is_some();
        self.io_measured = processes.is_some_and(|processes| processes.delay_accounting);
        if let Some(processes) = processes {
            self.fill_apps(processes, at, change_over);
            for row in &mut self.rows[..self.len] {
                row.memory_age = row
                    .figures
                    .memory_read
                    .map(|read| at.saturating_duration_since(read));
            }
        }
        self.keep_ended(at);
    }

    fn fill_apps(&mut self, sample: &Processes<'_>, at: Instant, change_over: usize) {
        let processes = sample.processes;
        self.scratch.rows_of.clear();
        self.scratch.rows_of.resize(processes.len(), u32::MAX);
        let ticks = clock_ticks_per_second().max(1);
        for app in sample.apps {
            let id = app_id(app, processes);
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
                row.card.instances += 1;
                let charged = app.cgroup().and_then(|stats| stats.memory.ok());
                row.card.charged = sum(row.card.charged, charged);
                let parts = breakdown(app);
                row.card.cache = sum(row.card.cache, parts.cache);
                row.card.unmapped = sum(row.card.unmapped, parts.unmapped);
                row.card.kernel = sum(row.card.kernel, parts.kernel);
                group
            } else {
                let group = self.slot(id, None);
                let row = &mut self.rows[group as usize];
                set(&mut row.label, app.name());
                set(&mut row.tag, kind_tag(app.kind()));
                row.figures = *app.totals();
                row.change = app_change(app, change_over);
                row.card.instances = 1;
                row.card.charged = app.cgroup().and_then(|stats| stats.memory.ok());
                let parts = breakdown(app);
                row.card.cache = parts.cache;
                row.card.unmapped = parts.unmapped;
                row.card.kernel = parts.kernel;
                let root = app.first_root().map(|root| &*processes[root]);
                fill_card(
                    &mut row.card,
                    &mut self.text,
                    root,
                    app.cgroup_path(),
                    ticks,
                );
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
            let row_at = self.slot(process_id(process), Some(parent_row));
            self.scratch.rows_of[at] = row_at;
            let row = &mut self.rows[row_at as usize];
            row.process = Some(process.id());
            row.figures = node.subtree;
            row.change = process.memory_change(now).map(|change| Change {
                bytes: change.bytes,
                full: change.is_full(),
            });
            let parent = node.parent.map(|parent| &*processes[parent]);
            write_label(row, label(process, parent));
            fill_card(&mut row.card, &mut self.text, Some(process), None, ticks);
            row.card.charged = None;
            row.card.cache = None;
            row.card.unmapped = None;
            row.card.kernel = None;
            row.card.instances = 0;
            let mut child = node.first_child;
            while let Some(at) = child {
                self.scratch.stack.push(at);
                child = nodes[at].next_sibling;
            }
        }
    }

    /// Keeps the last sample's rows that are gone from this one, for
    /// [`ENDED_FOR`] after they ended, marked.
    fn keep_ended(&mut self, at: Instant) {
        for old in 0..self.previous_len {
            let row = &self.previous[old];
            if self.index.contains_key(&row.id) {
                continue;
            }
            let ended = row.ended.unwrap_or(at);
            if at.saturating_duration_since(ended) >= ENDED_FOR {
                continue;
            }
            // Its parent is kept or still running, or it goes too: rows
            // come parents first, so a kept parent is already in.
            let parent = match row.parent {
                None => None,
                Some(parent) => {
                    let parent_id = self.previous[parent as usize].id;
                    match self.index.get(&parent_id) {
                        Some(&parent) => Some(parent),
                        None => continue,
                    }
                }
            };
            let id = row.id;
            let new = self.slot(id, parent);
            let (row, slot) = (&self.previous[old], &mut self.rows[new as usize]);
            slot.process = row.process;
            slot.label.clone_from(&row.label);
            slot.tag.clone_from(&row.tag);
            slot.figures = row.figures;
            slot.change = row.change;
            slot.memory_age = row.memory_age;
            slot.card = row.card;
            let (from, into) = (&self.previous_text, &mut self.text);
            slot.card.folder = row.card.folder.copy(from, into);
            slot.card.command = row.card.command.copy(from, into);
            slot.card.cgroup = row.card.cgroup.copy(from, into);
            slot.ended = Some(ended);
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
        set(&mut self.rows[index as usize].label, label);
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
        self.len = 0;
        self.first_app = None;
        self.index.clear();
    }

    /// A row for `id` under `parent` (or among the apps), linked in and
    /// indexed, its links and end cleared; the caller fills the rest.
    fn slot(&mut self, id: RowId, parent: Option<u32>) -> u32 {
        if self.len == self.rows.len() {
            make_room(&mut self.rows, self.len + 1);
            self.rows.push(Row::default());
        }
        let at = u32::try_from(self.len).unwrap_or(u32::MAX);
        self.len += 1;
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
        let row = &mut self.rows[at as usize];
        row.id = id;
        row.parent = parent;
        row.depth = depth;
        row.first_child = None;
        row.next_sibling = next_sibling;
        row.children = 0;
        row.process = None;
        row.ended = None;
        self.index.insert(id, at);
        at
    }
}

/// The sum of two figures known for some instances: known when either is.
/// The page cache and kernel memory `app`'s cgroup is charged, when it is
/// a unit whose `memory.stat` was read.
fn breakdown(app: &App) -> Breakdown {
    let stat = app.cgroup().and_then(|stats| stats.memory_stat.ok());
    Breakdown {
        cache: stat.and_then(|stat| stat.file),
        unmapped: stat.and_then(|stat| stat.unmapped_file()),
        kernel: stat.and_then(|stat| stat.kernel_memory()),
    }
}

/// What a unit's cgroup is charged beside its processes' memory, from its
/// `memory.stat`.
struct Breakdown {
    /// All its page cache.
    cache: Option<u64>,
    /// The page cache no process maps.
    unmapped: Option<u64>,
    /// Its kernel memory, network buffers included.
    kernel: Option<u64>,
}

/// How `app`'s memory changed over its last `samples` samples.
fn app_change(app: &App, samples: usize) -> Option<Change> {
    let history = app.history();
    history.memory_change(samples).map(|bytes| Change {
        bytes,
        full: history.holds(samples),
    })
}

fn sum<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

/// Sets `into` to `text`, keeping its buffer.
fn set(into: &mut String, text: &str) {
    into.clear();
    into.push_str(text);
}

/// Writes a process's label and tag into `row`.
fn write_label(row: &mut Row, label: Label<'_>) {
    row.label.clear();
    row.tag.clear();
    // Writing to a `String` cannot fail.
    let _ = match label {
        Label::Session { project, runs } => {
            row.label.push_str(&project.name);
            if let Some(worktree) = &project.worktree {
                row.label.push_str(" › ");
                row.label.push_str(worktree);
            }
            write!(row.tag, "{runs}")
        }
        Label::Program { name, role } => {
            row.label.push_str(name);
            row.tag.push_str(role.unwrap_or(""));
            Ok(())
        }
        Label::Kernel { name, tag } => {
            row.label.push_str(name);
            row.tag.push_str(tag);
            Ok(())
        }
    };
}

/// Fills a name card's text, start and priority from `process` (an app's
/// first), writing its text into `text`, the table's: its cgroup is
/// `cgroup`'s when given (an app's unit), else the process's. With no
/// process, only the cgroup given is known.
fn fill_card(
    card: &mut super::Card,
    text: &mut String,
    process: Option<&Process>,
    cgroup: Option<&str>,
    ticks: u64,
) {
    let Some(process) = process else {
        card.folder = Text::default();
        card.command = Text::default();
        card.started = None;
        card.nice = None;
        card.cgroup = shown(text, last_part(cgroup.unwrap_or("")));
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
    card.nice = Some(process.stat().nice);
    let own = process.cgroup().ok().flatten().map(|cgroup| cgroup.path);
    card.cgroup = shown(text, last_part(cgroup.or(own).unwrap_or("")));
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
