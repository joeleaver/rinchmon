//! Reading one process's files, into buffers kept between processes and
//! samples.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::Path;
use std::time::Instant;

use super::io::parse_io;
use super::kept::KeptFiles;
use super::listing::Lister;
use super::parse::{
    Status, parse_cgroup, parse_schedstat, parse_smaps_rollup, parse_stat, parse_status,
};
use super::project::{RepoRoot, find_repo, project_of};
use super::reader::{Ended, Reads};
use super::run_delay::RunDelays;
use super::{CMDLINE_KEPT, Cut, Process};
use crate::error::Unavailable;
use crate::source::Source;

/// What reading one process's files needs: the buffers, kept between
/// processes and samples.
#[derive(Debug)]
pub(super) struct Files {
    /// `proc/` under the source's root, as text, to build paths from.
    pub(super) proc_root: String,
    /// The path being read.
    pub(super) path: String,
    /// The file being read.
    pub(super) buf: String,
    /// The command line being read, which need not be UTF-8.
    pub(super) bytes: Vec<u8>,
    pub(super) lister: Lister,
    pub(super) tids: Vec<u32>,
    /// The threads' run delays being read, kept between reads.
    pub(super) run_delays: RunDelays,
    pub(super) ticks_per_second: u64,
    /// The size of a memory page, in bytes, which `stat` counts in.
    pub(super) page_size: u64,
    /// Whether the kernel's delay accounting is on, read with the waits.
    pub(super) delay_accounting: bool,
    /// Whether a sample has listed the processes before: a process found
    /// after that started while the reader was sampling.
    pub(super) sampled: bool,
    /// The processes' `stat` files kept open between samples.
    pub(super) kept: KeptFiles,
    /// A process the tests end just after its `stat` is read, as one can
    /// end between two of its reads.
    #[cfg(test)]
    pub(super) end_after_stat: Option<u32>,
}

/// The process ended before it could be read: before its `stat` was read,
/// or after it and before its other files were. It holds the process its
/// pid stood for before, when the `stat` that was read showed that one had
/// been replaced.
pub(super) struct Gone(pub(super) Option<Ended>);

