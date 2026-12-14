//! Acting on a process: sending it a signal, or changing its priority,
//! with rinchmon's own rights and nothing more.
//!
//! What may be done is decided first, from the kernel's rules
//! ([`may_send`], [`priority`]) applied to rinchmon's [`Credentials`] and
//! the process's [`Target`], so what cannot work is not offered. What is
//! done goes to the process the person chose, never to a later one that
//! reuses its pid:
//!
//! - **A signal** goes through a pidfd (`pidfd_open(2)`,
//!   `pidfd_send_signal(2)`). The pidfd is opened first, then the pid's
//!   start time is read and compared with the chosen process's. The
//!   pidfd stands for the process that had the pid when it was opened;
//!   if the start time matches, that process still had it at the read,
//!   unless it ended in between and a new one took its pid within the
//!   same clock tick, and then the signal finds the pidfd's process ended
//!   (`ESRCH`) and nothing else is touched.
//! - **A priority** has no pidfd form: `setpriority(2)` takes a thread's
//!   id, and Linux keeps a nice value per thread (a new thread takes its
//!   creator's). A process's priority is its main thread's; a change
//!   moves every thread in the direction chosen and no further: lowering
//!   to a value leaves a thread already at it or below alone, and raising
//!   likewise. So a lowering never raises a thread, which the kernel
//!   allows only within `RLIMIT_NICE` ([`priority`] decides from the main
//!   thread), and a program's own choice of a lower priority for its
//!   background threads is kept. Giving it the value it already has
//!   moves no thread. The threads are listed from the process's own
//!   `task/` after the identity check above. Afterwards the pidfd is
//!   polled: if the process ended during the change, that is reported. What remains is a window of
//!   microseconds between listing a thread and changing it, in which
//!   that thread could end and its id be taken by a thread of another
//!   process of the same user, which would then be changed too; and a
//!   thread made during the change keeps its creator's earlier value if
//!   its creator had not been changed yet.
//!
//! A process tree is ended in four steps, so that none of it escapes by
//! forking or by being respawned: it is planned ([`Actor::plan_tree`],
//! fixed when the person confirms it), then stopped, ended and continued
//! ([`Actor::end_tree`]); the `sweep` module tells how, and what can still
//! slip through.

mod credentials;
mod family;
mod signal;
mod standing;
mod sweep;
mod tree;

use std::fmt;
use std::io;
use std::os::fd::OwnedFd;

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags};

pub use credentials::{
    Credentials, Uids, is_initial_user_namespace, parse_caught_signals,
    parse_effective_capabilities, parse_threads, parse_uids,
};
pub use signal::{Effect, Sig};
pub use standing::{NICE_MAX, NICE_MIN, Priority, Refusal, Target, may_send, priority};
pub use sweep::{STOP_WAIT, TreeOutcome};
pub use tree::{Assessment, Ending, Scope, Skip, TreePlan};

use crate::detail::{Bound, Limits};
use crate::error::{ParseError, Unavailable};
use crate::process::listing::Lister;
use crate::process::parse_stat;
use crate::source::Source;

/// The line of `/proc/<pid>/limits` that holds `RLIMIT_NICE`.
const NICE_LIMIT: &str = "Max nice priority";

/// Why an action did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActError {
    /// The source is not this system's `/proc`: its pids are not
    /// processes here.
    NotLive,
    /// The process has ended, or its pid now stands for another.
    Ended,
    /// The kernel refused (`EPERM`, `EACCES`, its `errno`): a security
    /// module, or a change of rights since the action was offered.
    NotPermitted(i32),
    /// Some threads took the new priority and others did not.
    Partial {
        /// How many took it.
        done: usize,
        /// How many there were, less any that ended meanwhile.
        of: usize,
        /// Why the others did not.
        errno: i32,
    },
    /// The system call failed for another reason: its `errno`.
    Failed(i32),
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLive => f.write_str("it is not a process of this system"),
            Self::Ended => f.write_str("it has ended"),
            Self::NotPermitted(errno) => write!(
                f,
                "the system did not permit it ({})",
                io::Error::from_raw_os_error(*errno)
            ),
            Self::Partial { done, of, errno } => write!(
                f,
                "only {done} of its {of} threads changed: {}",
                io::Error::from_raw_os_error(*errno)
            ),
            Self::Failed(errno) => io::Error::from_raw_os_error(*errno).fmt(f),
        }
    }
}

impl std::error::Error for ActError {}

