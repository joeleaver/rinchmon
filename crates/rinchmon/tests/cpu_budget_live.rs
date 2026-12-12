//! The window's CPU on the machine it runs on stays within its budget:
//! sampling the real `/proc` and `/sys` once a second, as rinchmon does by
//! default, it uses at most [`CPU_BUDGET`] of one core.
//!
//! `cpu_budget.rs` measures the same over a fixture whose readings move,
//! so its figure is the same on every machine but leaves out what a real
//! machine costs: the kernel producing each process's files, and above all
//! the proportional memory read from `smaps_rollup`, which walks a
//! process's mappings. This test counts those, so its figure depends on the
//! machine (how many processes, how much memory they map, how many CPUs)
//! and on what else runs. It is ignored by default and run by hand, in a
//! release build, on the desktop it is meant to describe:
//!
//! ```text
//! cargo test --release -p rinchmon --test cpu_budget_live -- --ignored --nocapture
//! ```
//!
//! It measures the worst case a user meets: both trees in their advanced
//! view, the Memory tree's apps opened one by one until at least
//! [`SHOWN`] process rows are on screen, or no app is left in view to
//! open: the tree draws only the rows in its view, so at the window's
//! size the processes of the first app or two fill it. The proportional
//! memory of those on screen is read again every ten seconds or when it
//! moves.
//! The pointer is then moved off the tree, so it re-sorts as it does when
//! nobody touches it.
//!
//! After each sample it plays the frames a 144 Hz display draws while the
//! dials ease (`easing`).
//!
//! It counts the whole process's CPU time (the sampler's thread and the
//! window's) less what the test spends reading the window, over five
//! minutes of wall time, after a warm-up long enough for the first reads of
//! every process's proportional memory. Like `cpu_budget.rs`, it leaves out
//! presenting each frame to the compositor, and paints with the software
//! renderer where the running app uses the GPU (`cpu_budget.rs` says what
//! that changes); the running app is measured from `/proc/<pid>/stat`.

mod easing;

use std::collections::HashSet;
use std::thread;
use std::time::{Duration, Instant};

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::{Detail, Settings};
use rinchmon::ui::window;
use rinchmon_probe::Source;
use rinchmon_probe::sampler::Config;
use rustix::time::{ClockId, clock_gettime};

/// The share of one core the window may use, sampling once a second: the
/// budget `cpu_budget.rs` holds it to, on a fixture (its docs say how it
/// was set).
const CPU_BUDGET: f64 = 0.10;

/// Where the Load card shows its figure, which changes with every sample.
const LOAD_FIGURE: &str = "[data-area=load] .rinchmon-figure";

/// The Memory tree's app names, where a click opens an app to its processes.
const MEMORY_APPS: &str =
    "[data-area=mem] .rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-name";

/// Their labels, in the same order.
const MEMORY_LABELS: &str =
    "[data-area=mem] .rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-label";

/// The Memory tree's rows under an app: its processes, and the row saying
/// how many more there are.
const MEMORY_PROCESSES: &str = "[data-area=mem] .rinchmon-apptree-row[data-depth=\"1\"]";

/// The rows saying how many more processes an app has.
const MEMORY_MORE: &str = "[data-area=mem] .rinchmon-apptree-row[data-depth=\"1\"][data-more]";

/// The process rows opened before measuring, at most: the most a Memory
/// tree names as on screen.
const SHOWN: usize = 16;

/// Seconds before measuring: the first reads of every process's
/// proportional memory, a few a second, are done well within it, and the
/// window's caches have warmed.
const WARM_UP: u32 = 120;

/// Seconds measured: long enough for every process's proportional memory to
/// be read again (once a minute) several times over.
const MEASURED: u32 = 300;

