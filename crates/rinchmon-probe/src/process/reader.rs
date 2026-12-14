//! Reading every process's files on each sample, into buffers that are
//! kept and reused.

use std::fs::File;
use std::path::PathBuf;
use std::time::Instant;

use super::Process;
use super::files::{Files, Gone};
use super::kept::{KeptFiles, live_budget};
use super::listing::Lister;
use super::run_delay::RunDelays;
use crate::error::ProbeError;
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
    /// [`memory`](Self::memory) is off: those out of date, as
    /// [`stale_memory`](super::stale_memory) chooses them. In increasing
    /// order, as [`waiting_of`](Self::waiting_of) is.
    pub memory_of: &'a [u32],
    /// Read every process's working folder again: it changes as it runs.
    /// Its cgroup and `status` (its user, the parts of its resident memory,
    /// and swap) are read when it appears or runs another program, and
    /// again with its proportional memory, at that read's slower pace; a
    /// process whose proportional memory has not been read, or cannot be,
    /// has them read again on a refresh as well, since its swap comes from
    /// `status` alone.
    pub refresh: bool,
    /// Read every process's storage I/O counters (`/proc/<pid>/io`),
    /// kernel threads' included, for [`Process::io`]. Another user's
    /// process, and a kernel thread, cannot be read without privilege.
    pub io: bool,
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
#[expect(
    clippy::vec_box,
    reason = "a Process is hundreds of bytes and moves between the lists and the spares: boxed, each list slot is a pointer, and a process costs one Process wherever it is"
)]
pub struct ProcessReader {
    source: Source,
    proc_dir: PathBuf,
    files: Files,
    pids: Vec<u32>,
    /// The processes the last sample read, each in a box of its own, so
    /// that the two lists taking turns, and the spares, hold a pointer
    /// per slot: a process costs one [`Process`] whichever list it is in.
    processes: Vec<Box<Process>>,
    next: Vec<Box<Process>>,
    /// Each process's `stat` kept open, beside it in `processes`.
    stat_files: Vec<Option<File>>,
    /// The same for `next`.
    next_files: Vec<Option<File>>,
    spare: Vec<Box<Process>>,
    ended: Vec<Ended>,
}

impl ProcessReader {
    /// A reader of `source`'s `proc/`.
    ///
    /// Reading the live system, each process's `stat` is kept open between
    /// samples, and the first reader made raises the process's soft limit
    /// on open files to make room for them (see the `kept` module).
    #[must_use]
    pub fn new(source: &Source) -> Self {
        let budget = if source.is_live() { live_budget() } else { 0 };
        Self::keeping(source, budget)
    }

    /// A reader of `source`'s `proc/` that keeps at most `budget` files
    /// open between samples.
    fn keeping(source: &Source, budget: usize) -> Self {
        let proc_dir = source.proc_path("");
        let mut reader = Self {
            source: source.clone(),
            files: Files {
                proc_root: proc_dir.to_string_lossy().trim_end_matches('/').to_owned(),
                path: String::new(),
                buf: String::new(),
                bytes: Vec::new(),
                lister: Lister::new(),
                tids: Vec::new(),
                run_delays: RunDelays::default(),
                ticks_per_second: rustix::param::clock_ticks_per_second(),
                page_size: rustix::param::page_size() as u64,
                delay_accounting: false,
                sampled: false,
                kept: KeptFiles::new(budget),
                #[cfg(test)]
                end_after_stat: None,
            },
            proc_dir,
            pids: Vec::new(),
            processes: Vec::new(),
            next: Vec::new(),
            stat_files: Vec::new(),
            next_files: Vec::new(),
            spare: Vec::new(),
            ended: Vec::new(),
        };
        reader.files.read_delay_accounting();
        reader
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
    /// [`Unavailable`](crate::error::Unavailable).
    pub fn sample(
        &mut self,
        at: Instant,
        reads: &Reads<'_>,
    ) -> Result<&[Box<Process>], ProbeError> {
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
        // Whether delay accounting is on is read when the reader is made,
        // and again with the folders, so turning it on shows within a
        // refresh.
        if reads.refresh {
            self.files.read_delay_accounting();
        }
        let mut old = self
            .processes
            .drain(..)
            .zip(self.stat_files.drain(..))
            .peekable();
        for &pid in &self.pids {
            while let Some(gone) = old.next_if(|(process, _)| process.pid < pid) {
                retire(gone, &mut self.files.kept, &mut self.ended, &mut self.spare);
            }
            let (mut process, mut file) = match old.next_if(|(process, _)| process.pid == pid) {
                Some(kept) => kept,
                None => (fresh(&mut self.spare, pid), None),
            };
            match self
                .files
                .read(&mut process, &mut file, at, reads, &self.source)
            {
                Ok(replaced) => {
                    self.ended.extend(replaced);
                    self.next.push(process);
                    self.next_files.push(file);
                }
                Err(Gone(replaced)) => {
                    self.ended.extend(replaced);
                    retire(
                        (process, file),
                        &mut self.files.kept,
                        &mut self.ended,
                        &mut self.spare,
                    );
                }
            }
        }
        for gone in old {
            retire(gone, &mut self.files.kept, &mut self.ended, &mut self.spare);
        }
        self.files.sampled = true;
        std::mem::swap(&mut self.processes, &mut self.next);
        std::mem::swap(&mut self.stat_files, &mut self.next_files);
        // The two lists take turns; the one the next sample fills is grown
        // now, so that sample need not grow it while the count is steady.
        self.next.reserve(self.processes.len());
        self.next_files.reserve(self.stat_files.len());
        Ok(&self.processes)
    }

    /// Whether the kernel's delay accounting was on when it was last read
    /// (when the reader was made, and on each
    /// [`refresh`](Reads::refresh)): without it no process's
    /// [`io`](super::ProcessLoad::io) is known.
    #[must_use]
    pub fn delay_accounting(&self) -> bool {
        self.files.delay_accounting
    }

    /// The processes the last sample read, in order of pid.
    #[must_use]
    pub fn processes(&self) -> &[Box<Process>] {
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

/// A process seen on an earlier sample is gone: its kept `stat` is closed,
/// it is listed as ended (when it had been read), and kept to stand for a
/// new one.
#[expect(
    clippy::vec_box,
    reason = "the spares hold boxed processes, as the lists do (see `ProcessReader`)"
)]
fn retire(
    (process, mut stat_file): (Box<Process>, Option<File>),
    kept: &mut KeptFiles,
    ended: &mut Vec<Ended>,
    spare: &mut Vec<Box<Process>>,
) {
    kept.close(&mut stat_file);
    if process.read {
        ended.push(process.id());
    }
    if spare.len() < SPARE_PROCESSES {
        spare.push(process);
    }
}

/// A process to read `pid` into: a kept one when there is one.
#[expect(
    clippy::vec_box,
    reason = "the spares hold boxed processes, as the lists do (see `ProcessReader`)"
)]
fn fresh(spare: &mut Vec<Box<Process>>, pid: u32) -> Box<Process> {
    match spare.pop() {
        Some(mut process) => {
            process.reset(pid);
            process
        }
        None => Box::new(Process::new(pid)),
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

#[cfg(test)]
#[path = "ended_tests.rs"]
mod ended_tests;

#[cfg(test)]
#[path = "cmdline_tests.rs"]
mod cmdline_tests;
