//! Reading every process's files on each sample, into buffers that are
//! kept and reused.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::Process;
use super::listing::Lister;
use super::load::Waits;
use super::parse::{
    Status, parse_cgroup, parse_schedstat, parse_smaps_rollup, parse_stat, parse_status,
};
use super::project::{RepoRoot, find_repo, project_of};
use crate::error::{ProbeError, Unavailable};
use crate::source::Source;

/// How many ended processes are kept to stand for new ones, so a process
/// that starts reuses an ended one's buffers instead of allocating.
const SPARE_PROCESSES: usize = 256;

/// What to read on a sample beyond `stat`, which is read every time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Reads<'a> {
    /// Read the waiting for a CPU (and for I/O, with delay accounting on)
    /// of each thread of these processes, by pid, for
    /// [`ProcessLoad::waiting`](super::ProcessLoad): the rows the user is
    /// looking at. Every thread's file is read, so this costs about as
    /// much as `stat` and `status` of every process when it covers them
    /// all; an app's waiting is its cgroup's
    /// [`cpu_pressure`](crate::apps::CgroupStats::cpu_pressure) instead.
    /// A process left out has no waiting until it has been asked for on
    /// two samples running. In increasing order, as it is searched by
    /// halves; a pid out of order may be missed.
    pub waiting_of: &'a [u32],
    /// Which of [`waiting_of`](Self::waiting_of) are read on this sample:
    /// the others keep their figure, and the counters it was taken from,
    /// until their part's turn, so reading them a part a sample spreads the
    /// cost and their figures span the samples between. A process asked
    /// for with no figure yet is read on any sample, so it has one from
    /// its second.
    pub waiting: Part,
    /// Read the proportional memory (`smaps_rollup`) of this part of the
    /// processes: [`Part::ALL`] for every one, or a part of them on each
    /// sample, so the cost of reading them all is spread over several.
    pub memory: Option<Part>,
    /// Read the proportional memory of these processes, by pid, even when
    /// [`memory`](Self::memory) is off: the rows the user has expanded. In
    /// increasing order, as [`waiting_of`](Self::waiting_of) is.
    pub memory_of: &'a [u32],
    /// Read every process's working folder, cgroup and `status` (its user,
    /// the parts of its resident memory, and swap) again.
    pub refresh: bool,
}

/// One of `of` equal parts of the processes, by pid: the processes whose
/// pid leaves `index` when divided by `of`. Taking `index` 0, 1, … `of` − 1
/// on successive samples covers every process once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    /// Which part, below [`of`](Self::of).
    pub index: u32,
    /// How many parts (at least one).
    pub of: u32,
}

impl Default for Part {
    /// Every process.
    fn default() -> Self {
        Self::ALL
    }
}

impl Part {
    /// Every process.
    pub const ALL: Self = Self { index: 0, of: 1 };

    /// The part `sample` (counting up from any number) reads, of `of`.
    #[must_use]
    pub fn of_sample(sample: u64, of: u32) -> Self {
        let of = of.max(1);
        Self {
            index: u32::try_from(sample % u64::from(of)).unwrap_or(0),
            of,
        }
    }

    /// Whether process `pid` is in it.
    #[must_use]
    pub fn holds(self, pid: u32) -> bool {
        pid % self.of.max(1) == self.index
    }
}

/// A process that has ended since the sample before: its pid and start
/// time, as [`Process::id`] gives them.
pub type Ended = (u32, u64);

/// Reads every process on each [`sample`](Self::sample).
///
/// Each process keeps its strings from one sample to the next, and an
/// ended process's are kept to stand for the next new one, so a sample
/// with no new processes allocates nothing, and a process that starts
/// allocates at most once.
#[derive(Debug)]
pub struct ProcessReader {
    source: Source,
    proc_dir: PathBuf,
    files: Files,
    pids: Vec<u32>,
    processes: Vec<Process>,
    next: Vec<Process>,
    spare: Vec<Process>,
    ended: Vec<Ended>,
}

/// What reading one process's files needs: the buffers, kept between
/// processes and samples.
#[derive(Debug)]
struct Files {
    /// `proc/` under the source's root, as text, to build paths from.
    proc_root: String,
    /// The path being read.
    path: String,
    /// The file being read.
    buf: String,
    /// The command line being read, which need not be UTF-8.
    bytes: Vec<u8>,
    lister: Lister,
    tids: Vec<u32>,
    ticks_per_second: u64,
    /// The size of a memory page, in bytes, which `stat` counts in.
    page_size: u64,
    /// Whether the kernel's delay accounting is on, read with the waits.
    delay_accounting: bool,
}

