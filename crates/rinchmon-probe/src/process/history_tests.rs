//! Process histories: rings pooled and freed as processes come and go, and
//! points that are exact averages over their spans.

use std::time::{Duration, Instant};

use super::*;
use crate::process::{ProcessReader, Reads, clock_ticks_per_second};
use crate::test_support::{FakeProcess, fake_process, scratch, write};

const CGROUP: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope";

fn process(pid: u32) -> FakeProcess<'static> {
    FakeProcess {
        pid,
        cgroup: CGROUP,
        ..FakeProcess::default()
    }
}

/// Reads the processes under `dir` at `at`, their I/O and every
/// process's proportional memory included, and updates `histories`.
fn step(reader: &mut ProcessReader, histories: &mut ProcessHistories, at: Instant) {
    let reads = Reads {
        io: histories.ends_point_next(),
        memory: Some(super::super::Part::ALL),
        ..Reads::default()
    };
    let processes = reader.sample(at, &reads).expect("lists");
    histories.update(processes, at);
}

fn io(dir: &tempfile::TempDir, pid: u32, read: u64, written: u64) {
    write(
        dir,
        &format!("proc/{pid}/io"),
        &format!("rchar: 0\nwchar: 0\nread_bytes: {read}\nwrite_bytes: {written}\n"),
    );
}

fn smaps(dir: &tempfile::TempDir, pid: u32, pss_kib: u64, swap_kib: u64) {
    write(
        dir,
        &format!("proc/{pid}/smaps_rollup"),
        &format!(
            "00400000-7ffc0000 ---p 00000000 00:00 0 [rollup]\nRss: {pss_kib} kB\n\
             Pss: {pss_kib} kB\nSwap: {swap_kib} kB\nSwapPss: {swap_kib} kB\n"
        ),
    );
}

fn end(dir: &tempfile::TempDir, pid: u32) {
    std::fs::remove_dir_all(dir.path().join(format!("proc/{pid}"))).expect("ended");
}

#[test]
fn the_shape_covers_the_samples_in_at_most_the_points_given() {
    let shape = |samples, most| {
        let shape = HistoryShape::covering(samples, most);
        (shape.samples_per_point, shape.points)
    };
    assert_eq!(shape(600, 200), (3, 200), "ten minutes at 1 s");
    assert_eq!(shape(120, 200), (1, 120), "two minutes: a point a sample");
    assert_eq!(shape(3_600, 200), (18, 200), "an hour");
    assert_eq!(shape(601, 200), (4, 151), "never more points than given");
    assert_eq!(shape(0, 0), (1, 1));
    assert_eq!(HistoryShape::default(), HistoryShape::covering(600, 200));
}

#[test]
fn a_point_is_the_average_over_its_span() {
    let (dir, source) = scratch();
    fake_process(&dir, &process(10));
    io(&dir, 10, 0, 0);
    smaps(&dir, 10, 2_048, 64);
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 2,
        points: 4,
    });
    let start = Instant::now();
    step(&mut reader, &mut histories, start);
    assert!(histories.of((10, 1_000)).is_some_and(Points::is_empty));
    assert_eq!(histories.newest(), Some(start), "the first point starts");

    // Two seconds later: 3 s of CPU in all (1.5 threads' worth), 4 MB
    // read and 1 MB written (2 and 0.5 MB/s), 3 threads, PSS 4 MiB.
    let ticks = clock_ticks_per_second();
    fake_process(
        &dir,
        &FakeProcess {
            cpu_ticks: ticks,
            ..process(10)
        },
    );
    step(&mut reader, &mut histories, start + Duration::from_secs(1));
    fake_process(
        &dir,
        &FakeProcess {
            cpu_ticks: 3 * ticks,
            threads: 3,
            ..process(10)
        },
    );
    io(&dir, 10, 4_000_000, 1_000_000);
    smaps(&dir, 10, 4_096, 128);
    let end_at = start + Duration::from_secs(2);
    step(&mut reader, &mut histories, end_at);
    assert_eq!(histories.newest(), Some(end_at));
    assert_eq!(
        histories.unread((10, 1_000)),
        Unread::default(),
        "its memory and I/O are read"
    );
    let points: Vec<Point> = histories.of((10, 1_000)).expect("running").iter().collect();
    assert_eq!(
        points,
        [Point {
            using: 1.5,
            ram: 4_096.0 * 1_024.0,
            swap: 128.0 * 1_024.0,
            read: 2_000_000.0,
            write: 500_000.0,
            threads: 3,
        }]
    );
}