#[test]
#[ignore = "measures this machine: run by hand on the desktop it should describe, \
            in a release build (see the file's docs)"]
#[expect(
    clippy::assertions_on_constants,
    reason = "the build's profile, checked when the test runs: a debug build's \
              CPU time says nothing about the app's"
)]
fn cpu_stays_within_budget_on_this_machine() {
    assert!(
        !cfg!(debug_assertions),
        "CPU time means something only in a release build: run with --release"
    );
    // Both trees in their advanced view, where processes can be opened.
    let settings = Settings {
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let source = Source::live();
    let mut app = TestApp::builder(move |scope| {
        window(scope, &source, settings, Some(Config::default()), None)
    })
    .window_props(window_props(&settings))
    .theme(ThemeProviderProps::default())
    .mount();

    open_rows(&mut app);

    let start = Instant::now();
    let mut figure = String::new();
    let mut changes = 0;
    let mut eased = 0;
    let (mut wall, mut process, mut own) = (start, Duration::ZERO, Duration::ZERO);
    for second in 0..WARM_UP + MEASURED {
        if second == WARM_UP {
            wall = Instant::now();
            process = cpu(ClockId::ProcessCPUTime);
            own = Duration::ZERO;
            changes = 0;
            eased = 0;
        }
        // The frame and the sampler run here, and are what is measured.
        let due = start + Duration::from_secs(u64::from(second) + 1);
        thread::sleep(due.saturating_duration_since(Instant::now()));
        app.settle();
        if easing::play(&mut app) {
            eased += 1;
        }
        // Reading the figure is the test's own work, left out.
        let before = cpu(ClockId::ThreadCPUTime);
        let now = app
            .query(LOAD_FIGURE)
            .map(|node| app.text(node))
            .unwrap_or_default();
        if now != figure {
            changes += 1;
            figure = now;
        }
        own += cpu(ClockId::ThreadCPUTime).saturating_sub(before);
    }
    let used = cpu(ClockId::ProcessCPUTime)
        .saturating_sub(process)
        .saturating_sub(own);
    let share = used.as_secs_f64() / wall.elapsed().as_secs_f64();

    let measured = usize::try_from(MEASURED).unwrap_or(usize::MAX);
    assert!(
        changes > measured / 2,
        "the Load figure changed only {changes} times in {MEASURED} seconds: the \
         window did not keep up with the samples, so this measured nothing"
    );
    eprintln!("a dial caught easing in {eased} seconds");
    assert!(
        eased > 0,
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
        "the window used {:.3} % of a core on this machine, over its budget of {:.3} %",
        share * 100.0,
        CPU_BUDGET * 100.0
    );
}

/// Opens the Memory tree's apps until [`SHOWN`] process rows are on
/// screen, or no app is left in view to open, then moves the pointer off
/// the tree.
fn open_rows(app: &mut TestApp) {
    // A few samples, for the apps to be there to open.
    let start = Instant::now();
    for second in 1..=3 {
        thread::sleep(
            (start + Duration::from_secs(second)).saturating_duration_since(Instant::now()),
        );
        app.settle();
    }
    // Each app in view is opened once, found by its label: the apps
    // re-sort as samples come, so a row's place is not its app's. Those
    // opened push the rest out of view.
    let mut tried = HashSet::new();
    let shown =
        |app: &TestApp| app.query_all(MEMORY_PROCESSES).len() - app.query_all(MEMORY_MORE).len();
    while shown(app) < SHOWN {
        let labels = app.query_all(MEMORY_LABELS);
        let Some(next) = labels
            .iter()
            .map(|label| app.text(label))
            .position(|label| !tried.contains(&label))
        else {
            break;
        };
        tried.insert(app.text(&labels[next]));
        app.click_on(&app.query_all(MEMORY_APPS)[next]);
        app.settle();
    }
    app.mouse_move(0.0, 0.0);
    let opened = shown(app);
    assert!(opened > 0, "no process rows to open in the Memory tree");
    println!(
        "{opened} process rows open in the Memory tree, of {} apps",
        tried.len()
    );
}

/// The CPU time `clock` has counted.
fn cpu(clock: ClockId) -> Duration {
    let time = clock_gettime(clock);
    let seconds = u64::try_from(time.tv_sec).unwrap_or_default();
    let nanos = u32::try_from(time.tv_nsec).unwrap_or_default();
    Duration::new(seconds, nanos)
}
