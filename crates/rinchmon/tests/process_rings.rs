//! Every process's history ring, at about 1,300 processes starting and
//! ending: the columns held are bounded by the processes running, a
//! process that ends gives its columns back for the next to start, and
//! each process costs its columns and a little bookkeeping, no more. Each
//! ring stores exactly the columns whose values have moved: one that has
//! held a single value (a sleeping process's CPU, memory that does not
//! change, I/O that cannot be read) stands for a run and takes nothing.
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

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use churn::Churn;
use fixture::DESKTOP;
use rinchmon::process_graphs;
use rinchmon_probe::Source;
use rinchmon_probe::process::{
    HistoryShape, Point, Points, Process, ProcessHistories, SPARE_COLUMNS,
};
use rinchmon_probe::sampler::{Collectors, ProcessPlan, SharedDemand};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// The processes the churn runs beside the fixture's.
const PROCESSES: usize = 1_300;

/// The samples ten minutes of history holds at one a second, the default.
const TEN_MINUTES: usize = 600;

/// The points one process's ring holds: 200, the most a graph draws.
const POINTS: usize = 200;

/// A ring's CPU column, which every ring keeps: 800 bytes.
const CPU_COLUMN: usize = POINTS * size_of::<f32>();

/// A ring's memory column (RAM and swap) or its I/O column (read and
/// written): 1,600 bytes.
const PAIR_COLUMN: usize = POINTS * 2 * size_of::<f32>();

/// A ring's threads column: 800 bytes.
const THREADS_COLUMN: usize = POINTS * size_of::<u32>();

/// A ring whose every column has moved: every column of every point,
/// 4,800 bytes (4.7 KiB).
const FULL_RING: usize = CPU_COLUMN + 2 * PAIR_COLUMN + THREADS_COLUMN;
const _: () = assert!(FULL_RING == POINTS * size_of::<Point>());

/// The columns a ring has: CPU, memory, I/O and threads.
const COLUMNS: usize = 4;

/// The kinds of spare column kept: CPU, a pair (memory or I/O) and
/// threads, [`SPARE_COLUMNS`] of each.
const SPARE_KINDS: usize = 3;

/// The most the spare columns kept for new rings can take: [`SPARE_COLUMNS`]
/// of each kind, CPU, a pair (memory or I/O) and threads.
const SPARES_MOST: usize = SPARE_COLUMNS * (CPU_COLUMN + PAIR_COLUMN + THREADS_COLUMN);

/// The most the lists of spare columns can grow by when [`ENDED`]
/// processes end at once: each list holds every column given back before
/// all but [`SPARE_COLUMNS`] are freed, so each grows once, to a pointer for
/// each ring that ended, and keeps that room.
const SPARE_LISTS_MOST: usize = 3 * ENDED.next_power_of_two() * size_of::<Box<[f32]>>();

/// The most heap a process's entry may cost beside its columns: its
/// identity and its columns' places (about 200 bytes), in the one list
/// that holds them, grown to at most an eighth more than it holds.
const ENTRY_MOST: usize = 250;

/// Samples taken before all the churn's processes run: it starts a
/// twentieth of them on each.
const RAMP: usize = 25;

/// Samples a fresh set of histories is taken over: ten points, enough
/// for the processes the churn gives CPU time to have moved.
const AFRESH: usize = 30;

/// Samples taken once they all run, starting and ending dozens each.
const STEADY: usize = 30;

/// Processes ended at once at the end, as when a build or a browser exits.
const ENDED: usize = 600;

/// The bytes `points` stores: those of each column whose values have
/// moved, as they read back. One that has held a single value, after
/// points from before it was known, takes none.
fn ring_taken(points: &Points) -> usize {
    let moved = |column: &dyn Fn(&Point) -> [u32; 2]| {
        let unknown = column(&Point::default());
        let mut values = points
            .iter()
            .map(|point| column(&point))
            .skip_while(|&value| value == unknown);
        values
            .next()
            .is_some_and(|first| values.any(|value| value != first))
    };
    let stored = |stored: bool, bytes: usize| if stored { bytes } else { 0 };
    stored(moved(&|point| [point.using.to_bits(), 0]), CPU_COLUMN)
        + stored(
            moved(&|point| [point.ram.to_bits(), point.swap.to_bits()]),
            PAIR_COLUMN,
        )
        + stored(
            moved(&|point| [point.read.to_bits(), point.write.to_bits()]),
            PAIR_COLUMN,
        )
        + stored(moved(&|point| [point.threads, 0]), THREADS_COLUMN)
}

