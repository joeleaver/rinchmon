//! The app trees' rows: every app, merged by its desktop entry, and the
//! processes in it, as plain owned values the window reads.
//!
//! The sampler's callback fills an [`AppTable`] from each sample's
//! [`Processes`](rinchmon_probe::sampler::Processes), in place: rows keep
//! their strings' buffers, so a steady sample allocates nothing. A row is
//! known from one sample to the next by its [`RowId`]. A row whose app or
//! process ended stays for [`ENDED_FOR`], marked, so that it greys out
//! rather than vanishing under the pointer.

mod fill;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use rinchmon_probe::apps::Totals;

/// How long a row stays, greyed out, after its app or process ended.
pub const ENDED_FOR: Duration = Duration::from_secs(2);

/// What identifies a row from one sample to the next: an app by its
/// desktop entry, unit or heading process; a process by its pid and start
/// time.
pub type RowId = u64;

/// How a row's memory (RAM and swap) changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// Bytes gained, or lost when negative.
    pub bytes: i64,
    /// Whether it spans the full ten minutes; when not, it is since the
    /// row was first seen, less than ten minutes ago.
    pub full: bool,
}

impl Change {
    /// The change of two rows together: full only when both are.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            full: self.full && other.full,
        }
    }
}

/// One row: an app (a group of processes) or a process in one.
#[derive(Debug, Default, PartialEq)]
pub struct Row {
    /// Its identity.
    pub id: RowId,
    /// The row it is under; `None` for an app.
    pub parent: Option<u32>,
    /// 0 for an app, 1 for the processes heading it, and so on down.
    pub depth: u8,
    /// Its first child.
    pub first_child: Option<u32>,
    /// Its parent's next child (or the next app).
    pub next_sibling: Option<u32>,
    /// How many children it has.
    pub children: u32,
    /// The process's pid and start time, as
    /// [`Process::id`](rinchmon_probe::process::Process::id) gives them:
    /// what tells it apart from a later process that reuses the pid.
    /// `None` for an app.
    pub process: Option<(u32, u64)>,
    /// What it is called: an app's name, a process's program or project.
    pub label: String,
    /// What else names it, in small type after the label: an app's kind, a
    /// process's role or what a session runs. Empty when nothing does.
    pub tag: String,
    /// What it uses: an app's processes together, a process and those
    /// under it.
    pub figures: Totals,
    /// How its memory changed over the last ten minutes: `None` until it
    /// is known (two samples of an app). A process's starts again at no
    /// change when it is first seen and when its proportional memory is
    /// first read.
    pub change: Option<Change>,
    /// How old the oldest proportional memory figure in its RAM was, as of
    /// the sample; `None` when none is.
    pub memory_age: Option<Duration>,
    /// When it ended; `None` while it runs.
    pub ended: Option<Instant>,
    /// What its name card shows.
    pub card: Card,
}

/// The most bytes of each text a name card shows that a row keeps. The
/// card shows each value on one line of a 420-pixel card, cut with an
/// ellipsis, so about sixty characters of it are ever seen. A command line
/// can run to many kilobytes (a browser's does), and a row's buffer reused
/// by process after process would grow to the longest one seen, in every
/// copy of the table.
pub const CARD_TEXT: usize = 256;

/// What a row's name card shows beside its figures.
#[derive(Debug, Default, PartialEq)]
pub struct Card {
    /// The process's working folder, or an app's first process's: its
    /// first [`CARD_TEXT`] bytes.
    pub folder: String,
    /// The command line, its arguments joined by spaces: its first
    /// [`CARD_TEXT`] bytes.
    pub command: String,
    /// When it started, after boot.
    pub started: Option<Duration>,
    /// Its nice value.
    pub nice: Option<i8>,
    /// The last part of its cgroup's path (the unit or scope), up to
    /// [`CARD_TEXT`] bytes.
    pub cgroup: String,
    /// All the memory its cgroup is charged (`memory.current`): its
    /// processes' and the page cache and kernel memory they caused. An
    /// app's, when it is a unit with cgroup v2 accounting.
    pub charged: Option<u64>,
    /// The page cache its cgroup is charged (`memory.stat`'s `file`).
    pub cache: Option<u64>,
    /// The part of [`cache`](Self::cache) no process maps
    /// ([`CgroupMemory::unmapped_file`](rinchmon_probe::apps::CgroupMemory::unmapped_file)):
    /// the mapped part is in its processes' memory already.
    pub unmapped: Option<u64>,
    /// The kernel memory its cgroup is charged, network buffers included
    /// ([`CgroupMemory::kernel_memory`](rinchmon_probe::apps::CgroupMemory::kernel_memory)).
    pub kernel: Option<u64>,
    /// How many instances an app merges (one per unit, or per heading
    /// process).
    pub instances: u32,
}

impl Clone for Card {
    fn clone(&self) -> Self {
        let mut card = Self::default();
        card.clone_from(self);
        card
    }

