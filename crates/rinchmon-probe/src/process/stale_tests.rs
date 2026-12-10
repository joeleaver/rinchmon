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

fn plan(per_sample: usize) -> MemoryPlan {
    MemoryPlan {
        per_sample,
        moved_bytes: 1 << 20,
        moved_percent: 10,
        max_age: Duration::from_secs(60),
    }
}

fn stale(processes: &[Process], at: Instant, plan: &MemoryPlan) -> Vec<u32> {
    let mut out = Vec::new();
    stale_memory(processes, at, plan, &mut Vec::new(), &mut out);
    out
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
    let old = at + Duration::from_secs(61);
    assert_eq!(stale(processes, old, &plan(8)), [30]);
}
