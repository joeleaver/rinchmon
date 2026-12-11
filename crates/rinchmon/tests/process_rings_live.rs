//! What every process's history costs on the machine it runs on: the heap
//! the histories of all its processes hold, and what updating them takes.
//!
//! `process_rings.rs` measures the same on a fixture, the same on every
//! machine. This one counts the real processes, so its figures depend on
//! the machine and what runs on it. It is ignored by default and run by
//! hand, in a release build:
//!
//! ```text
//! cargo test --release -p rinchmon --test process_rings_live -- --ignored --nocapture
//! ```
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

mod heap;

use std::time::{Duration, Instant};

use rinchmon::process_graphs;
use rinchmon_probe::Source;
use rinchmon_probe::process::ProcessReader;
use rinchmon_probe::process::{Point, ProcessHistories, Reads};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// The samples ten minutes of history holds at one a second, the default.
const TEN_MINUTES: usize = 600;

/// What one process's ring holds: 200 points, the most a graph draws.
const RING: usize = 200 * size_of::<Point>();

/// The most heap a process's history may cost: as `process_rings.rs`
/// says, its ring and 600 bytes for its entry.
const PER_PROCESS: usize = RING + 600;

/// Updates timed.
const UPDATES: u32 = 60;

#[test]
#[ignore = "measures this machine: run by hand"]
fn process_histories_on_this_machine() {
    let source = Source::live();
    let mut reader = ProcessReader::new(&source);
    let shape = process_graphs::shape(TEN_MINUTES);
    let mut at = Instant::now();
    let reads = Reads {
        io: true,
        ..Reads::default()
    };
    reader.sample(at, &reads).expect("/proc read");
    at += Duration::from_secs(1);
    let processes = reader.sample(at, &reads).expect("/proc read");
    let running = processes.len();

    let before = heap::live();
    heap::reset_peak();
    let mut histories = ProcessHistories::new(shape);
    histories.update(processes, at);
    let held = heap::live() - before;
    let most = heap::peak() - before;
    let per_process = held / running;
    eprintln!(
        "{running} processes: {per_process} bytes of history each, {:.2} MiB in all, \
         {:.2} MiB at most while made",
        heap::mib(held),
        heap::mib(most)
    );

    // Updating them, a point ending on every third, on the same readings.
    let started = Instant::now();
    for _ in 0..UPDATES {
        at += Duration::from_secs(1);
        histories.update(processes, at);
    }
    let each = started.elapsed() / UPDATES;
    eprintln!("an update takes {each:?}");
    assert!(
        (RING..=PER_PROCESS).contains(&per_process),
        "a process's history costs {per_process} bytes"
    );
}
