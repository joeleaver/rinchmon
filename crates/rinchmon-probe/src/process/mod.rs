//! Every process, from `/proc/<pid>/`: what it is, what it runs, where,
//! in which cgroup, and the CPU and memory it uses.
//!
//! A [`ProcessReader`] lists `/proc` on each sample and reads each
//! process's files. What is cheap is read on every sample; what is not is
//! read when the caller asks, through [`Reads`]:
//!
//! - every sample: `stat` (CPU time, threads, nice, state, start time,
//!   resident memory);
//! - when a process first appears and on [`Reads::refresh`]: `status`
//!   (user, the parts of its resident memory, swap), which a kernel thread
//!   has nothing in and is not read for;
//! - [`Reads::waiting_of`]: each thread's `schedstat` and, with the
//!   kernel's delay accounting on, its `stat`, for the time spent waiting
//!   for a CPU and for I/O, of the processes asked for.
//!   `/proc/<pid>/schedstat` counts the main thread alone, so a process
//!   with many threads has each read;
//! - [`Reads::memory`] and [`Reads::memory_of`]: `smaps_rollup`, for the
//!   proportional figures (PSS), which make the kernel walk every mapping.
//!   The last figures read are kept, and are what [`Process::ram`] gives;
//! - [`Reads::refresh`]: the working folder and the cgroup, which change
//!   rarely. Both are also read when a process first appears, and the
//!   command line whenever its name changes (it ran a new program).
//!
//! What each costs, measured on a desktop with about 1,500 processes and
//! 11,000 threads (`examples/process_cost.rs` measures it again):
//! `stat` and `status` about 30 ms a sample; with the working folder and
//! cgroup, 37 ms; with each thread's waiting, 83 ms; with every process's
//! `smaps_rollup`, about a second, nearly all of it the kernel walking
//! mappings (a large browser or Electron process alone takes 25 to 60
//! ms). So waiting is read for the rows a person is looking at, and the
//! proportional figures every few seconds rather than every second, with
//! the resident ones standing in, marked, until a process's are read.
//!
//! A process that ends between the listing and the reads is a normal
//! event: it is left out of the sample, and listed in
//! [`ProcessReader::ended`].

mod column;
mod files;
mod history;
mod io;
mod kept;
pub(crate) mod listing;
mod load;
mod minutes;
mod parse;
mod points;
mod project;
mod reader;
pub mod run_delay;
mod stale;

pub use history::{HistoryShape, Point, Points, ProcessHistories, SPARE_COLUMNS, Unread};
pub use io::{IoCounters, parse_io};
pub use load::ProcessLoad;
pub use minutes::MemoryChange;
pub use parse::{
    CgroupHierarchy, CgroupPath, MemoryDetail, ProcStat, ProcessState, SchedStat, Status,
    parse_cgroup, parse_schedstat, parse_smaps_rollup, parse_stat, parse_status,
};
pub use project::{Project, RepoRoot, project_of};
pub use reader::{Ended, Part, ProcessReader, Reads};
pub use stale::{MemoryCredit, MemoryPlan, Staleness, stale_memory};

/// The most bytes of a command line a [`Process`] keeps: 4 KiB, the
/// kernel's `PATH_MAX`, so the program's path and the leading arguments
/// that name it ([`program`](crate::apps::program) reads up to an
/// interpreter's script) are kept whole, and sixteen times what a name card
/// shows. A command line can run to megabytes (the kernel allows each
/// argument 128 KiB, `MAX_ARG_STRLEN`), and a browser's or a Java
/// program's often runs past this; what is past it is never shown.
pub const CMDLINE_KEPT: usize = 4096;

/// Whether a command line was cut at [`CMDLINE_KEPT`], and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// Kept whole.
    Whole,
    /// Cut just before a NUL or a space: what is kept is whole words.
    BeforeSeparator,
    /// Cut inside a word: the last word kept is a part of one.
    InWord,
}

/// The kernel's clock ticks a second, which `stat`'s times count in
/// ([`ProcStat::start_ticks`] and the CPU times).
#[must_use]
pub fn clock_ticks_per_second() -> u64 {
    rustix::param::clock_ticks_per_second()
}

use std::time::Instant;

use crate::error::Unavailable;