    fn clone_from(&mut self, source: &Self) {
        self.folder.clone_from(&source.folder);
        self.command.clone_from(&source.command);
        self.started = source.started;
        self.nice = source.nice;
        self.cgroup.clone_from(&source.cgroup);
        self.charged = source.charged;
        self.cache = source.cache;
        self.unmapped = source.unmapped;
        self.kernel = source.kernel;
        self.instances = source.instances;
    }
}

impl Clone for Row {
    fn clone(&self) -> Self {
        let mut row = Self::default();
        row.clone_from(self);
        row
    }

    fn clone_from(&mut self, source: &Self) {
        self.id = source.id;
        self.parent = source.parent;
        self.depth = source.depth;
        self.first_child = source.first_child;
        self.next_sibling = source.next_sibling;
        self.children = source.children;
        self.process = source.process;
        self.label.clone_from(&source.label);
        self.tag.clone_from(&source.tag);
        self.figures = source.figures;
        self.change = source.change;
        self.memory_age = source.memory_age;
        self.ended = source.ended;
        self.card.clone_from(&source.card);
    }
}

/// Every app and process at one sample, as rows linked into trees.
#[derive(Debug, Default)]
pub struct AppTable {
    /// The rows; only the first `len` are in use, the rest keep their
    /// buffers for the next sample.
    rows: Vec<Row>,
    len: usize,
    /// The first app's row.
    first_app: Option<u32>,
    /// Each row's index, by its identity.
    index: HashMap<RowId, u32>,
    /// Whether the processes could be read at all.
    read: bool,
    /// Whether time blocked on I/O is measured (the kernel's delay
    /// accounting is on).
    io_measured: bool,
    /// The last sample's rows, to keep those that ended.
    previous: Vec<Row>,
    previous_len: usize,
    /// Per instance, scratch for merging apps.
    scratch: fill::Scratch,
}

impl Clone for AppTable {
    fn clone(&self) -> Self {
        let mut table = Self::default();
        table.clone_from(self);
        table
    }

    /// Copies the rows in use into this table's, reusing their buffers;
    /// the previous sample's rows and the scratch are left behind.
    fn clone_from(&mut self, source: &Self) {
        copy_rows(&mut self.rows, &source.rows[..source.len]);
        self.len = source.len;
        self.first_app = source.first_app;
        self.index.clone_from(&source.index);
        self.read = source.read;
        self.io_measured = source.io_measured;
    }
}

impl PartialEq for AppTable {
    fn eq(&self, other: &Self) -> bool {
        self.rows() == other.rows()
            && self.first_app == other.first_app
            && self.read == other.read
            && self.io_measured == other.io_measured
    }
}

/// Copies `source` into the start of `rows`, reusing the rows there.
fn copy_rows(rows: &mut Vec<Row>, source: &[Row]) {
    for (at, row) in source.iter().enumerate() {
        match rows.get_mut(at) {
            Some(slot) => slot.clone_from(row),
            None => rows.push(row.clone()),
        }
    }
}

impl Row {
    /// The process's pid; `None` for an app.
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.process.map(|(pid, _)| pid)
    }
}

impl AppTable {
    /// The rows: apps and their processes, those that ended lately
    /// included.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows[..self.len]
    }

    /// The row with identity `id`, and its index.
    #[must_use]
    pub fn find(&self, id: RowId) -> Option<(u32, &Row)> {
        let at = *self.index.get(&id)?;
        self.rows().get(at as usize).map(|row| (at, row))
    }

    /// The row at `at`.
    #[must_use]
    pub fn row(&self, at: u32) -> Option<&Row> {
        self.rows().get(at as usize)
    }

    /// The apps' rows, in the order the sample gave them.
    #[must_use]
    pub fn apps(&self) -> Siblings<'_> {
        Siblings {
            table: self,
            next: self.first_app,
        }
    }

    /// The rows under the row at `at`.
    #[must_use]
    pub fn children(&self, at: u32) -> Siblings<'_> {
        Siblings {
            table: self,
            next: self.row(at).and_then(|row| row.first_child),
        }
    }

    /// Whether the processes could be read: when not, there are no rows
    /// and the trees say so.
    #[must_use]
    pub fn is_read(&self) -> bool {
        self.read
    }

    /// Whether time blocked on I/O is measured: the kernel's delay
    /// accounting is off by default on many systems, and without it no
    /// row's [`io`](rinchmon_probe::apps::Totals::io) is known.
    #[must_use]
    pub fn io_measured(&self) -> bool {
        self.io_measured
    }
}

/// Rows under one parent (or the apps), each with its index.
#[derive(Debug, Clone)]
pub struct Siblings<'a> {
    table: &'a AppTable,
    next: Option<u32>,
}

impl<'a> Iterator for Siblings<'a> {
    type Item = (u32, &'a Row);

    fn next(&mut self) -> Option<Self::Item> {
        let at = self.next?;
        let row = self.table.row(at)?;
        self.next = row.next_sibling;
        Some((at, row))
    }
}
