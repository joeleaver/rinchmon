//! Every process's history ring, at about 1,300 processes starting and
//! ending: the rings held are bounded by the processes running, a process
//! that ends gives its ring back for the next to start, and each process
//! costs a ring and a little bookkeeping, no more.
//!
//! The heap budget's fixture has 19 processes, too few to see what a
//! process's history costs; this one copies the desktop's and churns 1,300
//! more (a desktop with a browser and an IDE open runs about as many). The
//! sampler keeps its own histories, whose rings are counted through the
//! sample; a second set, updated here on the same processes, is what the
//! heap is measured on, so its count is the histories' alone.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

#[expect(
    dead_code,
    reason = "the churn's shared support; this one crowds it, and never uses its default"
)]
mod churn;
mod fixture;
#[expect(
    dead_code,
    reason = "the heap counter's shared support; this one reads the live count, never the peak"
)]
mod heap;

use std::time::{Duration, Instant};

use churn::Churn;
use fixture::DESKTOP;
use rinchmon::process_graphs;
use rinchmon_probe::Source;
use rinchmon_probe::process::{Point, ProcessHistories, SPARE_RINGS};
use rinchmon_probe::sampler::{Collectors, ProcessPlan, SharedDemand};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// The processes the churn runs beside the fixture's.
const PROCESSES: usize = 1_300;

/// The samples ten minutes of history holds at one a second, the default.
const TEN_MINUTES: usize = 600;

/// The points one process's ring holds: 200, the most a graph draws.
const POINTS: usize = 200;

/// The least a ring takes: its CPU column, which every ring keeps.
const CPU_COLUMN: usize = POINTS * size_of::<f32>();

/// The most a ring takes: every column of every point (CPU, memory, I/O
/// and threads), 4,800 bytes (4.7 KiB).
const RING: usize = POINTS * size_of::<Point>();

/// The most heap a process's history may cost: its ring, and its entry
/// (identity, ring, and where its point started, about 200 bytes) in the
/// two lists that take turns holding them, each grown to at most an
/// eighth more than it holds. The margin, 600 bytes, is the entries at
/// their most.
const PER_PROCESS: usize = RING + 600;

/// Samples taken before all the churn's processes run: it starts a
/// twentieth of them on each.
const RAMP: usize = 25;

/// Samples taken once they all run, starting and ending dozens each.
const STEADY: usize = 30;

/// Processes ended at once at the end, as when a build or a browser exits.
const ENDED: usize = 600;

#[test]
fn process_rings_are_bounded_by_live_processes_and_given_back() {
    let mut churn = Churn::crowded(DESKTOP, PROCESSES).expect("the fixture copied");
    let root = churn.path().to_owned();
    let source = Source::at(&root);
    let shape = process_graphs::shape(TEN_MINUTES);
    let plan = ProcessPlan {
        process_history: shape,
        ..ProcessPlan::default()
    };
    let mut collectors =
        Collectors::new(&source).with_processes(&source, plan, SharedDemand::default());
    let mut measured = ProcessHistories::new(shape);
    let mut at = Instant::now();
    // One sample: moves the readings on, unless `still`, samples them,
    // updates the measured histories, and checks both sets of rings against
    // the processes running. Gives the processes and what the update cost.
    let mut sample = |collectors: &mut Collectors, measured: &mut ProcessHistories, still: bool| {
        if !still {
            churn.step().expect("the readings moved on");
        }
        at += Duration::from_secs(1);
        let sample = collectors.take(at, true);
        let processes = sample
            .processes
            .expect("processes sampled")
            .expect("processes read");
        let running = processes.processes.len();
        let held = processes.histories.rings_held();
        assert!(
            held <= running + SPARE_RINGS,
            "the sampler holds {held} rings for {running} processes"
        );
        let before = heap::live();
        measured.update(processes.processes, at);
        let cost = heap::live().cast_signed() - before.cast_signed();
        assert!(measured.rings_held() <= running + SPARE_RINGS);
        (running, cost)
    };
    let mut step = |collectors: &mut Collectors, measured: &mut ProcessHistories| {
        sample(collectors, measured, false)
    };

    // The first update gives every process a ring: that is what a
    // process's history costs.
    let (first, cost) = step(&mut collectors, &mut measured);
    for _ in 0..RAMP {
        step(&mut collectors, &mut measured);
    }
    // Every process's history, measured afresh at the full count.
    let mut fresh = ProcessHistories::new(shape);
    let (running, _) = step(&mut collectors, &mut fresh);
    let before = heap::live();
    drop(fresh);
    let per_process = (before - heap::live()) / running;
    eprintln!(
        "{running} processes: {per_process} bytes of history each, {:.2} MiB in all \
         (the first sample's {first}: {cost} bytes)",
        heap::mib(per_process * running)
    );
    assert!(
        running >= PROCESSES,
        "the churn runs its {PROCESSES} processes: {running}"
    );
    assert!(
        (CPU_COLUMN..=PER_PROCESS).contains(&per_process),
        "a process's history costs {per_process} bytes: a ring of {CPU_COLUMN} to {RING} \
         bytes, and at most {} more",
        PER_PROCESS - RING
    );

    // Dozens start and as many end on every sample: those starting take
    // the rings of those that ended, and the histories hold no more. The
    // first sample on which processes end grows the list the ended give
    // their rings back through, once.
    step(&mut collectors, &mut measured);
    let held = measured.rings_held();
    for _ in 0..STEADY {
        let (_, cost) = step(&mut collectors, &mut measured);
        assert!(cost <= 0, "a steady update allocated {cost} bytes");
    }
    assert!(
        measured.rings_held() <= held,
        "the rings held grew from {held} to {}",
        measured.rings_held()
    );

    // Hundreds end at once: their rings are freed, all but the spares,
    // each at least its CPU column.
    let before = heap::live();
    end_newest(&root, ENDED).expect("processes ended");
    let (running, _) = sample(&mut collectors, &mut measured, true);
    let freed = before.saturating_sub(heap::live());
    assert!(
        measured.rings_held() <= running + SPARE_RINGS,
        "{} rings held for {running} processes",
        measured.rings_held()
    );
    assert!(
        freed >= (ENDED - SPARE_RINGS) * CPU_COLUMN,
        "{ENDED} processes ended, and {freed} bytes were freed"
    );
}

/// Ends the `count` newest processes under `root`'s `/proc`: the churn's
/// latest, which it ends last, so it ends none of these itself.
fn end_newest(root: &std::path::Path, count: usize) -> std::io::Result<()> {
    let proc = root.join("proc");
    let mut pids: Vec<u32> = std::fs::read_dir(&proc)?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    for pid in pids.iter().rev().take(count) {
        std::fs::remove_dir_all(proc.join(pid.to_string()))?;
    }
    Ok(())
}
