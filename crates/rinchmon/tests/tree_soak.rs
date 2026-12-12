//! The app trees hold steady under process churn: with processes starting,
//! ending and using CPU time on every sample, every app opened to its
//! processes in both trees, and Memory's filtered, so that the rows it
//! keeps come and go with the processes, neither the live heap nor the
//! window's node count grows.
//!
//! The heap is measured as the memory soak (`soak.rs`) measures it: the
//! floors of windows of rounds and the Theil–Sen slope through them, at
//! most [`MAX_GROWTH`] bytes a round. A row, a buffer or a string kept for
//! each process that came and went raises every floor after it. The node
//! count is each window's most, through the same slope: a node kept for an
//! ended row would add one for every process.
//!
//! Its floors scatter more than the memory soak's: about 80 kB (one
//! standard deviation) from window to window, against about 9 kB, in traces
//! of 6,000 rounds recorded every round (2026-12-11, four on CI's runners
//! and two locally). The scatter is rinch letting go of text layouts and
//! parsed styles for a while and making them again, as the trees re-sort
//! (heaptrack); it does not follow how many rows are shown, and it wanders
//! slowly, so longer windows barely narrow it. More windows do. Over the
//! memory soak's 20, the slope through floors this scattered spread by
//! 47 bytes a round on CI (64 runs, the most 127.5), about one false
//! failure in 200; so this soak measures [`WINDOWS`] (40). Over 40, every
//! stretch of those traces gives a slope between −33 and +50 bytes a round.
//!
//! A step in the heap that stays, such as an app's history kept twice
//! (600,000 bytes at 20 ms), tilts the slope past the limit when it comes in
//! the middle half of the measured rounds (windows 11 to 30), as it did in
//! the middle 45% over 20 windows; `growth_measure.rs` checks both on
//! recorded floors.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test. It takes minutes, so it is ignored by plain `cargo test` and runs
//! in the Soak CI job, in a release build:
//!
//! ```text
//! cargo test --release -p rinchmon --test tree_soak -- --ignored --nocapture
//! ```

mod churn;
mod easing;
mod fixture;
mod growth;
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::{Detail, Interval, Keep, Settings};
use rinchmon_probe::sampler::Config;

use growth::{MAX_GROWTH, WINDOW, slope};
use paced::Paced;

/// Sampling every 20 ms, sensors included: quick, so the test runs many
/// rounds.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Windows measured after the warm-up: twice the memory soak's, as this
/// soak's floors scatter more (see the notes above).
const WINDOWS: usize = 40;

/// Rounds before the apps are opened: every app the churn starts processes
/// in has a row to open.
const SETTLE: usize = 40;

/// Rounds after the apps are opened and before measuring: the history
/// fills, the first processes the churn started have ended and greyed out,
/// and what the window keeps reaches its steady size (as in `soak.rs`).
const WARM_UP: usize = 600;

/// The most the window's nodes may grow, a round, as the slope through
/// each window's most. Rows come and go as processes do, so a window's
/// most moves by a row or so, but a node kept for each ended process would
/// add two a round.
const MAX_NODE_GROWTH: f64 = 0.05;

/// What Memory's tree is filtered on.
const FILTER: &str = "e";

/// Every app's name in either tree, where a click opens it.
const NAMES: &str = ".rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-name";

#[test]
#[ignore = "soak: run by the Soak CI job, in release"]
fn trees_hold_steady_under_process_churn() {
    let settings = Settings {
        interval: Interval::FiveSeconds,
        keep: Keep::TwoMinutes,
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let mut paced = Paced::mount(settings, BRISK).expect("the fixture copied");
    let round = |paced: &mut Paced| {
        paced.step().expect("the machine moved on");
        paced.show();
    };
    for _ in 0..SETTLE {
        round(&mut paced);
    }
    // Every app open to its processes, the pointer then off the trees so
    // that they re-sort.
    let names = paced.app.query_all(NAMES);
    assert!(names.len() > 4, "only {} apps to open", names.len());
    for name in names {
        paced.app.click_on(&name);
        paced.app.settle();
    }
    // Memory's tree filtered on a letter most command lines hold.
    paced.app.click_on("[data-area=mem] .rinchmon-panel-title");
    paced.app.type_text(FILTER);
    paced.app.settle();
    let filtered = paced
        .app
        .query("[data-area=mem] .rinchmon-filter-field")
        .and_then(|field| field.live_value());
    assert_eq!(filtered.as_deref(), Some(FILTER), "Memory's tree filtered");
    paced.app.mouse_move(0.0, 0.0);
    let opened = paced
        .app
        .query_all(".rinchmon-apptree-row[data-depth=\"1\"]")
        .len();
    assert!(opened > 10, "only {opened} process rows shown");
    for _ in 0..WARM_UP {
        round(&mut paced);
        paced.look();
    }

    let mut floors = [0_usize; WINDOWS];
    let mut peaks = [0_usize; WINDOWS];
    let mut nodes = [0_usize; WINDOWS];
    for ((floor, peak), most) in floors.iter_mut().zip(&mut peaks).zip(&mut nodes) {
        *floor = usize::MAX;
        heap::reset_peak();
        for _ in 0..WINDOW {
            round(&mut paced);
            *floor = (*floor).min(heap::live());
            *most = (*most).max(paced.app.query_all("*").len());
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
    let (floors, peaks) = (shown(&floors), shown(&peaks));
    eprintln!(
        "growth {growth:.1} bytes a round; window floors in MiB: {floors}; \
         peaks: {peaks}; nodes: {nodes:?}"
    );
    assert!(
        growth <= MAX_GROWTH,
        "the live heap grew {growth:.1} bytes a round over {} rounds of process \
         churn, more than {MAX_GROWTH} (window floors in MiB: {floors}; peaks: \
         {peaks})",
        WINDOW * WINDOWS
    );
    let node_growth = slope(&nodes);
    assert!(
        node_growth <= MAX_NODE_GROWTH,
        "the window's nodes grew {node_growth:.3} a round over {} rounds of \
         process churn: {nodes:?}",
        WINDOW * WINDOWS
    );
}