/// What to look at once a sample's histories are updated.
type Inspect<'a> = &'a mut dyn FnMut(&[Box<Process>], &ProcessHistories);

/// The churned machine and the sampler over it.
struct Rig {
    churn: Churn,
    collectors: Collectors,
    at: Instant,
}

impl Rig {
    /// One sample: moves the readings on, unless `still`, samples them,
    /// updates `histories`, checks both the sampler's rings and those
    /// against the processes running, and gives them to `inspect`. Gives
    /// the processes' count and what the update cost.
    fn sample(
        &mut self,
        histories: &mut ProcessHistories,
        still: bool,
        inspect: Inspect<'_>,
    ) -> io::Result<(usize, isize)> {
        if !still {
            self.churn.step()?;
        }
        self.at += Duration::from_secs(1);
        let sample = self.collectors.take(self.at, true);
        let processes = sample
            .processes
            .ok_or_else(|| io::Error::other("processes not sampled"))?
            .map_err(|error| io::Error::other(format!("processes not read: {error:?}")))?;
        let running = processes.processes.len();
        let held = processes.histories.columns_held();
        assert!(
            held <= COLUMNS * running + SPARE_KINDS * SPARE_COLUMNS,
            "the sampler holds {held} columns for {running} processes"
        );
        let before = heap::live();
        histories.update(processes.processes, self.at);
        let cost = heap::live().cast_signed() - before.cast_signed();
        assert!(histories.columns_held() <= COLUMNS * running + SPARE_KINDS * SPARE_COLUMNS);
        inspect(processes.processes, histories);
        Ok((running, cost))
    }

    /// One sample that moves the readings on, with nothing to inspect.
    fn step(&mut self, histories: &mut ProcessHistories) -> io::Result<(usize, isize)> {
        self.sample(histories, false, &mut |_, _| {})
    }
}

#[test]
fn process_rings_are_bounded_by_live_processes_and_given_back() {
    let churn = Churn::crowded(DESKTOP, PROCESSES).expect("the fixture copied");
    let source = Source::at(churn.path());
    let shape = process_graphs::shape(TEN_MINUTES);
    assert_eq!(shape.points, POINTS);
    let plan = ProcessPlan {
        process_history: shape,
        ..ProcessPlan::default()
    };
    let mut rig = Rig {
        collectors: Collectors::new(&source).with_processes(&source, plan, SharedDemand::default()),
        churn,
        at: Instant::now(),
    };
    let mut measured = ProcessHistories::new(shape);

    // The first update gives every process a ring.
    let (first, cost) = rig.step(&mut measured).expect("sampled");
    eprintln!("the first sample's {first} processes: {cost} bytes of history");
    for _ in 0..RAMP {
        rig.step(&mut measured).expect("sampled");
    }
    rings_taken_afresh(&mut rig, shape).expect("sampled");
    steady_churn_allocates_nothing(&mut rig, &mut measured).expect("sampled");
    ended_rings_are_freed(&mut rig, &mut measured).expect("sampled");
}

/// Every process's history, taken afresh at the full count over
/// [`AFRESH`] samples: each ring stores exactly the columns whose values
/// moved, and the heap the histories free is those columns, their entries
/// and the spares kept from processes that ended meanwhile.
fn rings_taken_afresh(rig: &mut Rig, shape: HistoryShape) -> io::Result<()> {
    let mut fresh = ProcessHistories::new(shape);
    for _ in 1..AFRESH {
        rig.step(&mut fresh)?;
    }
    let mut rings = 0;
    let mut kinds = [0_usize; 2];
    let (running, _) = rig.sample(&mut fresh, false, &mut |processes, histories| {
        for process in processes {
            let points = histories.of(process.id());
            assert!(points.is_some(), "process {:?} has a ring", process.id());
            let (bytes, expected) =
                points.map_or((0, 0), |points| (points.bytes(), ring_taken(points)));
            assert_eq!(bytes, expected, "the ring of {:?}", process.id());
            rings += bytes;
            if expected == 0 {
                kinds[0] += 1;
            } else if expected == CPU_COLUMN {
                kinds[1] += 1;
            }
        }
    })?;
    assert!(
        kinds.iter().all(|&count| count > 0),
        "rings storing nothing and rings storing their CPU alone both checked: {kinds:?}"
    );
    let before = heap::live();
    drop(fresh);
    let freed = before - heap::live();
    eprintln!(
        "{running} processes ({} storing nothing, {} their CPU alone): \
         {} bytes of history each, {:.2} MiB in all, {rings} bytes of it rings",
        kinds[0],
        kinds[1],
        freed / running,
        heap::mib(freed)
    );
    assert!(
        running >= PROCESSES,
        "the churn runs its {PROCESSES} processes: {running}"
    );
    assert!(
        (rings..=rings + running * ENTRY_MOST + SPARES_MOST).contains(&freed),
        "the histories of {running} processes freed {freed} bytes: their rings, {rings} \
         bytes, at most {ENTRY_MOST} bytes of entry each, and the spare columns of those \
         that ended while they were taken, at most {SPARES_MOST}"
    );
    Ok(())
}

