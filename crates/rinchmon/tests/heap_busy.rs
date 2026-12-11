//! The window's heap on a busy machine: thousands of processes, two in
//! five of them kernel threads, a hundred and twenty apps, one process in
//! twenty with a command line of 32 to 64 KiB, and a hundredth of them
//! starting and ending on every sample ([`Generated`]), with both trees in
//! Advanced. The heap budget's fixture (`heap_budget.rs`) runs a few dozen
//! processes, too few to see what each costs.
//!
//! Two things are held: the most heap live at [`BUSY`] processes, and what
//! each process adds, the slope of that peak from [`FEW`] processes to
//! [`BUSY`]. The live heap is counted as in `heap_budget.rs`.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

#[expect(
    dead_code,
    reason = "the churn's shared support; this one brings its own processes, never the fixture's"
)]
mod churn;
mod fixture;
mod generated;
mod heap;
#[expect(
    dead_code,
    reason = "the paced window's shared support; this one mounts it over its own machine"
)]
mod paced;

use std::io;
use std::time::Duration;

use rinchmon::settings::{Detail, Settings};
use rinchmon_probe::sampler::Config;

use churn::Churn;
use fixture::DESKTOP;
use generated::Generated;
use paced::Paced;

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Processes on the busy machine.
const BUSY: usize = 2_000;

/// Processes on the machine the slope is measured from.
const FEW: usize = 200;

/// The most live heap the window may hold at [`BUSY`] processes, in bytes.
///
/// Measured on 2026-12-11 in a debug build: 41.8 MiB at 2,000 processes
/// and 30.3 MiB at 200. Before command lines were cut at
/// [`CMDLINE_KEPT`](rinchmon_probe::process::CMDLINE_KEPT), processes boxed,
/// history rings kept as columns, the trees' text kept in one buffer a
/// table and lists grown by an eighth rather than doubled, it was 57.7 MiB
/// and 32.0 MiB. 44 MiB leaves about 5% for the scatter between runs and
/// machines while catching any of those coming back. Of the 30 MiB a
/// window over 200 processes holds, about 16 MiB is the 150 apps' ten
/// minutes of history, and 9 MiB rinch's frame-sized buffers.
const BUSY_BUDGET: usize = 44 << 20;

/// The most heap each process may add, in bytes: the slope of the peak
/// from [`FEW`] processes to [`BUSY`].
///
/// Measured on 2026-12-11: 6,670 bytes a process, of which its history
/// ring takes about 2,600 (800 bytes of CPU, and its memory, I/O and
/// threads when it has them), its six rows (each tree's, the last
/// sample's and the window's copy) about 2,100, and the rest its
/// `Process`, command line and history entry. It was 14,950.
const PER_PROCESS: usize = 8 << 10;

/// Sampling every 100 ms: quick, while leaving a debug build time to read
/// thousands of processes.
const QUICK: Config = Config {
    interval: Duration::from_millis(100),
    sensors_interval: Duration::from_millis(100),
};

/// Rounds before measuring: every process has been sampled with its
/// command line, memory and I/O, and some have ended and been replaced.
const WARM_UP: usize = 20;

/// Rounds measured.
const MEASURED: usize = 40;

/// The most live heap over [`MEASURED`] rounds of a window over `count`
/// generated processes.
fn peak(count: usize) -> io::Result<usize> {
    let churn = Churn::moving(DESKTOP, |root| Generated::start(root, count))?;
    let settings = Settings {
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let mut paced = Paced::over(churn, settings, QUICK);
    for _ in 0..WARM_UP {
        paced.step()?;
        paced.show();
        paced.look();
    }
    heap::reset_peak();
    for _ in 0..MEASURED {
        paced.step()?;
        paced.show();
        paced.look();
    }
    let peak = heap::peak();
    let rounds = WARM_UP + MEASURED;
    assert!(
        paced.changes() > rounds / 4,
        "the Load figure changed only {} times in {rounds} rounds at {count} processes: \
         the window did not keep up with the samples, so this measured nothing",
        paced.changes()
    );
    Ok(peak)
}

#[test]
fn heap_stays_within_budget_on_a_busy_machine() {
    let few = peak(FEW).expect("the machine made and moved");
    let busy = peak(BUSY).expect("the machine made and moved");
    let per_process = busy.saturating_sub(few) / (BUSY - FEW);
    eprintln!(
        "live heap peak {:.2} MiB at {FEW} processes, {:.2} MiB at {BUSY}: \
         {per_process} bytes a process",
        heap::mib(few),
        heap::mib(busy)
    );
    assert!(
        busy <= BUSY_BUDGET,
        "the live heap reached {:.2} MiB at {BUSY} processes, over its budget of {:.2} MiB",
        heap::mib(busy),
        heap::mib(BUSY_BUDGET)
    );
    assert!(
        per_process <= PER_PROCESS,
        "each process added {per_process} bytes to the live heap, more than {PER_PROCESS}"
    );
}
