//! One process in detail: its memory and mappings, open files and
//! sockets, threads, environment, limits and cgroup, read for the one
//! process a person is looking at, while they look.
//!
//! None of this is read by the sampler, which reads every process: a
//! [`DetailReader`] reads one process's files, and only those of the
//! [`Section`] on screen (and its cgroup, which costs one small read), and
//! a [`Watcher`] does that on a thread of its own, at the window's interval
//! or slower: a read that costs more (a large process's `smaps`) comes
//! less often.
//!
//! What cannot be read says why: another user's process's `environ`,
//! `fd/` and `smaps` need the right to trace it (`ptrace(2)`'s
//! `PTRACE_MODE_READ`), and a process that has ended has nothing left. A
//! long list (open files, mappings, threads, variables) keeps a fixed
//! number of entries and counts the rest.

mod environ;
mod files;
mod limits;
mod memory;
mod sockets;
mod text;
mod threads;
mod watch;

use std::io;
use std::time::Instant;

pub use environ::{Environment, VALUE_KEPT, VARIABLES_KEPT, Variable};
pub use files::{FILES_KEPT, FileKind, Files, OpenFile, Socket, classify};
pub use limits::{Bound, Limit, Limits};
pub use memory::{Backing, MAPPING_GROUPS_KEPT, MappingGroup, Mappings, Rollup, parse_rollup};
pub use sockets::{
    ByteOrder, InetLine, NetlinkLine, Protocol, SocketState, UnixLine, UnixType, netlink_family,
    parse_inet_line, parse_netlink_line, parse_unix_line,
};
pub use text::{Span, Texts};
pub use threads::{THREADS_KEPT, Thread, Threads};
pub use watch::{PACE, Watcher, next_due};

use crate::error::Unavailable;
use crate::process::{
    CgroupHierarchy, ProcessState, Status, clock_ticks_per_second, parse_cgroup, parse_stat,
    parse_status,
};
use crate::source::Source;
use files::FileReader;
use threads::ThreadReader;

/// A part of the detail, shown on its own: what is read while it is on
/// screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Section {
    /// The graphs of the sampler's history, which reads nothing more.
    #[default]
    History,
    /// `status`, `smaps_rollup` and `smaps`.
    Memory,
    /// `fd/` and the namespace's socket tables.
    Files,
    /// `task/*/stat`.
    Threads,
    /// `environ`.
    Environment,
    /// `limits`.
    Limits,
}

/// Why a part of the detail has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// It has not been read yet: its section has not been shown.
    NotRead,
    /// The process has ended.
    Ended,
    /// It could not be read.
    Unavailable(Unavailable),
}

/// A part of the detail: its value, or why it has none.
#[derive(Debug, Clone, PartialEq)]
pub struct Part<T> {
    /// Why it has no value; `None` when [`value`](Self::value) is what
    /// was read.
    pub gap: Option<Gap>,
    /// What was read; its buffers are kept for the next read, so it is
    /// meaningful only when there is no gap.
    pub value: T,
}

impl<T: Default> Default for Part<T> {
    fn default() -> Self {
        Self {
            gap: Some(Gap::NotRead),
            value: T::default(),
        }
    }
}

impl<T> Part<T> {
    /// The value, when it was read.
    #[must_use]
    pub fn get(&self) -> Option<&T> {
        self.gap.is_none().then_some(&self.value)
    }
}

/// A process's cgroup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cgroup {
    /// Its path from the hierarchy's root; empty with no hierarchy.
    pub path: String,
    /// The hierarchy it is in; `None` when the process is in neither the
    /// v2 hierarchy nor systemd's v1 one (cgroup v1 without systemd).
    pub hierarchy: Option<CgroupHierarchy>,
}

/// One process in detail, as far as it has been read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    /// The process (its pid and start time); `None` before a read.
    pub process: Option<(u32, u64)>,
    /// Whether it is a kernel thread: no memory, files or environment of
    /// its own.
    pub kernel_thread: bool,
    /// Its cgroup.
    pub cgroup: Part<Cgroup>,
    /// The parts of its resident memory, and its swap.
    pub status: Part<Status>,
    /// Its proportional and unique memory.
    pub rollup: Part<Rollup>,
    /// Its mappings.
    pub mappings: Part<Mappings>,
    /// Its open files and sockets.
    pub files: Part<Files>,
    /// Its threads.
    pub threads: Part<Threads>,
    /// Its environment.
    pub environment: Part<Environment>,
    /// Its limits.
    pub limits: Part<Limits>,
}

impl Detail {
    /// Marks every part as `gap`.
    fn mark_all(&mut self, gap: Gap) {
        self.cgroup.gap = Some(gap);
        self.status.gap = Some(gap);
        self.rollup.gap = Some(gap);
        self.mappings.gap = Some(gap);
        self.files.gap = Some(gap);
        self.threads.gap = Some(gap);
        self.environment.gap = Some(gap);
        self.limits.gap = Some(gap);
    }

    /// Whether the process had ended at the last read.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.cgroup.gap == Some(Gap::Ended)
    }
}

/// Reads one process in detail, into buffers it keeps between reads.
#[derive(Debug)]
pub struct DetailReader {
    source: Source,
    buf: String,
    bytes: Vec<u8>,
    files: FileReader,
    threads: ThreadReader,
    /// The section the last read showed.
    last: Option<Section>,
}

