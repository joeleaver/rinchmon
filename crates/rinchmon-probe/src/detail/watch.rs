//! Reading the open process's detail on a thread of its own, while it is
//! open.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{Detail, DetailReader, Section};
use crate::source::Source;

/// How many times a read's own duration the [`Watcher`] waits after it, at
/// least: reads take at most a fiftieth (2 %) of one CPU, however large
/// the process. `smaps` and `smaps_rollup` of a process with ten thousand
/// mappings take about 100 ms each, so its memory is read every ten
/// seconds rather than every one.
pub const PACE: u32 = 50;

/// When the read after one that started at `start` and took `took` is
/// due: an `interval` after it, or [`PACE`] times what it took, whichever
/// is later.
#[must_use]
pub fn next_due(start: Instant, took: Duration, interval: Duration) -> Instant {
    start + interval.max(took.saturating_mul(PACE))
}

/// Reads one process's detail on a thread of its own, handing each read to
/// a callback, until it is dropped.
///
/// It reads the process and section [`watch`](Self::watch) names: at once
/// when they change, then as [`next_due`] says. With no process named, it
/// waits.
#[derive(Debug)]
pub struct Watcher {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// What the thread is asked to do, and the signal that wakes it.
#[derive(Debug, Default)]
struct Shared {
    asked: Mutex<Asked>,
    woken: Condvar,
}

#[derive(Debug, Default)]
struct Asked {
    stopped: bool,
    process: Option<(u32, u64)>,
    section: Section,
    /// Whether the process or section changed since the thread last took
    /// them.
    changed: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        // Nothing panics while holding the lock, so it is never poisoned;
        // were it, what it guards would still be sound.
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Watcher {
    /// Starts a thread reading `source`'s processes at most every
    /// `interval`, calling `on_read` on it with each read. It reads nothing
    /// until [`watch`](Self::watch) names a process.
    ///
    /// # Errors
    ///
    /// The system's error when the thread cannot be started.
    pub fn start(
        source: &Source,
        interval: Duration,
        on_read: impl FnMut(&Detail) + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let reader = DetailReader::new(source);
        let thread = std::thread::Builder::new()
            .name("rinchmon-detail".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                move || run(reader, interval, on_read, &shared)
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Reads `process` (its pid and start time) and what `section` shows
    /// from now on, at once if either changed; with `None`, nothing.
    pub fn watch(&self, process: Option<(u32, u64)>, section: Section) {
        let mut asked = self.shared.lock();
        if asked.process != process || asked.section != section {
            asked.process = process;
            asked.section = section;
            asked.changed = true;
            self.shared.woken.notify_all();
        }
    }
}

impl Drop for Watcher {
    /// Stops the thread and waits for it: at most until the read under
    /// way, if any, has been handed on.
    fn drop(&mut self) {
        self.shared.lock().stopped = true;
        self.shared.woken.notify_all();
        if let Some(thread) = self.thread.take() {
            // A panic of the callback has been reported on its thread
            // already; raising it again here, in a drop, could abort.
            let _ended = thread.join();
        }
    }
}

/// The thread: reads what is asked, when it is due, until told to stop.
fn run(
    mut reader: DetailReader,
    interval: Duration,
    mut on_read: impl FnMut(&Detail),
    shared: &Shared,
) {
    let mut detail = Detail::default();
    let mut due: Option<Instant> = None;
    loop {
        let (process, section) = {
            let mut asked = shared.lock();
            loop {
                if asked.stopped {
                    return;
                }
                if asked.changed {
                    asked.changed = false;
                    break;
                }
                let now = Instant::now();
                match due {
                    Some(due) if asked.process.is_some() && due > now => {
                        asked = shared
                            .woken
                            .wait_timeout(asked, due - now)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0;
                    }
                    _ if asked.process.is_none() => {
                        asked = shared
                            .woken
                            .wait(asked)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                    _ => break,
                }
            }
            (asked.process, asked.section)
        };
        let Some(process) = process else {
            continue;
        };
        let start = Instant::now();
        reader.read(process, section, &mut detail, start);
        let took = start.elapsed();
        on_read(&detail);
        due = Some(next_due(start, took, interval));
    }
}