impl ProcessReader {
    /// A reader of `source`'s `proc/`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        let proc_dir = source.proc_path("");
        Self {
            source: source.clone(),
            files: Files {
                proc_root: proc_dir.to_string_lossy().trim_end_matches('/').to_owned(),
                path: String::new(),
                buf: String::new(),
                bytes: Vec::new(),
                lister: Lister::new(),
                tids: Vec::new(),
                ticks_per_second: rustix::param::clock_ticks_per_second(),
                page_size: rustix::param::page_size() as u64,
                delay_accounting: false,
            },
            proc_dir,
            pids: Vec::new(),
            processes: Vec::new(),
            next: Vec::new(),
            spare: Vec::new(),
            ended: Vec::new(),
        }
    }

    /// Lists and reads every process now, `at` being the caller's clock
    /// just before the call (the rates are over the time between one
    /// sample's `at` and the next's), reading what `reads` asks beyond the
    /// usual. The processes come in order of pid.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when `/proc` cannot be listed. A process whose
    /// `stat` cannot be read has ended, and is left out; any other file of
    /// a process that cannot be read makes that value
    /// [`Unavailable`].
    pub fn sample(&mut self, at: Instant, reads: &Reads<'_>) -> Result<&[Process], ProbeError> {
        // A failed sample has seen nothing end.
        self.ended.clear();
        self.files
            .lister
            .numbers(&self.proc_dir, &mut self.pids)
            .map_err(|source| ProbeError::Read {
                path: self.proc_dir.clone(),
                source,
            })?;
        self.pids.sort_unstable();
        if !reads.waiting_of.is_empty() {
            self.files.read_delay_accounting();
        }
        let mut old = self.processes.drain(..).peekable();
        for &pid in &self.pids {
            while let Some(gone) = old.next_if(|process| process.pid < pid) {
                retire(gone, &mut self.ended, &mut self.spare);
            }
            let mut process = match old.next_if(|process| process.pid == pid) {
                Some(process) => process,
                None => fresh(&mut self.spare, pid),
            };
            match self.files.read(&mut process, at, reads, &self.source) {
                Ok(replaced) => {
                    self.ended.extend(replaced);
                    self.next.push(process);
                }
                Err(Gone) => retire(process, &mut self.ended, &mut self.spare),
            }
        }
        for gone in old {
            retire(gone, &mut self.ended, &mut self.spare);
        }
        std::mem::swap(&mut self.processes, &mut self.next);
        // The two lists take turns; the one the next sample fills is grown
        // now, so that sample need not grow it while the count is steady.
        self.next.reserve(self.processes.len());
        Ok(&self.processes)
    }

    /// Whether the kernel's delay accounting was on when waits were last
    /// read: without it no process's [`io`](super::ProcessLoad::io) is
    /// known. `false` until a sample has read waits.
    #[must_use]
    pub fn delay_accounting(&self) -> bool {
        self.files.delay_accounting
    }

    /// The processes the last sample read, in order of pid.
    #[must_use]
    pub fn processes(&self) -> &[Process] {
        &self.processes
    }

    /// The processes that ended since the sample before the last: those it
    /// read and the last did not, and those it found had been replaced by
    /// a new process with the same pid.
    #[must_use]
    pub fn ended(&self) -> &[Ended] {
        &self.ended
    }
}

/// A process seen on an earlier sample is gone: it is listed as ended
/// (when it had been read), and kept to stand for a new one.
fn retire(process: Process, ended: &mut Vec<Ended>, spare: &mut Vec<Process>) {
    if process.read {
        ended.push(process.id());
    }
    if spare.len() < SPARE_PROCESSES {
        spare.push(process);
    }
}

/// A process to read `pid` into: a kept one when there is one.
fn fresh(spare: &mut Vec<Process>, pid: u32) -> Process {
    match spare.pop() {
        Some(mut process) => {
            process.reset(pid);
            process
        }
        None => Process::new(pid),
    }
}

/// The process ended before its `stat` could be read.
struct Gone;