impl Files {
    /// Reads `process`'s files. A process seen before whose `stat` now
    /// shows another start time has been replaced by a new one with the
    /// same pid: it is read as new, and the one it replaced is returned.
    pub(super) fn read(
        &mut self,
        process: &mut Process,
        stat_file: &mut Option<File>,
        at: Instant,
        reads: &Reads<'_>,
        source: &Source,
    ) -> Result<Option<Ended>, Gone> {
        let pid = process.pid;
        self.set_path(pid, "stat");
        self.kept
            .read(stat_file, Path::new(&self.path), &mut self.buf)
            .map_err(|_| Gone(None))?;
        // A malformed `stat` is not what the kernel writes; the process is
        // left out rather than shown with nothing known of it.
        let (stat, comm) = parse_stat(&self.buf).map_err(|_| Gone(None))?;
        #[cfg(test)]
        if self.end_after_stat == Some(pid) {
            std::fs::remove_dir_all(format!("{}/{pid}", self.proc_root))
                .expect("the test's process ended");
        }
        let mut replaced = None;
        if process.read && stat.start_ticks != process.stat.start_ticks {
            replaced = Some(process.id());
            process.reset(pid);
        }
        let is_new = !process.read;
        process.new = is_new;
        process.read = true;
        if is_new {
            process.appeared = self.sampled.then_some(at);
        }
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

        // The processes asked for were chosen from the sample before, so
        // one this sample found new under an asked pid stands for another
        // and waits its turn ([`MemoryPlan::wait`](super::MemoryPlan::wait)).
        let found_now = is_new && process.appeared.is_some();
        let memory_due = reads.memory.is_some_and(|part| part.holds(pid))
            || (!found_now && reads.memory_of.binary_search(&pid).is_ok());
        if stat.kernel_thread {
            // A kernel thread's `status` names no memory and user 0; it has
            // no command line or folder of its own, and it stays in the
            // cgroup it started in. Only its `stat` is read.
            process.status = Ok(Status::default());
        } else {
            // A new program (a new name, or a new process under the pid) is
            // read whole; its user, cgroup and memory parts are also read
            // with its proportional memory, at that read's slower pace. A
            // process whose proportional memory has not been read yet, or
            // cannot be (another user's), takes its swap from `status`
            // alone, so it is read again on each refresh too: otherwise its
            // swap would stand until that read, or a failed read's retry.
            let exec = is_new || renamed;
            let measured = process
                .memory
                .as_ref()
                .is_some_and(|(_, detail)| detail.is_ok());
            if exec || memory_due || (reads.refresh && !measured) {
                self.set_path(pid, "status");
                process.status = self.read_text().and_then(|()| {
                    parse_status(&self.buf).map_err(|error| Unavailable::from(&error))
                });
                self.read_cgroup(process);
                // A process that ended after its `stat` was read has no
                // `status` or `cgroup` left to read. Kept, it would be in no
                // unit this sample, and be grouped under its parent: under
                // pid 1, an app of its own for one sample. It is left out,
                // as one that ended before its `stat` was read. One still
                // running whose files cannot be read is kept, as before.
                if (process.status.is_err() || process.cgroup_read.is_err())
                    && !self.still_running(process, stat_file)
                {
                    // One found this sample was never shown: it is not
                    // listed as ended. The one it replaced is.
                    if is_new {
                        process.read = false;
                    }
                    return Err(Gone(replaced));
                }
            }
            if exec {
                self.read_cmdline(process);
            }
            if is_new || reads.refresh {
                self.read_cwd(process, source);
            }
        }
        if memory_due {
            self.read_memory(process, at);
        }
        if reads.io {
            self.read_io(process);
        }
        if reads.waiting_of.binary_search(&pid).is_ok() {
            if reads.waiting.holds(pid) || process.load.waiting.is_none() {
                match self.read_waits(process) {
                    Ok(io_ticks) => process.load.advance_waits(
                        &mut process.counters,
                        &self.run_delays,
                        io_ticks,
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
        process.minutes.sample(
            at,
            process.ram().saturating_add(process.swap()),
            process.proportional(),
        );
        Ok(replaced)
    }

    /// Whether `process` is still the one running under its pid: its
    /// `stat` reads again, with the start time read before.
    fn still_running(&mut self, process: &Process, stat_file: &mut Option<File>) -> bool {
        self.set_path(process.pid, "stat");
        self.kept
            .read(stat_file, Path::new(&self.path), &mut self.buf)
            .is_ok()
            && parse_stat(&self.buf)
                .is_ok_and(|(stat, _)| stat.start_ticks == process.stat.start_ticks)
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
    pub(super) fn read_delay_accounting(&mut self) {
        self.path.clear();
        let _ = write!(self.path, "{}/sys/kernel/task_delayacct", self.proc_root);
        self.delay_accounting = self.read_text().is_ok() && self.buf.trim() == "1";
    }

    /// Reads the command line's first [`CMDLINE_KEPT`] bytes, into a
    /// buffer fitted to them ([`fit`]). No more than that and two bytes is
    /// read: one past what is kept, and the NUL that ends the last
    /// argument, tell whether there was more.
    fn read_cmdline(&mut self, process: &mut Process) {
        const LIMIT: u64 = CMDLINE_KEPT as u64 + 2;
        self.set_path(process.pid, "cmdline");
        self.bytes.clear();
        let read = File::open(Path::new(&self.path))
            .and_then(|file| file.take(LIMIT).read_to_end(&mut self.bytes));
        process.cmdline_read = read.map(drop).map_err(|error| Unavailable::from(&error));
        process.cmdline.clear();
        process.cmdline_cut = Cut::Whole;
        if process.cmdline_read.is_ok() {
            let args = self.bytes.strip_suffix(b"\0").unwrap_or(&self.bytes);
            let text = String::from_utf8_lossy(args);
            let end = text.floor_char_boundary(CMDLINE_KEPT);
            process.cmdline_cut = match text.get(end..) {
                Some("") | None => Cut::Whole,
                Some(rest) if rest.starts_with(['\0', ' ']) => Cut::BeforeSeparator,
                Some(_) => Cut::InWord,
            };
            fit(&mut process.cmdline, end);
            process.cmdline.push_str(&text[..end]);
        }
    }

    /// Reads the storage I/O counters. A kernel thread has them too: the
    /// kernel accounts every task's I/O (`Documentation/filesystems/proc.rst`,
    /// "/proc/<pid>/io") and lets them be read as another process's are
    /// (`fs/proc/base.c`, `do_io_accounting`): by root or a reader allowed
    /// to trace it (`CAP_SYS_PTRACE`), and by nobody else.
    fn read_io(&mut self, process: &mut Process) {
        self.set_path(process.pid, "io");
        process.io = self
            .read_text()
            .and_then(|()| parse_io(&self.buf).map_err(|error| Unavailable::from(&error)));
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
        let changed = process.cwd_read.is_err() || !process.cwd_is(target);
        process.cwd_read = Ok(());
        if changed {
            process.cwd.clear();
            process.cwd_not_utf8.clear();
            if let Ok(text) = std::str::from_utf8(target) {
                process.cwd.push_str(text);
            } else {
                process.cwd_not_utf8.extend_from_slice(target);
                process.cwd.push_str(&String::from_utf8_lossy(target));
            }
            process.project =
                find_repo(source, process.pid, target).and_then(|(root, git_file)| {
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
        process.resident_when_read = process.resident;
    }

    /// Reads the run delay of every thread of `process` into
    /// [`run_delays`](Self::run_delays), and gives their I/O ticks, summed,
    /// when delay accounting is on. A process with one thread has it read
    /// from its own files, which count its main thread alone, under its
    /// pid, which is its main thread's id; one with more has each thread
    /// read.
    fn read_waits(&mut self, process: &Process) -> Result<Option<u64>, Unavailable> {
        let pid = process.pid;
        self.run_delays.clear();
        if process.stat.threads <= 1 {
            self.set_path(pid, "schedstat");
            self.read_text()?;
            let sched = parse_schedstat(&self.buf).map_err(|e| Unavailable::from(&e))?;
            self.run_delays.push(pid, sched.wait_ns);
            return Ok(self.delay_accounting.then_some(process.stat.blkio_ticks));
        }
        self.set_path(pid, "task");
        let mut tids = std::mem::take(&mut self.tids);
        let listed = self.lister.numbers(Path::new(&self.path), &mut tids);
        let io_ticks = listed
            .map_err(|error| Unavailable::from(&error))
            .and_then(|()| self.read_threads(pid, &tids));
        self.tids = tids;
        self.run_delays.sort();
        io_ticks
    }

    /// Reads the run delays of the threads `tids` of process `pid`, and
    /// gives their I/O ticks, summed, when delay accounting is on. A thread
    /// that has ended since the listing, or cannot be read, is left out;
    /// when no thread's can be read, the waits are unavailable.
    fn read_threads(&mut self, pid: u32, tids: &[u32]) -> Result<Option<u64>, Unavailable> {
        let mut io_ticks = self.delay_accounting.then_some(0);
        for &tid in tids {
            self.set_thread_path(pid, tid, "schedstat");
            if self.read_text().is_ok()
                && let Ok(sched) = parse_schedstat(&self.buf)
            {
                self.run_delays.push(tid, sched.wait_ns);
            }
            if let Some(io_ticks) = &mut io_ticks {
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
        if self.run_delays.threads().is_empty() {
            Err(Unavailable::Unreadable(ErrorKind::NotFound))
        } else {
            Ok(io_ticks)
        }
    }
}

/// The least room [`fit`] leaves a buffer: below it, shrinking saves less
/// than the allocator's own overhead.
const LEAST_ROOM: usize = 64;

/// Makes the empty `buffer` ready to take `len` bytes: grown to exactly
/// that when it is smaller, and shrunk to it when it is more than twice as
/// large (and past [`LEAST_ROOM`]), so a buffer reused by process after
/// process follows what it holds rather than the longest it ever held.
/// Either costs one allocation, when a process appears or runs another
/// program; a buffer that fits is left alone.
pub(super) fn fit(buffer: &mut String, len: usize) {
    if buffer.capacity() < len {
        buffer.reserve_exact(len);
    } else if buffer.capacity() > len.saturating_mul(2).max(LEAST_ROOM) {
        buffer.shrink_to(len);
    }
}