#[test]
fn what_cannot_be_read_is_not_known() {
    let (dir, source) = scratch();
    // Another user's process: no `io` to read, no `smaps_rollup`.
    fake_process(&dir, &process(10));
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 4,
    });
    let start = Instant::now();
    step(&mut reader, &mut histories, start);
    step(&mut reader, &mut histories, start + Duration::from_secs(1));
    let point = histories
        .of((10, 1_000))
        .and_then(|points| points.iter().next_back())
        .expect("a point");
    assert!(point.using.abs() < f32::EPSILON, "{point:?}");
    assert!(point.read.is_nan() && point.write.is_nan(), "{point:?}");
    assert!(
        point.ram.is_nan() && point.swap.is_nan(),
        "the resident figure does not stand in: {point:?}"
    );
    assert_eq!(point.threads, 1);
    let missing = Some(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
    assert_eq!(
        histories.unread((10, 1_000)),
        Unread {
            memory: missing,
            io: missing,
        },
        "why its memory and I/O are not known"
    );
}

#[test]
fn a_kernel_threads_io_is_read_as_any_processs() {
    let (dir, source) = scratch();
    // The kernel accounts a kernel thread's I/O, and lets it be read as
    // any other process's: root reads it, and anyone else is refused.
    fake_process(
        &dir,
        &FakeProcess {
            kernel_thread: true,
            ..process(10)
        },
    );
    io(&dir, 10, 0, 0);
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 4,
    });
    let start = Instant::now();
    step(&mut reader, &mut histories, start);
    io(&dir, 10, 8_192, 4_096);
    step(&mut reader, &mut histories, start + Duration::from_secs(1));
    let point = histories
        .of((10, 1_000))
        .and_then(|points| points.iter().next_back())
        .expect("a point");
    assert_eq!((point.read, point.write), (8_192.0, 4_096.0));
    assert_eq!(histories.unread((10, 1_000)), Unread::default());
}

#[test]
fn a_ring_keeps_its_newest_points() {
    let (dir, source) = scratch();
    fake_process(&dir, &process(10));
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 3,
    });
    let start = Instant::now();
    for second in 0..6_u32 {
        fake_process(
            &dir,
            &FakeProcess {
                threads: second + 1,
                ..process(10)
            },
        );
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second.into()),
        );
    }
    let points = histories.of((10, 1_000)).expect("running");
    assert_eq!((points.len(), points.capacity()), (3, 3));
    let threads: Vec<u32> = points.iter().map(|point| point.threads).collect();
    assert_eq!(threads, [4, 5, 6], "oldest first");
}

/// Writes `pid` as having used CPU time that grows faster on each
/// `second`: its CPU column is stored from its second point on.
fn busy(dir: &tempfile::TempDir, pid: u32, second: u64) {
    fake_process(
        dir,
        &FakeProcess {
            cpu_ticks: second * (second + 1) / 2,
            ..process(pid)
        },
    );
}

