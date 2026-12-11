//! The app trees hold steady under process churn: with processes starting,
//! ending and using CPU time on every sample, and every app opened to its
//! processes in both trees, neither the live heap nor the window's node
//! count grows.
//!
//! The heap is measured as the memory soak (`soak.rs`) measures it: the
//! floors of windows of rounds and the Theil–Sen slope through them, at
//! most [`MAX_GROWTH`] bytes a round. A row, a buffer or a string kept for
//! each process that came and went raises every floor after it. The node
//! count is each window's most, through the same slope: a node kept for an
//! ended row would add one for every process.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test. It takes minutes, so it is ignored by plain `cargo test` and runs
//! in the Soak CI job, in a release build:
//!
//! ```text
//! cargo test --release -p rinchmon --test tree_soak -- --ignored --nocapture
//! ```

mod churn;
mod fixture;
mod growth;
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::{Detail, Interval, Keep, Settings};
use rinchmon_probe::sampler::Config;

const LONG: usize = 20;
use growth::{MAX_GROWTH, WINDOW, WINDOWS, slope};
use paced::Paced;

/// Sampling every 20 ms, sensors included: quick, so the test runs many
/// rounds.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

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

/// Every app's name in either tree, where a click opens it.
const NAMES: &str = ".rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-name";

#[test]
#[ignore = "soak: run by the Soak CI job, in release"]
fn tree_soak_diag() {
    let settings = Settings {
        interval: Interval::FiveSeconds,
        keep: Keep::TwoMinutes,
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let mut paced = Paced::mount(settings, BRISK).expect("the fixture copied");
    let snap: usize = std::env::var("SNAP_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let mut done = 0_usize;
    let mut round = |paced: &mut Paced| {
        paced.step().expect("the machine moved on");
        paced.show();
        done += 1;
        if done == snap {
            eprintln!("snapshot at round {done}, live {:.2} MiB", heap::mib(heap::live()));
            std::process::exit(0);
        }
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
    paced.app.mouse_move(0.0, 0.0);
    let opened = paced
        .app
        .query_all(".rinchmon-apptree-row[data-depth=\"1\"]")
        .len();
    assert!(opened > 10, "only {opened} process rows shown");
    let warm: usize = std::env::var("WARM").ok().and_then(|v| v.parse().ok()).unwrap_or(WARM_UP);
    for _ in 0..warm {
        round(&mut paced);
        paced.look();
    }

    let start = std::time::Instant::now();
    let mut lowest = usize::MAX;
    let mut window = 0_usize;
    let mut floors = [0_usize; LONG];
    let mut peaks = [0_usize; LONG];
    let mut nodes = [0_usize; LONG];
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
        let at = start.elapsed().as_millis();
        let low = lowest.min(*floor);
        eprintln!("window {window} ends at {at} ms: floor {:.3} MiB", heap::mib(*floor));
        if window >= 2 && *floor > lowest + (300 << 10) {
            eprintln!("STEP at window {window}, {at} ms: floor {:.3} MiB over {:.3}", heap::mib(*floor), heap::mib(lowest));
            std::process::exit(0);
        }
        lowest = low;
        window += 1;
    }

    let rounds = WARM_UP + WINDOW * LONG;
    assert!(
        paced.changes() > rounds / 4,
        "the Load figure changed only {} times in {rounds} rounds: the window \
         did not keep up with the samples, so this measured nothing",
        paced.changes()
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