/// Dozens start and as many end on every sample: those starting take the
/// rings of those that ended, and the histories hold no more. The first
/// sample on which processes end grows the list the ended give their rings
/// back through, once. A kernel thread whose readings never move stores
/// nothing, after many points.
fn steady_churn_allocates_nothing(
    rig: &mut Rig,
    measured: &mut ProcessHistories,
) -> io::Result<()> {
    rig.step(measured)?;
    let held = measured.columns_held();
    for _ in 0..STEADY {
        let (_, cost) = rig.step(measured)?;
        assert!(cost <= 0, "a steady update allocated {cost} bytes");
    }
    assert!(
        measured.columns_held() <= held,
        "the columns held grew from {held} to {}",
        measured.columns_held()
    );
    let mut kernel_threads = 0;
    rig.sample(measured, false, &mut |processes, histories| {
        let kernel = processes
            .iter()
            .filter(|process| process.stat().kernel_thread);
        for process in kernel {
            let points = histories.of(process.id());
            assert!(
                points.is_some_and(|points| points.len() > 1),
                "the kernel thread {:?} has points",
                process.id()
            );
            let bytes = points.map_or(0, Points::bytes);
            assert_eq!(bytes, 0, "the ring of {:?}", process.id());
            kernel_threads += 1;
        }
    })?;
    assert!(kernel_threads > 0, "kernel threads' rings checked");
    Ok(())
}

/// Hundreds end at once: their rings are freed, all but the columns kept
/// as spares, less the room the lists of spares grow by to take them.
fn ended_rings_are_freed(rig: &mut Rig, measured: &mut ProcessHistories) -> io::Result<()> {
    let root = rig.churn.path().to_owned();
    let ending = newest(&root, ENDED)?;
    let mut ended_rings = 0;
    for &pid in &ending {
        let points = measured.of((pid, start_of(&root, pid)?));
        assert!(points.is_some(), "process {pid} has a ring");
        ended_rings += points.map_or(0, Points::bytes);
    }
    for pid in &ending {
        std::fs::remove_dir_all(root.join(format!("proc/{pid}")))?;
    }
    let (running, cost) = rig.sample(measured, true, &mut |_, _| {})?;
    let freed = usize::try_from(-cost).unwrap_or(0);
    assert!(
        measured.columns_held() <= COLUMNS * running + SPARE_KINDS * SPARE_COLUMNS,
        "{} columns held for {running} processes",
        measured.columns_held()
    );
    assert!(
        (ended_rings.saturating_sub(SPARES_MOST + SPARE_LISTS_MOST)..=ended_rings).contains(&freed),
        "{ENDED} processes ended, holding {ended_rings} bytes of rings, and {freed} bytes \
         were freed: all but the spares, at most {SPARES_MOST} bytes, and the room their \
         lists grew by, at most {SPARE_LISTS_MOST}"
    );
    Ok(())
}

/// The `count` newest processes under `root`'s `/proc`: the churn's
/// latest, which it ends last, so it ends none of these itself.
fn newest(root: &Path, count: usize) -> io::Result<Vec<u32>> {
    let mut pids: Vec<u32> = std::fs::read_dir(root.join("proc"))?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    Ok(pids.into_iter().rev().take(count).collect())
}

/// When process `pid` under `root`'s `/proc` started, in clock ticks after
/// boot: the second half of its identity ([`Process::id`]), field 22 of
/// its `stat`.
fn start_of(root: &Path, pid: u32) -> io::Result<u64> {
    let stat = std::fs::read_to_string(root.join(format!("proc/{pid}/stat")))?;
    // Fields from the third, the state, on.
    stat.rsplit_once(") ")
        .and_then(|(_, fields)| fields.split_ascii_whitespace().nth(22 - 3)?.parse().ok())
        .ok_or_else(|| io::Error::other(format!("no start time in {pid}'s stat")))
}