impl Files {
    /// Reads `process`'s files. A process seen before whose `stat` now
    /// shows another start time has been replaced by a new one with the
    /// same pid: it is read as new, and the one it replaced is returned.
    fn read(
        &mut self,
        process: &mut Process,
        at: Instant,
        reads: &Reads<'_>,
        source: &Source,
    ) -> Result<Option<Ended>, Gone> {
        let pid = process.pid;
        self.set_path(pid, "stat");
        Source::read_raw(Path::new(&self.path), &mut self.buf).map_err(|_| Gone)?;
        // A malformed `stat` is not what the kernel writes; the process is
        // left out rather than shown with nothing known of it.
        let (stat, comm) = parse_stat(&self.buf).map_err(|_| Gone)?;
        let mut replaced = None;
        if process.read && stat.start_ticks != process.stat.start_ticks {
            replaced = Some(process.id());
            process.reset(pid);
        }
        let is_new = !process.read;
        process.read = true;
        let renamed = process.comm != comm;
        if renamed {
            process.comm.clear();
            process.comm.push_str(comm);
        }
        process.stat = stat;
        process.resident = stat.rss_pages.saturating_mul(self.page_size);
        process.load.advance_cpu(
            &mut process.counters,
            stat.cpu_ticks(),
            at,
            self.ticks_per_second,
        );

        if stat.kernel_thread {
            // A kernel thread's `status` names no memory and user 0.
            process.status = Ok(Status::default());
        } else if is_new || reads.refresh {
            self.set_path(pid, "status");
            process.status = self
                .read_text()
                .and_then(|()| parse_status(&self.buf).map_err(|error| Unavailable::from(&error)));
        }

        if is_new || renamed {
            self.read_cmdline(process);
        }
        if is_new || reads.refresh {
            self.read_cgroup(process);
            self.read_cwd(process, source);
        }
        if reads.memory.is_some_and(|part| part.holds(pid))
            || reads.memory_of.binary_search(&pid).is_ok()
        {
            self.read_memory(process, at);
        }
        if reads.waiting_of.binary_search(&pid).is_ok() {
            if reads.waiting.holds(pid) || process.load.waiting.is_none() {
                match self.read_waits(process) {
                    Ok(waits) => process.load.advance_waits(
                        &mut process.counters,
                        waits,
                        at,
                        self.ticks_per_second,
                    ),
                    Err(_) => process.load.forget_waits(&mut process.counters),
                }
            }
        } else {
            // Not asked for: an old figure would stand as a current one, and
            // the next read would be taken against a stale one.
            process.load.forget_waits(&mut process.counters);
        }
        Ok(replaced)
    }

    /// Points `path` at the file `name` of process `pid`.
    fn set_path(&mut self, pid: u32, name: &str) {
        self.path.clear();
        // Writing to a `String` cannot fail.
        let _ = write!(self.path, "{}/{pid}/{name}", self.proc_root);
    }

    /// Points `path` at the file `name` of thread `tid` of process `pid`.
    fn set_thread_path(&mut self, pid: u32, tid: u32, name: &str) {
        self.path.clear();
        let _ = write!(self.path, "{}/{pid}/task/{tid}/{name}", self.proc_root);
    }

    /// Reads the file at `path` into `buf`.
    fn read_text(&mut self) -> Result<(), Unavailable> {
        Source::read_raw(Path::new(&self.path), &mut self.buf).map_err(|e| Unavailable::from(&e))
    }

    /// Reads `/proc/sys/kernel/task_delayacct`: delay accounting is on
    /// when it holds 1. A kernel without the file has it off.
    fn read_delay_accounting(&mut self) {
        self.path.clear();
        let _ = write!(self.path, "{}/sys/kernel/task_delayacct", self.proc_root);
        self.delay_accounting = self.read_text().is_ok() && self.buf.trim() == "1";
    }

    fn read_cmdline(&mut self, process: &mut Process) {
        self.set_path(process.pid, "cmdline");
        self.bytes.clear();
        let read = std::fs::File::open(Path::new(&self.path))
            .and_then(|mut file| file.read_to_end(&mut self.bytes));
        process.cmdline_read = read.map(drop).map_err(|error| Unavailable::from(&error));
        process.cmdline.clear();
        if process.cmdline_read.is_ok() {
            let args = self.bytes.strip_suffix(b"\0").unwrap_or(&self.bytes);
            process.cmdline.push_str(&String::from_utf8_lossy(args));
        }
    }

    fn read_cgroup(&mut self, process: &mut Process) {
        self.set_path(process.pid, "cgroup");
        process.cgroup_read = self.read_text();
        let parsed = parse_cgroup(&self.buf).filter(|_| process.cgroup_read.is_ok());
        let path = parsed.map_or("", |cgroup| cgroup.path);
        if process.cgroup != path {
            process.cgroup.clear();
            process.cgroup.push_str(path);
        }
        if let Some(cgroup) = parsed {
            process.cgroup_hierarchy = cgroup.hierarchy;
        }
    }

