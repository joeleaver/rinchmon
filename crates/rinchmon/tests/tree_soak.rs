//! The app trees hold steady under churn: with processes starting, ending
//! and using CPU time on every sample, and every app opened to its
//! processes in both trees, neither the live heap nor the window's node
//! count grows over many samples.
//!
//! Each is measured over a window of rounds, once after a warm-up and again
//! many rounds later: a row, a buffer or a node kept for each process that
//! came and went would make the later window's larger. The heap is taken
//! as its floor, the least live after a frame has settled: what is kept
//! raises it, while the buffers a frame uses and lets go (rinch's
//! sawtooth) do not.
//! The heap is counted exactly (a counting allocator), so the measure does
//! not depend on timing or on how loaded the machine is.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

mod churn;
mod fixture;
#[expect(
    dead_code,
    reason = "this test reads the live heap; the high-water mark is for the budget test"
)]
mod heap;

use std::io;
use std::thread;
use std::time::Duration;

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::{Detail, Settings};
use rinchmon::ui::window;
use rinchmon_probe::Source;
use rinchmon_probe::sampler::Config;

use churn::Churn;
use fixture::DESKTOP;

/// Sampling every 20 ms: quick, so the test runs many samples.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Rounds before the first window: the rows, rings and caches reach their
/// steady size, and the first processes the churn started have ended.
const WARM_UP: usize = 60;

/// Rounds between the two windows.
const SOAK: usize = 200;

/// Rounds in each window: long enough to hold rinch's sawtooth (memory it
/// keeps for a few dozen frames and then lets go) at its highest.
const WINDOW: usize = 50;

/// How much higher the later window's heap floor may be. The floor wanders
/// without a trend: from 22.79 to 23.25 MiB over 800 rounds of churn
/// (measured 2026-12-10), so the slack is above that. Over [`SOAK`] rounds,
/// with two processes started on each, it catches about 1.3 KB kept for
/// each process that came and went, or any growth of the window's nodes.
const HEAP_SLACK: usize = 512 << 10;

/// Every app's name in either tree, where a click opens it.
const NAMES: &str = ".rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-name";

/// The least live heap and the most nodes over a window of rounds.
struct Measure {
    heap: usize,
    nodes: usize,
}

#[test]
fn trees_hold_steady_under_process_churn() {
    let mut churn = Churn::new(DESKTOP).expect("the fixture copied");
    let settings = Settings {
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let source = Source::at(churn.path());
    let mut app =
        TestApp::builder(move |scope| window(scope, &source, settings, Some(BRISK), None))
            .window_props(window_props(&settings))
            .theme(ThemeProviderProps::default())
            .mount();

    rounds(&mut app, &mut churn, WARM_UP / 3).expect("the machine moved on");
    // Every app open to its processes, the pointer then off the trees so
    // that they re-sort.
    let names = app.query_all(NAMES);
    assert!(names.len() > 4, "only {} apps to open", names.len());
    for name in names {
        app.click_on(&name);
        app.settle();
    }
    app.mouse_move(0.0, 0.0);
    let opened = app
        .query_all(".rinchmon-apptree-row[data-depth=\"1\"]")
        .len();
    assert!(opened > 10, "only {opened} process rows shown");
    rounds(&mut app, &mut churn, WARM_UP - WARM_UP / 3).expect("the machine moved on");

    let first = rounds(&mut app, &mut churn, WINDOW).expect("the machine moved on");
    rounds(&mut app, &mut churn, SOAK).expect("the machine moved on");
    let last = rounds(&mut app, &mut churn, WINDOW).expect("the machine moved on");

    eprintln!(
        "heap floor {:.3} → {:.3} MiB, nodes {} → {}",
        heap::mib(first.heap),
        heap::mib(last.heap),
        first.nodes,
        last.nodes
    );
    assert!(
        last.heap <= first.heap + HEAP_SLACK,
        "the heap's floor grew from {:.3} MiB to {:.3} MiB over {SOAK} rounds of churn",
        heap::mib(first.heap),
        heap::mib(last.heap)
    );
    assert!(
        last.nodes <= first.nodes,
        "the window grew from {} nodes to {} over {SOAK} rounds of churn",
        first.nodes,
        last.nodes
    );
}

/// Runs `count` rounds: the machine moves on a sample, and the window shows
/// it. Returns the least live heap after a frame and the most nodes over
/// them.
fn rounds(app: &mut TestApp, churn: &mut Churn, count: usize) -> io::Result<Measure> {
    let mut floor = usize::MAX;
    let mut nodes = 0;
    for _ in 0..count {
        churn.step()?;
        thread::sleep(BRISK.interval);
        app.settle();
        floor = floor.min(heap::live());
        nodes = nodes.max(app.query_all("*").len());
    }
    Ok(Measure { heap: floor, nodes })
}
