//! Memory does not grow while rinchmon runs: after a warm-up, the window
//! sampling a moving machine over and over holds no more heap at the end
//! than at the start.
//!
//! The live heap is counted exactly (a counting allocator), so the measure
//! does not depend on timing or on how loaded the machine is. It is not
//! flat from round to round, though. Recorded round by round (2026-12-10,
//! three debug runs of 5,000 rounds and a release run of 6,000), it has
//! three parts:
//!
//! - **A sawtooth.** What rinch keeps for drawing grows by about 16 kB a
//!   round and is let go every 25 to 60 rounds, dropping the heap by about
//!   600 kB (rinch#3316).
//! - **Dips.** Every 50 to 1,300 rounds, a few rounds after a tooth ends,
//!   more is let go as well and comes back over the next several rounds.
//!   For those few rounds the heap sits up to 140 kB below where the teeth
//!   start. They come more often in the first thousand rounds after the
//!   warm-up, and in a release build.
//! - **Transients:** a megabyte or so held for a round or two.
//!
//! So the test reads the *floor* of each window of rounds, the least live
//! heap seen in it. A window longer than a tooth reaches the heap the app
//! keeps, and most windows' floors lie within about 9 kB (one standard
//! deviation) of each other; a leak raises every floor after it. But about
//! one window in four (23%; 30% in a release build) holds a dip, and
//! its floor is that much lower, and about one in twenty holds only
//! shallow drops, and its floor is up to 170 kB higher. These are not
//! noise around a line but outliers, mostly on one side.
//!
//! The growth is the slope through the floors, in bytes a round, taken as
//! the median of the slopes between every two windows (the Theil–Sen
//! estimator), which ignores outliers as long as they are under about 29%
//! of the windows and do not crowd one end. A release build's dips come
//! near that; they still cannot carry the slope far, because a dip is at
//! most 140 kB deep. A leak raises every pair's
//! slope alike, so the median sees it in full. How many windows it needs
//! is the whole question: with 12, a few dips at one end tilted the slope
//! past the limit in about one run in a thousand (simulated, and seen: 3
//! dips at the start gave 131 bytes a round). With [`WINDOWS`] (20), a
//! simulation drawing window floors from the recorded runs (dips in 23% of
//! windows, higher floors in 5%) failed none of 2,000,000 runs with no leak
//! and missed a leak of 200 bytes a round 3 times in 10,000. With dips and
//! higher floors half as common again (more than the release build's 30%),
//! it failed 7 runs in 2,000,000 and missed the leak 26 times in 10,000.
//! Every 1,600-round stretch of the recorded runs gave a slope between −40
//! and +72 bytes a round, and between 151 and 276 with a leak of 200 added.
//!
//! What the window keeps settles slowly at first (counters gain digits, text
//! and glyph caches fill), so the warm-up is long. A round is one frame and
//! at least one sample, so a leak per sample shows at least as fast as one
//! per frame.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.
//!
//! It takes minutes, so it is ignored by plain `cargo test` and runs in its
//! own CI job (Soak) in a release build; run it locally when a change
//! touches the window or the samplers:
//!
//! ```text
//! cargo test --release -p rinchmon --test soak -- --ignored --nocapture
//! ```

mod churn;
mod easing;
mod fixture;
#[expect(
    dead_code,
    reason = "the soaks' shared measure; this soak sets its own limit"
)]
mod growth;
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::{Interval, Keep, Settings};

use rinchmon_probe::sampler::Config;

use growth::{WINDOW, slope};
use paced::Paced;

/// Windows measured after the warm-up: enough that dips crowding one end
/// cannot tilt the slope (see the notes above). In the 960 rounds of 12
/// windows, nothing tried kept false failures well under 1 in 10,000
/// (Theil–Sen, repeated medians, trimmed least squares, low quantiles of
/// every round, windows of 40 to 80 rounds), so the soak measures longer:
/// 640 rounds more.
const WINDOWS: usize = 20;

/// The most the heap may grow over this soak, in bytes a round, as the
/// floors' slope: a guard against regressions, no longer a target (the
/// owner's decision of 2026-12-12, ending the optimisation pass).
///
/// Above `growth`'s 128 for now, because of rinch's test harness, not
/// the window: `TestApp` keeps every frame request the app makes until a
/// test takes its actions, and the easing frames [`Paced::show`] plays
/// make a few each round, so the harness's own list grows with the run
/// (joeleaver/rinch#3375). A real window's shell serves each request as it
/// comes. Measured 2026-12-14 in release builds: the main commits from
/// d258234 to c1913b4 gave −23 to +23 bytes a round, within the −40 to +72
/// the notes above were drawn from, but for 63005d8, whose dips tilted it
/// to −137; 45cfb9e, the first to play easing
/// frames, gave 110, 126 and 135, with heaptrack putting all of the rise
/// in that one list (0 to 256 KiB); and 45cfb9e with the actions taken
/// each round gave 1.5 and −6.2. 192 is about 42 % above the highest,
/// and a leak of 200 bytes a round on the lowest would measure over 300.
/// Once rinch's fix is in, this goes back to `growth`'s limit.
const MAX_GROWTH: f64 = 192.0;

/// Sampling every 20 ms, sensors included: quick, so the test runs many
/// rounds.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Rounds before measuring: the shortest history fills (24 samples), and
/// what the window keeps reaches its steady size, which takes a few hundred
/// frames.
const WARM_UP: usize = 600;

#[test]
#[ignore = "soak: run by the Soak CI job, in release"]
fn memory_stays_flat_while_sampling() {
    // The shortest history, so the warm-up fills it.
    let settings = Settings {
        interval: Interval::FiveSeconds,
        keep: Keep::TwoMinutes,
        ..Settings::default()
    };
    let mut paced = Paced::mount(settings, BRISK).expect("the fixture copied");
    for _ in 0..WARM_UP {
        paced.step().expect("the readings moved on");
        paced.show();
        paced.look();
    }

    let mut floors = [0_usize; WINDOWS];
    let mut peaks = [0_usize; WINDOWS];
    for (floor, peak) in floors.iter_mut().zip(&mut peaks) {
        *floor = usize::MAX;
        heap::reset_peak();
        for _ in 0..WINDOW {
            paced.step().expect("the readings moved on");
            paced.show();
            *floor = (*floor).min(heap::live());
            paced.look();
        }
        *peak = heap::peak();
    }

    let rounds = WARM_UP + WINDOW * WINDOWS;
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
    let growth = slope(&floors);
    let shown = |values: &[usize]| {
        values
            .iter()
            .map(|bytes| format!("{:.2}", heap::mib(*bytes)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    eprintln!(
        "growth {growth:.1} bytes a round; window floors in MiB: {}; peaks: {}",
        shown(&floors),
        shown(&peaks)
    );
    assert!(
        growth <= MAX_GROWTH,
        "the live heap grew {growth:.1} bytes a round over {} rounds, more than \
         {MAX_GROWTH} (window floors in MiB: {}; window peaks: {})",
        WINDOW * WINDOWS,
        shown(&floors),
        shown(&peaks)
    );
}
