//! Each process's `stat` kept open from one sample to the next.
//!
//! Reading every process's `stat` each second, opening and closing the
//! file was more than a third of the cost: the kernel walks the path
//! `/proc/<pid>/stat` on each open. Kept open, the file is read again from
//! its start, and the kernel writes it anew for each read from there.
//!
//! A kept file belongs to the task it was opened for, not to its pid.
//! Once that task has ended, reading the file fails (`ESRCH`), even after
//! a new process has taken the pid, so a kept file never shows another
//! process's figures. A read that fails closes the kept file and opens
//! the path again, which finds the new process under the pid if there is
//! one; that one's file is then kept in its place.
//!
//! Each kept file holds a file descriptor. The soft limit on them is
//! raised once, when the first reader of the live system is made, to the
//! hard limit or [`LIMIT_CAP`], whichever is lower; files beyond what that
//! gained over [`RESERVED`] are not kept. Where it cannot be raised, or
//! descriptors run out, no more are kept, and each `stat` is opened, read
//! and closed on each sample as before. Those already kept stay open:
//! the [`RESERVED`] descriptors left for everything else make running out
//! a sign of something else holding them.
//!
//! The budget is a reader's: the app makes one reader of the live system.
//! A raised soft limit is also what any process started from this one
//! begins with.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::unix::fs::FileExt as _;
use std::path::Path;
use std::sync::OnceLock;

use rustix::io::Errno;
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

/// The soft limit on file descriptors is raised no higher than this: a
/// file kept for every process up to about fifteen thousand. Some
/// libraries still watch descriptors with `select`, which cannot see one
/// numbered past 1024; kept files are opened early and take the lowest
/// numbers free, so a limit far past that pushes everything opened later
/// further out.
pub(super) const LIMIT_CAP: u64 = 16_384;

/// The descriptors left for everything else in the process: the soft
/// limit most systems start a process with.
pub(super) const RESERVED: u64 = 1_024;

/// How many files may be kept, given the soft and hard limits found
/// (`None` for no limit): the soft limit to set, and the files to keep.
pub(super) fn budget_for(soft: Option<u64>, hard: Option<u64>) -> (u64, usize) {
    let soft = soft.unwrap_or(u64::MAX);
    let raised = soft.max(hard.unwrap_or(u64::MAX).min(LIMIT_CAP));
    let keep = raised.min(LIMIT_CAP).saturating_sub(RESERVED);
    (raised, usize::try_from(keep).unwrap_or(usize::MAX))
}

/// How many files a reader of the live system may keep, raising the soft
/// limit on file descriptors the first time it is asked: 0 when the limit
/// cannot be raised past [`RESERVED`].
pub(super) fn live_budget() -> usize {
    static BUDGET: OnceLock<usize> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let limit = getrlimit(Resource::Nofile);
        let (raised, keep) = budget_for(limit.current, limit.maximum);
        if limit.current.is_some_and(|soft| soft < raised) {
            let new = Rlimit {
                current: Some(raised),
                maximum: limit.maximum,
            };
            if setrlimit(Resource::Nofile, new).is_err() {
                return 0;
            }
        }
        keep
    })
}

/// The `stat` files kept open, and how many more may be.
#[derive(Debug)]
pub(super) struct KeptFiles {
    /// How many may be open at once.
    budget: usize,
    /// How many are open.
    open: usize,
    /// A file's bytes, read before they are taken as text.
    bytes: Vec<u8>,
    /// An error to give in place of opening a file, to test what running
    /// out of descriptors does.
    #[cfg(test)]
    refuse: Option<Errno>,
}

impl KeptFiles {
    /// Keeps at most `budget` files open.
    pub(super) fn new(budget: usize) -> Self {
        Self {
            budget,
            open: 0,
            bytes: Vec::new(),
            #[cfg(test)]
            refuse: None,
        }
    }

    /// How many files are kept open.
    #[cfg(test)]
    pub(super) fn open(&self) -> usize {
        self.open
    }

    /// Reads the file at `path` into `buf`, through `kept` when it holds
    /// the file open from before. A file opened here is kept in `kept`
    /// while the budget allows.
    ///
    /// # Errors
    ///
    /// The system's error when the file at `path` cannot be read, or what
    /// it holds is not text.
    pub(super) fn read(
        &mut self,
        kept: &mut Option<File>,
        path: &Path,
        buf: &mut String,
    ) -> io::Result<()> {
        buf.clear();
        if let Some(file) = kept.as_ref() {
            match read_from_start(file, &mut self.bytes) {
                Ok(len) => return text(&self.bytes[..len], buf),
                // Its task has ended: the pid may name another by now.
                Err(_) => self.close(kept),
            }
        }
        let file = self
            .open_file(path)
            .inspect_err(|error| self.note_open_error(error))?;
        let len = read_from_start(&file, &mut self.bytes)?;
        text(&self.bytes[..len], buf)?;
        if self.open < self.budget {
            *kept = Some(file);
            self.open += 1;
        }
        Ok(())
    }

    /// Opens the file at `path`.
    #[cfg_attr(
        not(test),
        expect(clippy::unused_self, reason = "tests have it refuse to open")
    )]
    fn open_file(&self, path: &Path) -> io::Result<File> {
        #[cfg(test)]
        if let Some(errno) = self.refuse {
            return Err(io::Error::from_raw_os_error(errno.raw_os_error()));
        }
        File::open(path)
    }

    /// Closes the file `kept` holds, if any.
    pub(super) fn close(&mut self, kept: &mut Option<File>) {
        if kept.take().is_some() {
            self.open -= 1;
        }
    }

    /// Out of file descriptors, for the process or the system: no more
    /// files are kept, so those kept hold no more than they do now.
    fn note_open_error(&mut self, error: &io::Error) {
        let errno = error.raw_os_error();
        if errno == Some(Errno::MFILE.raw_os_error()) || errno == Some(Errno::NFILE.raw_os_error())
        {
            self.budget = self.open;
        }
    }
}

/// Reads `file` from its start to its end into `bytes`, which keeps its
/// size between reads; gives how many bytes it holds.
fn read_from_start(file: &File, bytes: &mut Vec<u8>) -> io::Result<usize> {
    let mut len = 0;
    loop {
        if len == bytes.len() {
            bytes.resize((bytes.len() * 2).max(1_024), 0);
        }
        match file.read_at(&mut bytes[len..], len as u64) {
            Ok(0) => return Ok(len),
            Ok(read) => len += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Puts `bytes` into `buf` as text.
fn text(bytes: &[u8], buf: &mut String) -> io::Result<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
    buf.push_str(text);
    Ok(())
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;
