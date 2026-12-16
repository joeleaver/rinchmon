//! Sampling every collector on a thread of its own, on a steady schedule.
//!
//! A [`Sampler`] runs [`Collectors::take`] once every
//! [`interval`](Config::interval), reads the hwmon sensors and thermal
//! zones, which are slow, only every
//! [`sensors_interval`](Config::sensors_interval), and hands each
//! [`Sample`] to a callback. It uses a plain `std` thread, no async runtime,
//! and stops when it is dropped.

mod collect;
mod previous;
mod processes;
mod sample;

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use collect::Collectors;
pub use processes::{Demand, ProcessPlan, Processes, SharedDemand};
pub use sample::{Cpu, Generations, Paging, Sample, WithRates};

use crate::source::Source;

/// How often a [`Sampler`] samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// The time between samples: one second by default.
    pub interval: Duration,
    /// The time between reads of the hwmon sensors and thermal zones: five
    /// seconds by default. A full read blocks for tens of milliseconds (each NVM
    /// Express temperature is a command to the drive, each memory module's
    /// a read over the system management bus), so they are read less often
    /// than the rest. They are read on the first sample, then on the first
    /// sample due at least this long after the last read.
    pub sensors_interval: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(1),
            sensors_interval: Duration::from_secs(5),
        }
    }
}

/// Samples every collector on a thread of its own, handing each [`Sample`]
/// to a callback, until it is dropped.
///
/// The first sample is taken at once, and the next ones every
/// [`Config::interval`] after it. A sample that comes due while the one
/// before is still being taken or handled (the machine was suspended, or
/// the callback was slow) is skipped, not taken late in a burst.
#[derive(Debug)]
pub struct Sampler {
    stop: Arc<Stop>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    /// Starts sampling `source` as `config` says, calling `on_sample` on the
    /// sampler's thread with each sample.
    ///
    /// The callback runs between samples, so the time it takes delays the
    /// next one: it should copy out what it needs and hand it on, not do
    /// slow work itself.
    ///
    /// # Errors
    ///
    /// The system's error when the thread cannot be started.
    pub fn start(
        source: &Source,
        config: Config,
        on_sample: impl FnMut(&Sample<'_>) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with(Collectors::new(source), config, on_sample)
    }

    /// Starts sampling with `collectors`, made by the caller (to read
    /// processes too, say), as [`start`](Self::start) does.
    ///
    /// # Errors
    ///
    /// The system's error when the thread cannot be started.
    pub fn start_with(
        collectors: Collectors,
        config: Config,
        on_sample: impl FnMut(&Sample<'_>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(Stop::default());
        let thread = std::thread::Builder::new()
            .name("rinchmon-sampler".to_owned())
            .spawn({
                let stop = Arc::clone(&stop);
                move || run(collectors, config, on_sample, &stop)
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    /// Stops sampling and waits for the thread to end: at most until the
    /// sample being taken, if any, has been handed to the callback.
    ///
    /// Dropping the sampler does the same; this also says how the thread
    /// ended.
    ///
    /// # Errors
    ///
    /// The panic's payload, when the callback panicked and so ended the
    /// sampling early.
    pub fn stop(mut self) -> std::thread::Result<()> {
        self.stop_and_join()
    }

    fn stop_and_join(&mut self) -> std::thread::Result<()> {
        self.stop.stop();
        self.thread.take().map_or(Ok(()), JoinHandle::join)
    }
}

impl Drop for Sampler {
    /// Stops sampling and waits for the thread to end. A panic of the
    /// callback is not raised again here; [`Sampler::stop`] returns it.
    fn drop(&mut self) {
        // A panic of the callback has already been reported by the panic
        // hook on its thread; raising it again here, in a drop, could abort.
        let _ended = self.stop_and_join();
    }
}

/// The signal that tells the sampler's thread to stop, which wakes it from
/// its wait between samples at once.
#[derive(Debug, Default)]
struct Stop {
    stopped: Mutex<bool>,
    woken: Condvar,
}

impl Stop {
    /// Tells the thread to stop.
    fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.woken.notify_all();
    }

    /// Waits until `deadline`; `true` when told to stop first (or before).
    fn wait_until(&self, deadline: Instant) -> bool {
        // Nothing panics while holding the lock, so it is never poisoned;
        // were it, the flag it guards would still be sound.
        let mut stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if *stopped {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            stopped = self
                .woken
                .wait_timeout(stopped, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The sampler's thread: samples on schedule until told to stop.
fn run(
    mut collectors: Collectors,
    config: Config,
    mut on_sample: impl FnMut(&Sample<'_>),
    stop: &Stop,
) {
    let mut schedule = Schedule::new(Instant::now(), config);
    loop {
        if stop.wait_until(schedule.due()) {
            return;
        }
        let read_sensors = schedule.reads_sensors();
        let sample = collectors.take(Instant::now(), read_sensors);
        on_sample(&sample);
        schedule.advance(Instant::now());
    }
}

/// When samples come due, and which of them read the sensors.
#[derive(Debug, Clone, Copy)]
struct Schedule {
    config: Config,
    /// When the next sample is due.
    due: Instant,
    /// When the sensors are next due: read by the first sample due at or
    /// after it.
    sensors_due: Instant,
}

impl Schedule {
    /// The first sample, with the sensors, due at `start`.
    fn new(start: Instant, config: Config) -> Self {
        Self {
            config,
            due: start,
            sensors_due: start,
        }
    }

    /// When the next sample is due.
    fn due(&self) -> Instant {
        self.due
    }

    /// Whether the sample due now reads the sensors; when it does, the
    /// sensors are next due a sensors interval after it.
    fn reads_sensors(&mut self) -> bool {
        let reads = self.due >= self.sensors_due;
        if reads {
            self.sensors_due = self.due + self.config.sensors_interval;
        }
        reads
    }

    /// Moves on to the next sample, once the one due has been taken and
    /// handled at `now`: an interval after the one due. When that time has
    /// passed already, the samples due by now are skipped, and the next is
    /// an interval after `now`.
    fn advance(&mut self, now: Instant) {
        self.due += self.config.interval;
        if self.due <= now {
            self.due = now + self.config.interval;
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