#[test]
fn a_process_that_starts_as_another_ends_takes_its_columns() {
    let (dir, source) = scratch();
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 8,
    });
    let start = Instant::now();
    for second in 0..3 {
        for pid in [10, 20] {
            busy(&dir, pid, second);
        }
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
        );
    }
    assert_eq!(histories.columns_held(), 2, "each one's CPU");

    // 30 starts and 20 ends in the same update; 5, before both by pid,
    // starts too. 20's column goes back, and 5 is handed it once its CPU
    // moves.
    end(&dir, 20);
    for second in 3..6 {
        for pid in [5, 10] {
            busy(&dir, pid, second);
        }
        fake_process(&dir, &process(30));
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
        );
        if second == 3 {
            assert_eq!(histories.columns_held(), 2, "one running, one spare");
            assert!(histories.of((20, 1_000)).is_none(), "ended");
            for pid in [5, 30] {
                let points = histories.of((pid, 1_000)).expect("running");
                assert!(points.is_empty(), "a new process's ring starts empty");
                assert_eq!(points.capacity(), 8);
            }
        }
    }
    assert_eq!(
        histories.columns_held(),
        2,
        "as many columns as moved: 5 took the one 20 gave back, 30 sleeps"
    );
    assert_eq!(histories.of((10, 1_000)).map(Points::len), Some(5), "kept");
    assert_eq!(histories.of((5, 1_000)).map(Points::len), Some(2));
    assert_eq!(histories.of((30, 1_000)).map(Points::bytes), Some(0));
}

#[test]
fn a_pid_taken_by_a_new_process_starts_a_new_history() {
    let (dir, source) = scratch();
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 8,
    });
    let start = Instant::now();
    for second in 0..3 {
        busy(&dir, 10, second);
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
        );
    }
    fake_process(
        &dir,
        &FakeProcess {
            start_ticks: 5_000,
            ..process(10)
        },
    );
    step(&mut reader, &mut histories, start + Duration::from_secs(3));
    assert!(histories.of((10, 1_000)).is_none(), "the old one ended");
    assert!(
        histories.of((10, 5_000)).is_some_and(Points::is_empty),
        "the new one starts empty"
    );
    assert_eq!(histories.columns_held(), 1, "the old column is kept spare");
}

#[test]
fn columns_past_the_spares_are_freed_when_processes_end() {
    let (dir, source) = scratch();
    let many = u32::try_from(SPARE_COLUMNS).expect("small") + 40;
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 8,
    });
    let start = Instant::now();
    for second in 0..3 {
        for pid in 10..10 + many {
            busy(&dir, pid, second);
        }
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
        );
    }
    assert_eq!(
        histories.columns_held(),
        usize::try_from(many).expect("small")
    );
    for pid in 11..10 + many {
        end(&dir, pid);
    }
    step(&mut reader, &mut histories, start + Duration::from_secs(3));
    assert_eq!(
        histories.columns_held(),
        1 + SPARE_COLUMNS,
        "the one running, and the spares"
    );
}

#[test]
fn entries_follow_processes_that_come_and_go_in_any_mix() {
    let (dir, source) = scratch();
    let mut reader = ProcessReader::new(&source);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 4,
    });
    let start = Instant::now();
    // Rounds of pids running: some kept, some ended, some new, before,
    // between and after those kept.
    let rounds: [&[u32]; 5] = [
        &[10, 20, 30],
        &[5, 10, 15, 30, 40],
        &[15, 40],
        &[1, 2, 3, 15, 16, 40, 50],
        &[],
    ];
    let mut seen: Vec<(u32, usize)> = Vec::new();
    for (second, pids) in (0..).zip(rounds) {
        for &(pid, _) in &seen {
            if !pids.contains(&pid) {
                end(&dir, pid);
            }
        }
        for &pid in pids {
            fake_process(&dir, &process(pid));
        }
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
        );
        // A process kept has one more point than it had; a new one none.
        let now: Vec<(u32, usize)> = pids
            .iter()
            .map(|&pid| {
                let points = histories.of((pid, 1_000)).expect("running");
                (pid, points.len())
            })
            .collect();
        for &(pid, len) in &now {
            let before = seen.iter().find(|&&(was, _)| was == pid);
            let expected = before.map_or(0, |&(_, had)| (had + 1).min(4));
            assert_eq!(len, expected, "pid {pid} at round {second}");
        }
        seen = now;
    }
    assert_eq!(histories.columns_held(), 0, "nothing moved, nothing stored");
}
