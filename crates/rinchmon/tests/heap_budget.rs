//! The window's heap stays within its budget: at its opening size, keeping
//! the default history, sampling a moving machine, the most heap live at
//! any moment over many frames is at most [`HEAP_BUDGET`].
//!
//! The live heap is counted exactly (a counting allocator) and its
//! high-water mark kept, so a buffer allocated and freed within a frame or
//! a sample counts, and the measure does not depend on timing or on how
//! loaded the machine is. The mark includes the few kilobytes the test
//! spends moving the fixture on. It is the heap only: the binary's pages,
//! the fonts' mapped files and the compositor's shared frame buffers are
//! outside it, and are measured from `/proc/<pid>/smaps_rollup` of the
//! running app (the budgets card's measurements). The histories are
//! allocated whole when the window opens and the graphs draw at most 200
//! points, so how full the history is barely changes the heap.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

mod churn;
mod easing;
mod fixture;
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::Settings;

use rinchmon_probe::sampler::Config;

use paced::Paced;

/// Sampling every 20 ms, sensors included: quick, so the test runs many
/// rounds.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// The most live heap the window may hold, in bytes.
///
/// Set by the owner on 2026-12-10 at 24 MiB, to leave room for the
/// features planned next. On 2026-12-12 the owner ended the optimisation
/// pass ("stop worrying too much about budget"), so this is a regression
/// guard with that room kept, not a target. The heap's high-water mark in
/// this test is 15.84 and 15.97 MiB in a release build and 16.90 and 16.98
/// MiB in a debug one (measured on 2026-12-12), after rinch began parsing
/// its component stylesheets only when a component of the kind is first
/// made (rinch#3340). A leak, or a buffer that grows well past what the
/// window needs, still fails it.
///
/// The window here paints with rinch's software renderer, as rinch's
/// `TestApp` always does, so the mark includes the software frame's
/// buffers. The running app presents with the GPU renderer where one starts
/// (the README's "Renderer"), whose frame lives in video memory: on
/// 2026-12-12, over about three minutes of the running app on a live
/// desktop with about 1,550 to 1,800 processes, heaptrack's peak was
/// 25.27 MB with the GPU renderer (the GPU driver's own allocations
/// included) and 24.62 MB with the software one. About 7 MB of that grows
/// with the live machine's processes, which the fixture here does not
/// have; `heap_busy` covers them.
const HEAP_BUDGET: usize = 24 << 20;

/// Rounds before measuring: the window's caches and buffers reach their
/// steady size.
const WARM_UP: usize = 60;

/// Rounds measured: long enough to hold rinch's sawtooth (memory it keeps
/// for a few dozen frames and then lets go) at its highest.
const MEASURED: usize = 100;

#[test]
fn heap_stays_within_budget() {
    let mut paced = Paced::mount(Settings::default(), BRISK).expect("the fixture copied");
    for _ in 0..WARM_UP {
        paced.step().expect("the readings moved on");
        paced.show();
        paced.look();
    }
    heap::reset_peak();
    for _ in 0..MEASURED {
        paced.step().expect("the readings moved on");
        paced.show();
        paced.look();
    }
    let peak = heap::peak();

    let rounds = WARM_UP + MEASURED;
    assert!(
        paced.changes() > rounds / 4,
        "the Load figure changed only {} times in {rounds} rounds: the window \
         did not keep up with the samples, so this measured nothing",
        paced.changes()
    );
    eprintln!("a dial caught easing in {} rounds", paced.eased());
    assert!(
        paced.eased() > 0,
        "no dial was ever caught easing to a new sample: the easing frames ran no \
         transition, so this measured a window that doesn't ease"
    );
    eprintln!("live heap peak {:.2} MiB", heap::mib(peak));
    assert!(
        peak <= HEAP_BUDGET,
        "the live heap reached {:.2} MiB, over its budget of {:.2} MiB",
        heap::mib(peak),
        heap::mib(HEAP_BUDGET)
    );
}