/// One process, as the last sample read it.
#[derive(Debug, Clone)]
pub struct Process {
    pid: u32,
    /// Whether a sample has read it: a process kept to stand for a new
    /// one has not.
    read: bool,
    /// Whether the last sample was the first to read it.
    new: bool,
    /// When a sample first found it, if it started while the reader was
    /// sampling; `None` for one already running at the reader's first
    /// sample.
    appeared: Option<Instant>,
    comm: String,
    stat: ProcStat,
    /// Its resident memory in bytes, from `stat` on every sample.
    resident: u64,
    /// [`resident`](Self::resident) when its proportional memory was last
    /// read, to tell whether it has moved since. `stat`'s figure is
    /// compared with `stat`'s, never with `smaps_rollup`'s `Rss`: the
    /// kernel keeps resident memory in per-CPU counters, and `stat` gives
    /// their quick, approximate sum (`get_mm_counter`) where
    /// `smaps_rollup` counts the pages, so the two can differ by megabytes
    /// on a machine with many CPUs while nothing moves. The approximate
    /// sum can still jump when the per-CPU parts are folded in: that costs
    /// one read, which takes a new figure to compare with.
    resident_when_read: u64,
    status: Result<Status, Unavailable>,
    /// Its command line's first [`CMDLINE_KEPT`] bytes.
    cmdline: String,
    /// Whether the command line was longer than what is kept, and where
    /// the cut fell.
    cmdline_cut: Cut,
    cmdline_read: Result<(), Unavailable>,
    /// The working folder: the link's target as the kernel wrote it, or a
    /// lossy copy of it when it is not UTF-8.
    cwd: String,
    /// The link's target when it is not UTF-8, to tell whether it changed;
    /// empty when [`cwd`](Self::cwd) is the target itself, as nearly
    /// always, so a folder is held once.
    cwd_not_utf8: Vec<u8>,
    cwd_read: Result<(), Unavailable>,
    project: Option<Project>,
    cgroup: String,
    cgroup_hierarchy: CgroupHierarchy,
    cgroup_read: Result<(), Unavailable>,
    memory: Option<(Instant, Result<MemoryDetail, Unavailable>)>,
    /// Its storage I/O counters when last read ([`Reads::io`]).
    io: Result<IoCounters, Unavailable>,
    load: ProcessLoad,
    counters: load::Counters,
    /// Its memory once a minute, for its change over ten minutes. Held in
    /// the process, so it costs nothing to keep and goes when it does.
    minutes: minutes::Minutes,
}

/// Nothing read yet.
const UNREAD: Result<(), Unavailable> = Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));

/// No I/O counters read yet.
const UNREAD_IO: Result<IoCounters, Unavailable> =
    Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));