    /// Reads the working folder, and when it has changed, finds its
    /// project. A kernel thread's is the root: it is not read.
    fn read_cwd(&mut self, process: &mut Process, source: &Source) {
        if process.stat.kernel_thread {
            process.cwd_read = Err(Unavailable::Unreadable(ErrorKind::NotFound));
            return;
        }
        self.set_path(process.pid, "cwd");
        let target = match self.lister.read_link(Path::new(&self.path)) {
            Ok(target) => target,
            Err(error) => {
                process.cwd_read = Err(Unavailable::from(&error));
                process.project = None;
                return;
            }
        };
        let changed = process.cwd_read.is_err() || process.cwd_raw != target;
        process.cwd_read = Ok(());
        if changed {
            process.cwd_raw.clear();
            process.cwd_raw.extend_from_slice(target);
            process.cwd.clear();
            process
                .cwd
                .push_str(&String::from_utf8_lossy(&process.cwd_raw));
            process.project =
                find_repo(source, process.pid, &process.cwd_raw).and_then(|(root, git_file)| {
                    project_of(Some(RepoRoot {
                        root: &root,
                        git_file: git_file.as_deref(),
                    }))
                });
        }
    }

    fn read_memory(&mut self, process: &mut Process, at: Instant) {
        let detail = if process.stat.kernel_thread {
            Ok(super::MemoryDetail::default())
        } else {
            self.set_path(process.pid, "smaps_rollup");
            self.read_text().and_then(|()| {
                parse_smaps_rollup(&self.buf).map_err(|error| Unavailable::from(&error))
            })
        };
        process.memory = Some((at, detail));
    }

    /// Sums the waits of every thread of `process`. A process with one
    /// thread has it read from its own files, which count its main thread
    /// alone; one with more has each thread read.
    fn read_waits(&mut self, process: &Process) -> Result<Waits, Unavailable> {
        let pid = process.pid;
        if process.stat.threads <= 1 {
            self.set_path(pid, "schedstat");
            self.read_text()?;
            let sched = parse_schedstat(&self.buf).map_err(|e| Unavailable::from(&e))?;
            return Ok(Waits {
                cpu_ns: sched.wait_ns,
                io_ticks: self.delay_accounting.then_some(process.stat.blkio_ticks),
            });
        }
        self.set_path(pid, "task");
        let mut tids = std::mem::take(&mut self.tids);
        let listed = self.lister.numbers(Path::new(&self.path), &mut tids);
        let waits = listed
            .map_err(|error| Unavailable::from(&error))
            .and_then(|()| self.sum_threads(pid, &tids));
        self.tids = tids;
        waits
    }

    /// Sums the waits of the threads `tids` of process `pid`. A thread that
    /// has ended since the listing, or cannot be read, counts nothing;
    /// when no thread's can be read, the waits are unavailable.
    fn sum_threads(&mut self, pid: u32, tids: &[u32]) -> Result<Waits, Unavailable> {
        let mut waits = Waits {
            cpu_ns: 0,
            io_ticks: self.delay_accounting.then_some(0),
        };
        let mut read_any = false;
        for &tid in tids {
            self.set_thread_path(pid, tid, "schedstat");
            if self.read_text().is_ok()
                && let Ok(sched) = parse_schedstat(&self.buf)
            {
                waits.cpu_ns += sched.wait_ns;
                read_any = true;
            }
            if let Some(io_ticks) = &mut waits.io_ticks {
                self.set_thread_path(pid, tid, "stat");
                if self.read_text().is_ok()
                    && let Ok((stat, _)) = parse_stat(&self.buf)
                {
                    *io_ticks += stat.blkio_ticks;
                }
            }
        }
        // A kernel built without scheduler statistics has no `schedstat`:
        // the waits are unknown, not zero. Delay accounting needs those
        // statistics too, so no I/O figure is lost.
        if read_any {
            Ok(waits)
        } else {
            Err(Unavailable::Unreadable(ErrorKind::NotFound))
        }
    }
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "reader_waits_tests.rs"]
mod waits_tests;

#[cfg(test)]
#[path = "cwd_tests.rs"]
mod cwd_tests;

#[cfg(test)]
#[path = "memory_tests.rs"]
mod memory_tests;
