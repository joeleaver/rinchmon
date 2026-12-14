//! The window's CPU stays within its budget: sampling once a second, as
//! rinchmon does by default, over a machine whose readings move, it uses at
//! most [`CPU_BUDGET`] of one core.
//!
//! CPU time depends on the processor, its clock and what else is running,
//! so this test is ignored by default and is run by hand, on a quiet
//! machine, in a release build:
//!
//! ```text
//! cargo test --release -p rinchmon --test cpu_budget -- --ignored --nocapture
//! ```
//!
//! It counts the whole process's CPU time (the sampler's thread and the
//! window's), less what the test itself spends moving the fixture on and
//! reading the window, over a minute of wall time, with the frames a
//! 144 Hz display draws while each sample's dials ease (see
//! `paced`). It leaves out what only the running app does: presenting each
//! frame to the compositor and the Wayland connection's traffic. The
//! running app is measured from `/proc/<pid>/stat` (the budgets card's
//! measurements).
//!
//! The window here paints with rinch's software renderer, as rinch's
//! `TestApp` always does: it has no GPU. The running app presents with the
//! GPU renderer where one starts (the README's "Renderer"), which painted
//! and presented a frame in 2.8 ms on average against the software
//! renderer's 7.4 ms to paint alone (`RINCH_PERF`, release, the same
//! window and machine, 2026-12-11), so this test's figure is above what
//! the GPU path costs, and is the software fallback's.

mod churn;
mod easing;
mod fixture;
mod paced;

use std::time::{Duration, Instant};

use rinchmon::settings::Settings;
use rinchmon_probe::sampler::Config;
use rustix::time::{ClockId, clock_gettime};

use paced::Paced;

/// The share of one core the window may use, sampling once a second.
///
/// Raised to 10 % on 2026-12-12, when the dials began to ease
/// between samples: on 2026-12-11 the owner chose to keep easing at what it
/// costs. The running app, in release with the GPU renderer and easing,
/// measured 8.6 % and 7.6 % of a core over two 2-minute runs (load 18 to
/// 45, from `/proc/<pid>/stat`), against 5.6 % for main's at the same
/// load without easing; 10 % is that worst run and a margin of about a
/// sixth. This test measured 3.85 % on the same day, and
/// `cpu_budget_live.rs` 5.45 %.
///
/// The budget was 3 % from 2026-12-11, when the process and app trees came
/// in: on this fixture the window measured 2.96 % with the trees collapsed
/// and 3.04 % expanded, against main's 1.25 % before process monitoring
/// ("don't worry too much about CPU usage"). Before that it was 2 %, set
/// on 2026-12-10 when this test measured 1.48 % on a busy 32-thread
/// desktop, about 80 % of it rinch's frame (layout from the root, a full
/// repaint) and about 16 % the sampler, most of that the kernel producing
/// `/proc` and `/sys`.
const CPU_BUDGET: f64 = 0.10;

/// Samples before measuring, for the window's caches to warm.
const WARM_UP: usize = 5;

/// Samples measured: a minute at the default rate.
const MEASURED: usize = 60;

#[test]
#[ignore = "CPU time depends on the machine and its load: run by hand on a quiet \
            machine, in a release build (see the file's docs)"]
#[expect(
    clippy::assertions_on_constants,
    reason = "the build's profile, checked when the test runs: a debug build's \
              CPU time says nothing about the app's"
)]
fn cpu_stays_within_budget() {
    assert!(
        !cfg!(debug_assertions),
        "CPU time means something only in a release build: run with --release"
    );
    let mut paced =
        Paced::mount(Settings::default(), Config::default()).expect("the fixture copied");
    for _ in 0..WARM_UP {
        paced.step().expect("the readings moved on");
        paced.show();
        paced.look();
    }

    let wall = Instant::now();
    let process = cpu(ClockId::ProcessCPUTime);
    let mut own = Duration::ZERO;
    for _ in 0..MEASURED {
        let before = cpu(ClockId::ThreadCPUTime);
        paced.step().expect("the readings moved on");
        own += cpu(ClockId::ThreadCPUTime).saturating_sub(before);
        // The window's frame and the sampler run here, and are what is
        // measured: only the test's own work around them is left out.
        paced.show();
        let before = cpu(ClockId::ThreadCPUTime);
        paced.look();
        own += cpu(ClockId::ThreadCPUTime).saturating_sub(before);
    }
    let used = cpu(ClockId::ProcessCPUTime)
        .saturating_sub(process)
        .saturating_sub(own);
    let share = used.as_secs_f64() / wall.elapsed().as_secs_f64();

    assert!(
        paced.changes() > MEASURED / 2,
        "the Load figure changed only {} times in {MEASURED} samples: the window \
         did not keep up with the samples, so this measured nothing",
        paced.changes()
    );
    eprintln!("a dial caught easing in {} rounds", paced.eased());
    assert!(
        paced.eased() > 0,
        "no dial was ever caught easing to a new sample: the easing frames ran no \
         transition, so this measured a window that doesn't ease"
    );
    eprintln!(
        "{:.3} % of a core ({used:?} over {:?}; the test's own work, left out: {own:?})",
        share * 100.0,
        wall.elapsed()
    );
    assert!(
        share <= CPU_BUDGET,
        "the window used {:.3} % of a core, over its budget of {:.3} %",
        share * 100.0,
        CPU_BUDGET * 100.0
    );
}

/// The CPU time `clock` has counted.
fn cpu(clock: ClockId) -> Duration {
    let time = clock_gettime(clock);
    let seconds = u64::try_from(time.tv_sec).unwrap_or_default();
    let nanos = u32::try_from(time.tv_nsec).unwrap_or_default();
    Duration::new(seconds, nanos)
}