impl Process {
    fn new(pid: u32) -> Self {
        Self {
            pid,
            read: false,
            new: false,
            appeared: None,
            comm: String::new(),
            stat: ProcStat::default(),
            resident: 0,
            resident_when_read: 0,
            status: Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound)),
            cmdline: String::new(),
            cmdline_cut: Cut::Whole,
            cmdline_read: UNREAD,
            cwd: String::new(),
            cwd_not_utf8: Vec::new(),
            cwd_read: UNREAD,
            project: None,
            cgroup: String::new(),
            cgroup_hierarchy: CgroupHierarchy::Unified,
            cgroup_read: UNREAD,
            memory: None,
            io: UNREAD_IO,
            load: ProcessLoad::default(),
            counters: load::Counters::default(),
            minutes: minutes::Minutes::default(),
        }
    }

    /// Makes a kept process ready to stand for a new one, keeping its
    /// strings' buffers. The command line's is at most [`CMDLINE_KEPT`]
    /// bytes, and is fitted to the next one read
    /// (`files::fit`), so a process kept for reuse never holds much more
    /// than the last command line it read.
    fn reset(&mut self, pid: u32) {
        self.pid = pid;
        self.read = false;
        self.new = false;
        self.appeared = None;
        self.comm.clear();
        self.stat = ProcStat::default();
        self.resident = 0;
        self.resident_when_read = 0;
        self.status = Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
        self.cmdline.clear();
        self.cmdline_cut = Cut::Whole;
        self.cmdline_read = UNREAD;
        self.cwd.clear();
        self.cwd_not_utf8.clear();
        self.cwd_read = UNREAD;
        self.project = None;
        self.cgroup.clear();
        self.cgroup_hierarchy = CgroupHierarchy::Unified;
        self.cgroup_read = UNREAD;
        self.memory = None;
        self.io = UNREAD_IO;
        self.load = ProcessLoad::default();
        self.counters = load::Counters::default();
        self.minutes.clear();
    }

    /// When a sample first found it, for a process that started while the
    /// reader was sampling: it started at most a sampling interval before.
    /// `None` for one already running when the reader first sampled, whose
    /// age the reader does not know.
    #[must_use]
    pub fn appeared(&self) -> Option<Instant> {
        self.appeared
    }

    /// Whether the last sample was the first to read it: it started since
    /// the sample before (or the pid was taken by a new process).
    #[must_use]
    pub fn is_new(&self) -> bool {
        self.new
    }

    /// Its process id.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Its pid and start time together: what tells it apart from a later
    /// process that reuses the pid.
    #[must_use]
    pub fn id(&self) -> (u32, u64) {
        (self.pid, self.stat.start_ticks)
    }

    /// The kernel's name for it (`comm`): its program's name cut to 15
    /// bytes, or whatever it set itself; a kernel worker's says what it is
    /// working on.
    #[must_use]
    pub fn comm(&self) -> &str {
        &self.comm
    }

    /// What `/proc/<pid>/stat` said.
    #[must_use]
    pub fn stat(&self) -> &ProcStat {
        &self.stat
    }

    /// What `/proc/<pid>/status` said when last read (when the process
    /// appeared, and on each [`Reads::refresh`]): its user, the parts of
    /// its resident memory, and its swap. A kernel thread's is empty, as
    /// the kernel writes it, and not read.
    ///
    /// # Errors
    ///
    /// Why the file could not be read or parsed.
    pub fn status(&self) -> Result<&Status, Unavailable> {
        self.status.as_ref().map_err(|error| *error)
    }

    /// Its command line, its arguments separated by NUL characters, as the
    /// kernel gives it, without the last NUL: its first [`CMDLINE_KEPT`]
    /// bytes, cut between characters, and
    /// [`cmdline_cut`](Self::cmdline_cut) says when there was more. Empty
    /// for a kernel thread and a zombie. Bytes that are not UTF-8 are
    /// replaced.
    ///
    /// It is read when the process appears and again when its name
    /// changes, so a process that rewrites its own arguments
    /// (`setproctitle`) without changing its name keeps the first reading.
    ///
    /// # Errors
    ///
    /// Why the file could not be read.
    pub fn cmdline(&self) -> Result<&str, Unavailable> {
        self.cmdline_read.map(|()| self.cmdline.as_str())
    }

    /// Whether the command line was longer than the [`CMDLINE_KEPT`]
    /// bytes [`cmdline`](Self::cmdline) keeps of it.
    #[must_use]
    pub fn cmdline_cut(&self) -> bool {
        self.cmdline_cut != Cut::Whole
    }

    /// Its arguments: the [`cmdline`](Self::cmdline) split at each NUL.
    /// None when the command line could not be read or is empty. Of a
    /// command line that was cut, the word the cut fell in (after the last
    /// NUL or space kept) is left out, so no argument ends in a part of a
    /// word: a rewritten title (`setproctitle`), one argument of words
    /// separated by spaces, keeps its whole words. A cut that fell just
    /// before a NUL or a space left whole words, and leaves none out.
    pub fn args(&self) -> impl Iterator<Item = &str> {
        let mut text = self.cmdline().unwrap_or("");
        if self.cmdline_cut == Cut::InWord {
            let end = text.rfind(['\0', ' ']).unwrap_or(0);
            text = text[..end].trim_end_matches(['\0', ' ']);
        }
        text.split('\0').filter(move |_| !text.is_empty())
    }

    /// The folder it works in, when read; a process of another user's
    /// cannot be read without privilege.
    ///
    /// # Errors
    ///
    /// Why the link could not be read: `PermissionDenied` for another
    /// user's process, and for a kernel thread, which works in no folder,
    /// `NotFound`.
    pub fn cwd(&self) -> Result<&str, Unavailable> {
        self.cwd_read.map(|()| self.cwd.as_str())
    }

    /// Whether the working folder last read is `target`, as the kernel
    /// wrote it.
    fn cwd_is(&self, target: &[u8]) -> bool {
        if self.cwd_not_utf8.is_empty() {
            self.cwd.as_bytes() == target
        } else {
            self.cwd_not_utf8 == target
        }
    }

    /// The project its working folder is in, when that folder is in a git
    /// repository.
    #[must_use]
    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// Its cgroup, as [`parse_cgroup`] chooses it: the v2 path, such as
    /// `/user.slice/user-1001.slice/user@1001.service/app.slice/app-x.scope`,
    /// or systemd's v1 one. `None` when neither is there (cgroup v1 without
    /// systemd).
    ///
    /// # Errors
    ///
    /// Why the file could not be read.
    pub fn cgroup(&self) -> Result<Option<CgroupPath<'_>>, Unavailable> {
        self.cgroup_read.map(|()| {
            (!self.cgroup.is_empty()).then_some(CgroupPath {
                path: self.cgroup.as_str(),
                hierarchy: self.cgroup_hierarchy,
            })
        })
    }

    /// Its proportional memory from `smaps_rollup`, and when it was read;
    /// `None` until it is first read. A process of another user's cannot
    /// be read without privilege.
    #[must_use]
    pub fn memory(&self) -> Option<(Instant, Result<&MemoryDetail, Unavailable>)> {
        self.memory
            .as_ref()
            .map(|(at, detail)| (*at, detail.as_ref().map_err(|error| *error)))
    }

    /// Its memory in bytes: its proportional share (PSS) from the last
    /// read of `smaps_rollup`, which divides each shared page among the
    /// processes that map it, so that sums count it once. Until one has
    /// been read (or when it could not be), its resident memory (RSS) from
    /// this sample's `stat`, which counts shared pages in full, and
    /// [`proportional`](Self::proportional) says so.
    #[must_use]
    pub fn ram(&self) -> u64 {
        match self.proportional_memory() {
            Some(detail) => detail.pss,
            None => self.resident,
        }
    }

    /// Its resident memory (RSS) in bytes, from this sample's `stat`:
    /// shared pages counted in full, in every process that maps them.
    #[must_use]
    pub fn resident(&self) -> u64 {
        self.resident
    }

    /// Its swapped-out memory in bytes, as [`ram`](Self::ram) is:
    /// `SwapPss` once `smaps_rollup` has been read, `VmSwap` from the last
    /// read of `status` until then.
    #[must_use]
    pub fn swap(&self) -> u64 {
        match self.proportional_memory() {
            Some(detail) => detail.swap_pss,
            None => self.status.as_ref().map_or(0, |status| status.swap),
        }
    }

    /// How much its memory ([`ram`](Self::ram) and [`swap`](Self::swap))
    /// changed over the last ten minutes, as of `at`, or since it was first
    /// seen, for a process seen less than ten minutes ago: `None` until a
    /// sample has read it. When its proportional memory is first read the
    /// count starts again (the resident figure before it is not compared),
    /// so on that sample, as on its first, it is no change over no time.
    #[must_use]
    pub fn memory_change(&self, at: Instant) -> Option<MemoryChange> {
        self.minutes.change(
            at,
            self.ram().saturating_add(self.swap()),
            self.proportional(),
        )
    }

    /// Whether [`ram`](Self::ram) and [`swap`](Self::swap) are the
    /// proportional figures, rather than the resident ones standing in
    /// until those are read.
    #[must_use]
    pub fn proportional(&self) -> bool {
        self.proportional_memory().is_some()
    }

    fn proportional_memory(&self) -> Option<&MemoryDetail> {
        self.memory
            .as_ref()
            .and_then(|(_, detail)| detail.as_ref().ok())
    }

    /// What it caused to be read from and written to storage since it
    /// started, as last read: on a sample with [`Reads::io`], and only for
    /// a process that is not a kernel thread.
    ///
    /// # Errors
    ///
    /// Why the file could not be read: `PermissionDenied` for another
    /// user's process, which needs privilege; `NotFound` until it is read.
    pub fn io(&self) -> Result<IoCounters, Unavailable> {
        self.io
    }

    /// The CPU it used and waited for, from the last samples.
    #[must_use]
    pub fn load(&self) -> &ProcessLoad {
        &self.load
    }
}
