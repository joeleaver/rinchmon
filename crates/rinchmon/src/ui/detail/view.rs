//! What the detail dialog shows of a read, as owned rows of text: made on
//! the detail's own thread from the probe's [`Detail`], and handed to the
//! window whole.
//!
//! Each list's rows carry a key made from their content, so the window
//! redraws only the rows that changed.

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};

use rinchmon_probe::Unavailable;
use rinchmon_probe::detail::{Detail, Gap, Part};
use rinchmon_probe::process::CgroupHierarchy;

use super::rows;

/// Why a part shows no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Note {
    /// It has not been read yet.
    Loading,
    /// The process has ended.
    Ended,
    /// The process is a kernel thread, which has none of its own.
    KernelThread,
    /// It could not be read, for this reason.
    Unavailable(Unavailable),
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Loading => f.write_str("Loading…"),
            Self::Ended => f.write_str("The process has ended."),
            Self::KernelThread => {
                f.write_str("A kernel thread has no memory, open files or environment of its own.")
            }
            Self::Unavailable(reason) => write!(f, "Not available: {reason}"),
        }
    }
}

/// A part's value, or why it has none.
pub(super) type Shown<T> = Result<T, Note>;

/// A row of a list, with the key the window tells it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Keyed<T> {
    /// Its place and content, hashed: a row that changes is a new row.
    pub(super) key: u64,
    /// The row.
    pub(super) row: T,
}

/// A list as shown: its rows, how many there are, and whether some were
/// left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listed<T> {
    /// The rows shown.
    pub(super) rows: Vec<Keyed<T>>,
    /// What the list holds, in a few words: "18 open".
    pub(super) summary: String,
    /// What was left out, when anything was: "Showing the 500 lowest of
    /// 1204."
    pub(super) cut: Option<String>,
}

impl<T: Hash> Listed<T> {
    /// `rows`, each keyed by its place and content.
    pub(super) fn of(
        rows: impl IntoIterator<Item = T>,
        summary: String,
        cut: Option<String>,
    ) -> Self {
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(place, row)| {
                let mut hasher = DefaultHasher::new();
                (place, &row).hash(&mut hasher);
                Keyed {
                    key: hasher.finish(),
                    row,
                }
            })
            .collect();
        Self { rows, summary, cut }
    }
}

/// A named amount: one of the memory's parts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Fact {
    /// Its name.
    pub(super) label: &'static str,
    /// Its amount, written out.
    pub(super) value: String,
    /// What it counts, as its tooltip says.
    pub(super) note: &'static str,
}

/// The mappings of one name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct MappingRow {
    /// Their name: a path, a name in brackets, or "anonymous".
    pub(super) name: String,
    /// What backs them, as `data-backing` names it.
    pub(super) backing: &'static str,
    /// How many mappings.
    pub(super) count: u32,
    /// Their address space.
    pub(super) size: String,
    /// Their resident memory.
    pub(super) rss: String,
    /// Their proportional share of resident memory.
    pub(super) pss: String,
    /// Their memory swapped out.
    pub(super) swap: String,
}

/// One open descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct FileRow {
    /// Its number.
    pub(super) fd: u32,
    /// What it is open on, as `data-kind` names it.
    pub(super) kind: &'static str,
    /// What it is open on: a path, or a socket's protocol, ends and state.
    pub(super) target: String,
}

/// One thread.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct ThreadRow {
    /// Its id.
    pub(super) tid: u32,
    /// Its name.
    pub(super) name: String,
    /// Its state, in a word.
    pub(super) state: &'static str,
    /// Its CPU use since the last read, in threads' worth; a dash on the
    /// first read.
    pub(super) cpu: String,
}

/// One environment variable.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct VariableRow {
    /// Its name.
    pub(super) name: String,
    /// Its value, cut short with "…" when long.
    pub(super) value: String,
}

/// One resource limit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct LimitRow {
    /// Its name.
    pub(super) name: String,
    /// Its soft limit, with its units.
    pub(super) soft: String,
    /// Its hard limit, with its units.
    pub(super) hard: String,
}

/// One read of a process, as the dialog shows it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct View {
    /// The process read; `None` before the first read.
    pub(super) process: Option<(u32, u64)>,
    /// Whether it had ended.
    pub(super) ended: bool,
    /// Its cgroup's path.
    pub(super) cgroup: Shown<String>,
    /// Its resident memory's parts and its swap, from `status`.
    pub(super) status: Shown<Vec<Fact>>,
    /// Its proportional and unique memory, from `smaps_rollup`.
    pub(super) rollup: Shown<Vec<Fact>>,
    /// Its mappings, grouped by name, largest first.
    pub(super) mappings: Shown<Listed<MappingRow>>,
    /// Its open files and sockets, by number.
    pub(super) files: Shown<Listed<FileRow>>,
    /// Its threads, busiest first.
    pub(super) threads: Shown<Listed<ThreadRow>>,
    /// Its environment, by name.
    pub(super) environment: Shown<Listed<VariableRow>>,
    /// Its resource limits.
    pub(super) limits: Shown<Listed<LimitRow>>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            process: None,
            ended: false,
            cgroup: Err(Note::Loading),
            status: Err(Note::Loading),
            rollup: Err(Note::Loading),
            mappings: Err(Note::Loading),
            files: Err(Note::Loading),
            threads: Err(Note::Loading),
            environment: Err(Note::Loading),
            limits: Err(Note::Loading),
        }
    }
}

impl View {
    /// What the dialog shows of `detail`.
    pub(super) fn of(detail: &Detail) -> Self {
        // A kernel thread has no memory, files or environment of its own:
        // what reading them gives is not its, and nor is why reading them
        // failed (its smaps_rollup gives ESRCH, its fd/ and environ refuse
        // anyone but root), as if privilege would show something.
        let own = |part_gap: Option<Gap>| -> Option<Note> {
            match part_gap {
                Some(gap @ (Gap::NotRead | Gap::Ended)) => Some(note(gap)),
                _ if detail.kernel_thread => Some(Note::KernelThread),
                gap => gap.map(note),
            }
        };
        Self {
            process: detail.process,
            ended: detail.ended(),
            cgroup: shown(&detail.cgroup).map(|cgroup| match cgroup.hierarchy {
                Some(CgroupHierarchy::SystemdV1) => format!("{} (cgroup v1)", cgroup.path),
                Some(CgroupHierarchy::Unified) => cgroup.path.clone(),
                None => "none (cgroup v1 without systemd)".to_owned(),
            }),
            status: own(detail.status.gap).map_or_else(|| Ok(rows::status(detail)), Err),
            rollup: own(detail.rollup.gap).map_or_else(|| Ok(rows::rollup(detail)), Err),
            mappings: own(detail.mappings.gap).map_or_else(|| Ok(rows::mappings(detail)), Err),
            files: own(detail.files.gap).map_or_else(|| Ok(rows::files(detail)), Err),
            threads: shown(&detail.threads).map(|_| rows::threads(detail)),
            environment: own(detail.environment.gap)
                .map_or_else(|| Ok(rows::environment(detail)), Err),
            limits: shown(&detail.limits).map(|_| rows::limits(detail)),
        }
    }
}

/// What a part's gap says.
fn note(gap: Gap) -> Note {
    match gap {
        Gap::NotRead => Note::Loading,
        Gap::Ended => Note::Ended,
        Gap::Unavailable(reason) => Note::Unavailable(reason),
    }
}

/// A part's value, or the note its gap gives.
fn shown<T>(part: &Part<T>) -> Shown<&T> {
    match part.gap {
        Some(gap) => Err(note(gap)),
        None => Ok(&part.value),
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
