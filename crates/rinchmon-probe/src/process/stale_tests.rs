use std::time::{Duration, Instant};

use super::*;
use crate::process::{ProcessReader, Reads};
use crate::test_support::{FakeProcess, fake_process, scratch, write};

/// Writes a `smaps_rollup` for `pid` saying it holds `rss_kib`.
fn rollup(dir: &tempfile::TempDir, pid: u32, rss_kib: u64) {
    write(
        dir,
        &format!("proc/{pid}/smaps_rollup"),
        &format!("Rss: {rss_kib} kB\nPss: {} kB\n", rss_kib / 2),
    );
}

pub(super) fn plan(per_sample: usize) -> MemoryPlan {
    MemoryPlan {
        per_sample,
        bytes_per_sample: u64::MAX,
        moved_bytes: 1 << 20,
        moved_percent: 10,
        max_age: Duration::from_secs(60),
        wait: Duration::from_secs(10),
        shown_max_age: Duration::from_secs(10),
        reread_percent: 50,
    }
}

pub(super) fn stale(processes: &[Box<Process>], at: Instant, plan: &MemoryPlan) -> Vec<u32> {
    let mut out = Vec::new();
    stale_memory(
        processes,
        &[],
        at,
        plan,
        &mut MemoryCredit::default(),
        &mut Vec::new(),
        &mut out,
    );
    out
}

/// A process of `rss_kib` with its `smaps_rollup`, so a read of it succeeds.
pub(super) fn readable(dir: &tempfile::TempDir, pid: u32, rss_kib: u64) {
    fake_process(
        dir,
        &FakeProcess {
            pid,
            rss_kib,
            ..FakeProcess::default()
        },
    );
    rollup(dir, pid, rss_kib);
}

#[test]
fn the_biggest_unread_come_first_and_kernel_threads_never() {
    let (dir, source) = scratch();
    for (pid, rss_kib) in [(10, 1_024), (11, 8_192), (12, 4_096), (13, 2_048)] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                rss_kib,
                ..FakeProcess::default()
            },
        );
    }
    fake_process(
        &dir,
        &FakeProcess {
            pid: 2,
            kernel_thread: true,
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let at = Instant::now();
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, at, &plan(3)), [11, 12, 13]);
    assert_eq!(stale(processes, at, &plan(10)), [11, 12, 13, 10]);
}

#[test]
fn read_again_when_resident_memory_moves_or_the_read_is_old() {
    let (dir, source) = scratch();
    let small = FakeProcess {
        pid: 20,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    let large = FakeProcess {
        pid: 21,
        rss_kib: 65_536,
        ..FakeProcess::default()
    };
    for process in [small, large] {
        fake_process(&dir, &process);
        rollup(&dir, process.pid, process.rss_kib);
    }
    let mut reader = ProcessReader::new(&source);
    let at = Instant::now();
    let reads = Reads {
        memory_of: &[20, 21],
        ..Reads::default()
    };
    reader.sample(at, &reads).expect("lists");
    // The small one grows by 1.5 MiB, past the 1 MiB floor; the large one
    // by 3 MiB, under its 10 %.
    fake_process(
        &dir,
        &FakeProcess {
            rss_kib: 5_632,
            ..small
        },
    );
    fake_process(
        &dir,
        &FakeProcess {
            rss_kib: 68_608,
            ..large
        },
    );
    let later = at + Duration::from_secs(1);
    let processes = reader.sample(later, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, later, &plan(8)), [20]);
    let old = at + Duration::from_secs(60);
    let processes = reader.sample(old, &Reads::default()).expect("lists");
    assert_eq!(
        stale(processes, old, &plan(8)),
        [20, 21],
        "moved before old"
    );
}

