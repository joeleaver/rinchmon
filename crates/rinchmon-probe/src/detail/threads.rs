//! A process's threads, from `/proc/<pid>/task/<tid>/stat`: each one's
//! name, state and the CPU it used since the read before.

use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;
use std::time::Instant;

use super::text::{Span, Texts};
use crate::process::listing::Lister;
use crate::process::{ProcessState, parse_stat};
use crate::source::Source;

/// The most threads a [`Threads`] keeps: the busiest. A Java server can
/// run thousands.
pub const THREADS_KEPT: usize = 500;

/// One thread.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Thread {
    /// Its id.
    pub tid: u32,
    /// Its name (`comm`), in the [`Threads`]' text.
    pub name: Span,
    /// What it is doing.
    pub state: ProcessState,
    /// The CPU it used since the read before, in CPUs (1.0 is one CPU
    /// throughout); `None` on the first read of it.
    pub cpu: Option<f64>,
}

/// A process's threads, the busiest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Threads {
    /// The busiest threads, at most [`THREADS_KEPT`].
    pub threads: Vec<Thread>,
    /// How many threads it has, kept or not.
    pub count: usize,
    /// Their names.
    pub texts: Texts,
}

/// What reading threads needs, kept between reads: the CPU time each
/// thread had at the read before.
#[derive(Debug)]
pub(super) struct ThreadReader {
    lister: Lister,
    tids: Vec<u32>,
    path: PathBuf,
    name: String,
    buf: String,
    ticks_per_second: f64,
    /// Each thread's CPU ticks at the last read, by tid, and when.
    before: Vec<(u32, u64)>,
    now: Vec<(u32, u64)>,
    before_at: Option<(u32, Instant)>,
}

impl ThreadReader {
    pub(super) fn new(ticks_per_second: u64) -> Self {
        Self {
            lister: Lister::new(),
            tids: Vec::new(),
            path: PathBuf::new(),
            name: String::new(),
            buf: String::new(),
            #[expect(
                clippy::cast_precision_loss,
                reason = "the clock rate is a small number, 100 on every common system"
            )]
            ticks_per_second: ticks_per_second.max(1) as f64,
            before: Vec::new(),
            now: Vec::new(),
            before_at: None,
        }
    }

    /// Forgets the last read, so the next gives no CPU: a figure from a
    /// read long ago would be an average over all that time, shown as now.
    pub(super) fn forget(&mut self) {
        self.before_at = None;
    }

    /// Reads `pid`'s threads at `at` into `threads`, replacing what it
    /// held.
    ///
    /// # Errors
    ///
    /// The system's error when `task/` cannot be listed. A thread that
    /// ends between the listing and its read is left out.
    pub(super) fn read(
        &mut self,
        source: &Source,
        pid: u32,
        at: Instant,
        threads: &mut Threads,
    ) -> io::Result<()> {
        threads.threads.clear();
        threads.texts.clear();
        threads.count = 0;
        let task = source.proc_path(format!("{pid}/task"));
        self.lister.numbers(&task, &mut self.tids)?;
        self.tids.sort_unstable();
        // The ticks of the read before count only for the same process.
        let elapsed = match self.before_at {
            Some((before_pid, before)) if before_pid == pid => {
                Some(at.saturating_duration_since(before).as_secs_f64())
            }
            _ => None,
        }
        .filter(|&elapsed| elapsed > 0.0);
        self.now.clear();
        for &tid in &self.tids {
            self.name.clear();
            // Writing into a `String` cannot fail.
            let _written = write!(self.name, "{tid}/stat");
            self.path.clone_from(&task);
            self.path.push(&self.name);
            if Source::read_raw(&self.path, &mut self.buf).is_err() {
                continue;
            }
            let Ok((stat, comm)) = parse_stat(&self.buf) else {
                continue;
            };
            let ticks = stat.cpu_ticks();
            self.now.push((tid, ticks));
            let cpu = elapsed.and_then(|elapsed| {
                let at = self
                    .before
                    .binary_search_by_key(&tid, |&(tid, _)| tid)
                    .ok()?;
                let used = ticks.saturating_sub(self.before[at].1);
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "ticks between two reads are far below 2^52"
                )]
                let used = used as f64;
                Some(used / self.ticks_per_second / elapsed)
            });
            threads.threads.push(Thread {
                tid,
                name: threads.texts.push(comm),
                state: stat.state,
                cpu,
            });
        }
        // A thread that ended since the listing is not counted.
        threads.count = threads.threads.len();
        std::mem::swap(&mut self.before, &mut self.now);
        self.before_at = Some((pid, at));
        threads.threads.sort_by(|a, b| {
            let busy = |thread: &Thread| thread.cpu.unwrap_or(0.0);
            busy(b).total_cmp(&busy(a)).then_with(|| a.tid.cmp(&b.tid))
        });
        threads.threads.truncate(THREADS_KEPT);
        Ok(())
    }
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