impl From<Errno> for ActError {
    fn from(errno: Errno) -> Self {
        match errno {
            Errno::SRCH => Self::Ended,
            Errno::PERM | Errno::ACCESS => Self::NotPermitted(errno.raw_os_error()),
            other => Self::Failed(other.raw_os_error()),
        }
    }
}

/// Reads what the rules need, and acts, through buffers it keeps.
#[derive(Debug)]
pub struct Actor {
    source: Source,
    buf: String,
    uid_map: String,
    limits: Limits,
    lister: Lister,
    tids: Vec<u32>,
    /// Every pid in `/proc`, as a tree's listing reads them.
    pids: Vec<u32>,
    /// Every process, as a tree's last listing saw it.
    seen: Vec<family::Seen>,
}

impl Actor {
    /// An actor on `source`'s processes. It acts only when `source` is
    /// this system's `/proc`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            source: source.clone(),
            buf: String::new(),
            uid_map: String::new(),
            limits: Limits::default(),
            lister: Lister::new(),
            tids: Vec::new(),
            pids: Vec::new(),
            seen: Vec::new(),
        }
    }

    /// rinchmon's own credentials, from `/proc/self`.
    ///
    /// # Errors
    ///
    /// Why they could not be read.
    pub fn credentials(&mut self) -> Result<Credentials, Unavailable> {
        self.read("self/stat")?;
        let (stat, _) = parse_stat(&self.buf).map_err(|error| Unavailable::from(&error))?;
        // The first field of `stat` is the pid, which `parse_stat` leaves.
        let pid = self
            .buf
            .split_once(' ')
            .and_then(|(pid, _)| pid.parse().ok())
            .ok_or_else(|| Unavailable::from(&ParseError::new(1, "no pid")))?;
        let path = self.source.proc_path("self/uid_map");
        Source::read_raw(&path, &mut self.uid_map).map_err(|error| Unavailable::from(&error))?;
        self.read("self/status")?;
        Credentials::parse(&self.buf, (pid, stat.session), &self.uid_map)
            .map_err(|error| Unavailable::from(&error))
    }

    /// `process` (its pid and start time) as the rules see it; `None` when
    /// it has ended or its pid stands for another.
    ///
    /// # Errors
    ///
    /// Why it could not be read, when not because it has gone.
    pub fn target(&mut self, process: (u32, u64)) -> Result<Option<Target>, Unavailable> {
        let (pid, start) = process;
        if !self.read_process(pid, "stat")? {
            return Ok(None);
        }
        let (fields, _) = parse_stat(&self.buf).map_err(|error| Unavailable::from(&error))?;
        if fields.start_ticks != start {
            return Ok(None);
        }
        if !self.read_process(pid, "status")? {
            return Ok(None);
        }
        let unavailable = |error: ParseError| Unavailable::from(&error);
        let uids = parse_uids(&self.buf).map_err(unavailable)?;
        let threads = parse_threads(&self.buf).map_err(unavailable)?;
        let caught = parse_caught_signals(&self.buf).map_err(unavailable)?;
        if !self.read_process(pid, "limits")? {
            return Ok(None);
        }
        self.limits
            .parse(&self.buf)
            .map_err(|error| Unavailable::from(&error))?;
        let nice_limit = self
            .limits
            .limits
            .iter()
            .find(|limit| self.limits.texts.get(limit.name) == NICE_LIMIT)
            .map_or(Bound::Value(0), |limit| limit.soft);
        Ok(Some(Target {
            pid,
            state: fields.state,
            kernel_thread: fields.kernel_thread,
            session: fields.session,
            threads,
            caught,
            uids,
            nice: fields.nice,
            nice_limit,
        }))
    }

    /// Sends `sig` to `process` (its pid and start time).
    ///
    /// # Errors
    ///
    /// Why it was not sent.
    pub fn send(&mut self, process: (u32, u64), sig: Sig) -> Result<(), ActError> {
        let pidfd = self.open(process)?;
        rustix::process::pidfd_send_signal(&pidfd, sig.raw())?;
        Ok(())
    }

    /// Gives `process` (its pid and start time) the nice value `nice`:
    /// its main thread takes it, and each other thread moves to it when
    /// that is the same direction as the main thread's change (see the
    /// module's documentation).
    ///
    /// # Errors
    ///
    /// Why it, or some of its threads, did not take it.
    pub fn renice(&mut self, process: (u32, u64), nice: i8) -> Result<(), ActError> {
        let pidfd = self.open(process)?;
        let tasks = self.source.proc_path(format!("{}/task", process.0));
        if let Err(error) = self.lister.numbers(&tasks, &mut self.tids) {
            return Err(match error.kind() {
                io::ErrorKind::NotFound => ActError::Ended,
                _ => error
                    .raw_os_error()
                    .map_or(ActError::Ended, ActError::Failed),
            });
        }
        let nice = i32::from(nice);
        let main = to_pid(process.0).ok_or(ActError::Ended)?;
        let from = rustix::process::getpriority_process(Some(main))?;
        let (mut done, mut failed, mut first) = (0, 0, None);
        for &tid in &self.tids {
            let Some(tid) = to_pid(tid) else { continue };
            let moved = if tid == main {
                Ok(true)
            } else {
                rustix::process::getpriority_process(Some(tid)).map(|now| moves(from, now, nice))
            };
            let changed = match moved {
                Ok(true) => rustix::process::setpriority_process(Some(tid), nice),
                // Already as far as asked, or further.
                Ok(false) => Ok(()),
                Err(errno) => Err(errno),
            };
            match changed {
                Ok(()) => done += 1,
                // The thread ended since it was listed.
                Err(Errno::SRCH) => {}
                Err(errno) => {
                    failed += 1;
                    first.get_or_insert(errno);
                }
            }
        }
        if ended(&pidfd)? {
            return Err(ActError::Ended);
        }
        match first {
            None if done > 0 => Ok(()),
            None => Err(ActError::Ended),
            Some(errno) if done == 0 => Err(errno.into()),
            Some(errno) => Err(ActError::Partial {
                done,
                of: done + failed,
                errno: errno.raw_os_error(),
            }),
        }
    }

    /// A pidfd for `process`, opened while its pid still stands for it.
    fn open(&mut self, (pid, start): (u32, u64)) -> Result<OwnedFd, ActError> {
        if !self.source.is_live() {
            return Err(ActError::NotLive);
        }
        let raw = to_pid(pid).ok_or(ActError::Ended)?;
        let pidfd = rustix::process::pidfd_open(raw, PidfdFlags::empty())?;
        // Read after the pidfd is opened: see the module's documentation.
        let path = self.source.proc_path(format!("{pid}/stat"));
        Source::read_raw(&path, &mut self.buf).map_err(|_| ActError::Ended)?;
        let (fields, _) = parse_stat(&self.buf).map_err(|_| ActError::Ended)?;
        // Its state is not asked: a main thread that ended shows the
        // process as a zombie while its other threads still run. The
        // pidfd says whether all have ended.
        if fields.start_ticks != start || ended(&pidfd)? {
            return Err(ActError::Ended);
        }
        Ok(pidfd)
    }

    /// Reads `relative` under `/proc` into the buffer.
    fn read(&mut self, relative: &str) -> Result<(), Unavailable> {
        let path = self.source.proc_path(relative);
        Source::read_raw(&path, &mut self.buf).map_err(|error| Unavailable::from(&error))
    }

    /// Reads file `name` of process `pid` into the buffer; `false` when
    /// the process has gone (`ENOENT`, or `ESRCH` from a file whose
    /// process ended while it was read).
    fn read_process(&mut self, pid: u32, name: &str) -> Result<bool, Unavailable> {
        let path = self.source.proc_path(format!("{pid}/{name}"));
        match Source::read_raw(&path, &mut self.buf) {
            Ok(()) => Ok(true),
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(Errno::SRCH.raw_os_error()) =>
            {
                Ok(false)
            }
            Err(error) => Err(Unavailable::from(&error)),
        }
    }
}

/// Whether a thread at nice value `now` is moved to `to` when its
/// process's main thread goes from `from` to `to`: only toward `to`, in
/// the main thread's direction, and not if it is already there or beyond.
fn moves(from: i32, now: i32, to: i32) -> bool {
    match to.cmp(&from) {
        std::cmp::Ordering::Greater => now < to,
        std::cmp::Ordering::Less => now > to,
        std::cmp::Ordering::Equal => false,
    }
}

/// `pid` as the system calls take it; `None` for 0 or one past `i32`.
fn to_pid(pid: u32) -> Option<Pid> {
    i32::try_from(pid).ok().and_then(Pid::from_raw)
}

/// Whether the process `pidfd` stands for has ended: its pidfd is
/// readable then (`pidfd_open(2)`).
fn ended(pidfd: &OwnedFd) -> Result<bool, ActError> {
    let mut fds = [PollFd::new(pidfd, PollFlags::IN)];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    rustix::event::poll(&mut fds, Some(&now))?;
    Ok(fds[0].revents().contains(PollFlags::IN))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