#[test]
fn a_failed_read_is_tried_again_only_when_old() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 30,
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let at = Instant::now();
    let reads = Reads {
        memory_of: &[30],
        ..Reads::default()
    };
    let processes = reader.sample(at, &reads).expect("lists");
    assert!(processes[0].memory().is_some_and(|(_, read)| read.is_err()));
    assert_eq!(stale(processes, at, &plan(8)), [0_u32; 0]);
    // On screen, where a read that worked is out of date after ten
    // seconds, a failed one still waits the minute.
    let mut on_screen = Vec::new();
    stale_memory(
        processes,
        &[30],
        at + Duration::from_secs(30),
        &plan(8),
        &mut MemoryCredit::default(),
        &mut Vec::new(),
        &mut on_screen,
    );
    assert_eq!(on_screen, [0_u32; 0]);
    let old = at + Duration::from_secs(61);
    assert_eq!(stale(processes, old, &plan(8)), [30]);
}

#[test]
fn moving_is_measured_against_stat_at_the_read_not_the_rollup() {
    let (dir, source) = scratch();
    // `stat` says 40 MiB where `smaps_rollup` counts 20: the kernel's
    // per-CPU counters, summed approximately for `stat`.
    let process = FakeProcess {
        pid: 10,
        rss_kib: 40 << 10,
        ..FakeProcess::default()
    };
    fake_process(&dir, &process);
    rollup(&dir, 10, 20 << 10);
    let mut reader = ProcessReader::new(&source);
    let at = Instant::now();
    let reads = Reads {
        memory_of: &[10],
        ..Reads::default()
    };
    reader.sample(at, &reads).expect("lists");
    // Read, and nothing has moved: not out of date, however far apart the
    // two figures are.
    let at = at + Duration::from_secs(1);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, at, &plan(4)), Vec::<u32>::new());
    // `stat` moving by more than the plan allows is.
    fake_process(
        &dir,
        &FakeProcess {
            rss_kib: 46 << 10,
            ..process
        },
    );
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, at, &plan(4)), [10]);
}

#[test]
fn processes_on_screen_are_read_again_sooner_and_first() {
    let (dir, source) = scratch();
    for pid in [10, 11, 12] {
        readable(&dir, pid, 1_024);
    }
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    let reads = Reads {
        memory_of: &[10, 11, 12],
        ..Reads::default()
    };
    reader.sample(start, &reads).expect("lists");
    let plan = MemoryPlan {
        per_sample: 1,
        ..plan(1)
    };
    // Nothing on screen is out of date before ten seconds, unless it moved.
    let at = start + Duration::from_secs(9);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    let mut chosen = Vec::new();
    let mut choose = |processes: &[Box<Process>], at: Instant, on_screen: &[u32]| {
        stale_memory(
            processes,
            on_screen,
            at,
            &plan,
            &mut MemoryCredit::default(),
            &mut Vec::new(),
            &mut chosen,
        );
        chosen.clone()
    };
    assert_eq!(choose(processes, at, &[11]), Vec::<u32>::new());
    // At ten seconds it is, while those off screen wait for the minute.
    let at = start + Duration::from_secs(10);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(choose(processes, at, &[11]), [11]);
    assert_eq!(choose(processes, at, &[]), Vec::<u32>::new());
    // Past the minute every one is old, and the one on screen goes first,
    // though the others are older: 12 was read again at ten seconds.
    let again = Reads {
        memory_of: &[12],
        ..Reads::default()
    };
    reader.sample(at, &again).expect("lists");
    let at = start + Duration::from_secs(75);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    let oldest = choose(processes, at, &[]);
    assert!(oldest == [10] || oldest == [11], "{oldest:?}");
    assert_eq!(choose(processes, at, &[12]), [12]);
    // One on screen that moved is read before one off screen that moved
    // further.
    for (pid, rss_kib) in [(10, 8_192), (11, 65_536)] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                rss_kib,
                ..FakeProcess::default()
            },
        );
    }
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(choose(processes, at, &[]), [11]);
    assert_eq!(choose(processes, at, &[10]), [10]);
}
