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
        bytes_per_sample: u64::MAX,
        moved_bytes: 1 << 20,
        moved_percent: 10,
        max_age: Duration::from_secs(60),
    }
}

fn stale(processes: &[Process], at: Instant, plan: &MemoryPlan) -> Vec<u32> {
    let mut out = Vec::new();
    stale_memory(processes, at, plan, &mut 0, &mut Vec::new(), &mut out);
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

/// A process of `rss_kib` with its `smaps_rollup`, so a read of it succeeds.
fn readable(dir: &tempfile::TempDir, pid: u32, rss_kib: u64) {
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
fn a_big_read_is_paid_for_after_it_and_a_newcomer_cannot_delay_it() {
    let (dir, source) = scratch();
    // 8 MiB and 1 MiB, unread; a sample's worth is 2 MiB.
    readable(&dir, 10, 8_192);
    readable(&dir, 11, 1_024);
    let plan = MemoryPlan {
        bytes_per_sample: 2 << 20,
        ..plan(10)
    };
    let mut reader = ProcessReader::new(&source);
    let (mut credit, mut scratch) = (0, Vec::new());
    let (mut chosen, mut at) = (Vec::new(), Instant::now());
    // Each sample reads what the one before chose, as the sampler does.
    let mut sample = |credit: &mut i64| {
        let reads = Reads {
            memory_of: &chosen.clone(),
            ..Reads::default()
        };
        at += Duration::from_secs(1);
        let processes = reader.sample(at, &reads).expect("lists");
        stale_memory(processes, at, &plan, credit, &mut scratch, &mut chosen);
        chosen.clone()
    };
    // The 8 MiB one is chosen at once, though it is four samples' worth,
    // and the small one waits behind it...
    assert_eq!(sample(&mut credit), [10]);
    assert_eq!(credit, -(6 << 20));
    // ...while three samples pay for it. A newcomer arriving meanwhile
    // takes nothing that was saved: there is no saving to lose.
    readable(&dir, 12, 512);
    for _ in 0..3 {
        assert_eq!(sample(&mut credit), Vec::<u32>::new());
    }
    // Then the newcomer, the biggest unread, and the other.
    assert_eq!(sample(&mut credit), [11, 12]);
    // Nothing is left to read, and the credit kept is a sample's worth.
    let mut plenty = i64::MAX - 1;
    assert_eq!(sample(&mut plenty), Vec::<u32>::new());
    assert_eq!(plenty, 2 << 20);
}
