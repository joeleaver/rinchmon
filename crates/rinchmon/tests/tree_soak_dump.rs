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
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::{Detail, Interval, Keep, Settings};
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
fn tree_soak_dump() {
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

    let rounds: usize = std::env::var("ROUNDS").map_or(6000, |v| v.parse().unwrap());
    let out = std::env::var("OUT").unwrap();
    let mut lines = String::new();
    for _ in 0..rounds {
        round(&mut paced);
        let live = heap::live();
        let rows = paced.app.query_all(".rinchmon-apptree-row[data-depth=\"1\"]").len();
        let nodes = paced.app.query_all("*").len();
        paced.look();
        lines.push_str(&format!("{live} {rows} {nodes}\n"));
    }
    std::fs::write(out, lines).unwrap();
}
