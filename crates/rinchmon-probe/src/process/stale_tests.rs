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
        wait: Duration::from_secs(10),
        reread_percent: 50,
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
    // Read as soon as found: this is about the cost, not the wait.
    let plan = MemoryPlan {
        bytes_per_sample: 2 << 20,
        wait: Duration::ZERO,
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

#[test]
fn a_process_is_first_read_once_it_has_run_for_the_wait() {
    let (dir, source) = scratch();
    readable(&dir, 10, 1_024);
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    // Running at the first sample: read at once, its age unknown.
    let processes = reader.sample(start, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, start, &plan(4)), [10]);
    // One that starts while sampling waits ten seconds from when a sample
    // first found it, however big it is.
    readable(&dir, 11, 1 << 20);
    let found = start + Duration::from_secs(1);
    for second in 0..10 {
        let at = found + Duration::from_secs(second);
        let processes = reader.sample(at, &Reads::default()).expect("lists");
        assert_eq!(
            stale(processes, at, &plan(4)),
            [10],
            "{second} s after it was found"
        );
    }
    let at = found + Duration::from_secs(10);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, at, &plan(4)), [11, 10]);
}

#[test]
fn new_processes_cannot_starve_reading_again() {
    let (dir, source) = scratch();
    // Three read processes, all out of date by the time the new ones come.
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
    // A backlog of big new processes, each a sample's whole budget, waited
    // for and unread.
    for pid in 100..140 {
        readable(&dir, pid, 1 << 20);
    }
    let plan = MemoryPlan {
        bytes_per_sample: 1 << 30,
        ..plan(4)
    };
    let found = start + Duration::from_secs(1);
    reader.sample(found, &Reads::default()).expect("lists");
    let at = found + Duration::from_secs(60);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    let (mut credit, mut scratch, mut chosen) = (0, Vec::new(), Vec::new());
    stale_memory(processes, at, &plan, &mut credit, &mut scratch, &mut chosen);
    // Half the four reads go to the old ones, and before the new: a new
    // one's cost cannot use up what theirs needs. The first new one spends
    // the sample's budget, so the fourth waits.
    assert_eq!(chosen.len(), 3, "{chosen:?}");
    assert!(
        chosen[..2].iter().all(|pid| [10, 11, 12].contains(pid)),
        "{chosen:?}"
    );
    assert!(chosen[2] >= 100, "{chosen:?}");
    // Over the next sample, with the credit spent, the old ones still come
    // first.
    stale_memory(processes, at, &plan, &mut credit, &mut scratch, &mut chosen);
    assert!(
        chosen.first().is_none_or(|pid| [10, 11, 12].contains(pid)),
        "{chosen:?}"
    );
    // With no new processes waiting, reading again takes every read.
    let waiting = MemoryPlan {
        wait: Duration::from_secs(3_600),
        ..plan
    };
    stale_memory(
        processes,
        at,
        &waiting,
        &mut (1 << 40),
        &mut scratch,
        &mut chosen,
    );
    assert_eq!(chosen.len(), 3, "{chosen:?}");
}