impl DetailReader {
    /// A reader of `source`'s processes.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            source: source.clone(),
            buf: String::new(),
            bytes: Vec::new(),
            files: FileReader::new(),
            threads: ThreadReader::new(clock_ticks_per_second()),
            last: None,
        }
    }

    /// Reads `process` (its pid and start time) at `at` into `detail`: its
    /// cgroup, and what `section` shows. What other sections showed is
    /// kept from earlier reads of the same process; a new process starts
    /// with nothing read. A process that has ended, or whose pid now
    /// stands for another, marks every part ended.
    pub fn read(
        &mut self,
        process: (u32, u64),
        section: Section,
        detail: &mut Detail,
        at: Instant,
    ) {
        if detail.process != Some(process) {
            detail.process = Some(process);
            detail.kernel_thread = false;
            detail.mark_all(Gap::NotRead);
        }
        let pid = process.0;
        let Some(kernel_thread) = self.running(process) else {
            detail.mark_all(Gap::Ended);
            return;
        };
        detail.kernel_thread = kernel_thread;
        // Threads' CPU is measured between reads of them shown one after
        // another, never across the time another tab was shown.
        if section == Section::Threads && self.last != Some(Section::Threads) {
            self.threads.forget();
        }
        self.last = Some(section);
        let gap = self.read_cgroup(pid, &mut detail.cgroup.value).err();
        detail.cgroup.gap = gap;
        match section {
            Section::History => {}
            Section::Memory => {
                detail.status.gap = self.read_status(pid, &mut detail.status.value).err();
                detail.rollup.gap = self.read_rollup(pid, &mut detail.rollup.value).err();
                detail.mappings.gap = self.read_mappings(pid, &mut detail.mappings.value).err();
            }
            Section::Files => {
                let read = self.files.read(&self.source, pid, &mut detail.files.value);
                detail.files.gap = read.err().map(|error| Gap::Unavailable((&error).into()));
            }
            Section::Threads => {
                let read = self
                    .threads
                    .read(&self.source, pid, at, &mut detail.threads.value);
                detail.threads.gap = read.err().map(|error| Gap::Unavailable((&error).into()));
            }
            Section::Environment => {
                detail.environment.gap = self
                    .read_environment(pid, &mut detail.environment.value)
                    .err();
            }
            Section::Limits => {
                detail.limits.gap = self.read_limits(pid, &mut detail.limits.value).err();
            }
        }
        // A read that failed because the process ended meanwhile says so.
        if self.running(process).is_none() {
            detail.mark_all(Gap::Ended);
        }
    }

    /// Whether `process` still runs, as a process rather than a zombie,
    /// under its pid; and if so, whether it is a kernel thread.
    fn running(&mut self, (pid, start): (u32, u64)) -> Option<bool> {
        let path = self.source.proc_path(format!("{pid}/stat"));
        Source::read_raw(&path, &mut self.buf).ok()?;
        let (fields, _) = parse_stat(&self.buf).ok()?;
        let alive = fields.start_ticks == start
            && !matches!(fields.state, ProcessState::Zombie | ProcessState::Dead);
        alive.then_some(fields.kernel_thread)
    }

    /// Reads file `name` of process `pid` into the buffer.
    fn read_text(&mut self, pid: u32, name: &str) -> Result<(), Gap> {
        let path = self.source.proc_path(format!("{pid}/{name}"));
        Source::read_raw(&path, &mut self.buf).map_err(|error| unreadable(&error))
    }

    fn read_cgroup(&mut self, pid: u32, cgroup: &mut Cgroup) -> Result<(), Gap> {
        self.read_text(pid, "cgroup")?;
        let found = parse_cgroup(&self.buf);
        cgroup.path.clear();
        cgroup.path.push_str(found.map_or("", |found| found.path));
        cgroup.hierarchy = found.map(|found| found.hierarchy);
        Ok(())
    }

    fn read_status(&mut self, pid: u32, status: &mut Status) -> Result<(), Gap> {
        self.read_text(pid, "status")?;
        *status = parse_status(&self.buf).map_err(|error| malformed(error.line))?;
        Ok(())
    }

    fn read_rollup(&mut self, pid: u32, rollup: &mut Rollup) -> Result<(), Gap> {
        self.read_text(pid, "smaps_rollup")?;
        *rollup = parse_rollup(&self.buf).map_err(|error| malformed(error.line))?;
        Ok(())
    }

    fn read_mappings(&mut self, pid: u32, mappings: &mut Mappings) -> Result<(), Gap> {
        self.read_text(pid, "smaps")?;
        mappings
            .parse(&self.buf)
            .map_err(|error| malformed(error.line))
    }

    fn read_environment(&mut self, pid: u32, environment: &mut Environment) -> Result<(), Gap> {
        let path = self.source.proc_path(format!("{pid}/environ"));
        Source::read_bytes_into(&path, &mut self.bytes)
            .map_err(|error| Gap::Unavailable((&error).into()))?;
        environment.parse(&self.bytes);
        Ok(())
    }

    fn read_limits(&mut self, pid: u32, limits: &mut Limits) -> Result<(), Gap> {
        self.read_text(pid, "limits")?;
        limits
            .parse(&self.buf)
            .map_err(|error| malformed(error.line))
    }
}

/// The gap a failed read leaves.
fn unreadable(error: &io::Error) -> Gap {
    Gap::Unavailable(error.into())
}

/// The gap a malformed file leaves.
fn malformed(line: usize) -> Gap {
    Gap::Unavailable(Unavailable::Malformed { line })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
