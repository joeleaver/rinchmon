//! History rings kept as columns: a column is stored only when a process
//! has more than a run of one value to put in it, and a ring reads back
//! what it was given.

use std::time::{Duration, Instant};

use super::super::column::{Column, Place};
use super::super::{HistoryShape, Part, ProcessHistories, ProcessReader, Reads};
use crate::test_support::{FakeProcess, fake_process, scratch, write};

const POINTS: usize = 4;

fn histories() -> ProcessHistories {
    ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: POINTS,
    })
}

/// Samples the processes under the scratch directory at `at`, reading the
/// proportional memory when `memory`, and updates `histories`.
fn step(reader: &mut ProcessReader, histories: &mut ProcessHistories, at: Instant, memory: bool) {
    let reads = Reads {
        io: true,
        memory: memory.then_some(Part::ALL),
        ..Reads::default()
    };
    let processes = reader.sample(at, &reads).expect("lists");
    histories.update(processes, at);
}

fn kernel_thread(pid: u32) -> FakeProcess<'static> {
    FakeProcess {
        pid,
        ppid: 2,
        comm: "kworker/0:1",
        kernel_thread: true,
        ..FakeProcess::default()
    }
}

#[test]
fn a_sleeping_kernel_threads_ring_stores_nothing_and_reads_back_as_given() {
    let (dir, source) = scratch();
    // No `io` file: its I/O cannot be read, as without privilege.
    fake_process(&dir, &kernel_thread(10));
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    // Its memory is read from the third sample on, as a part of the
    // processes is on each: unknown, then none.
    for second in 0..6_u64 {
        let at = start + Duration::from_secs(second);
        step(&mut reader, &mut histories, at, second >= 3);
    }
    let points = histories.of((10, 1_000)).expect("running");
    assert_eq!(points.bytes(), 0, "every column stands for a run");
    assert!(points.iter().all(|point| point.using == 0.0), "no CPU used");
    let read: Vec<(f32, u32)> = points.iter().map(|p| (p.ram, p.threads)).collect();
    assert!(read[0].0.is_nan(), "unknown before it was read: {read:?}");
    assert_eq!(&read[1..], [(0.0, 1); 3], "none once read, and one thread");
    assert!(points.iter().all(|point| point.read.is_nan()));
}

/// The history of a kernel thread whose I/O can be read (by root or a
/// tracer), having read `read[n]` bytes by its `n`th sample.
fn kernel_thread_reading(read: &[u64]) -> Vec<f32> {
    let (dir, source) = scratch();
    fake_process(&dir, &kernel_thread(10));
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    for (second, bytes) in (0..).zip(read) {
        let text = format!("rchar: 0\nwchar: 0\nread_bytes: {bytes}\nwrite_bytes: 0\n");
        write(&dir, "proc/10/io", &text);
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
            true,
        );
    }
    let points = histories.of((10, 1_000)).expect("running");
    let pairs = POINTS * size_of::<[f32; 2]>();
    let stored = points.bytes();
    assert!(stored == 0 || stored == pairs, "its I/O alone: {stored}");
    let rates: Vec<f32> = points.iter().map(|point| point.read).collect();
    assert_eq!(stored == pairs, read_varies(&rates), "{rates:?}");
    rates
}

/// Whether `rates` hold more than one value.
fn read_varies(rates: &[f32]) -> bool {
    rates
        .windows(2)
        .any(|pair| pair[0].to_bits() != pair[1].to_bits())
}

#[test]
fn a_kernel_threads_io_is_stored_once_it_changes() {
    assert_eq!(
        kernel_thread_reading(&[0, 4_096, 12_288]),
        [4_096.0, 8_192.0]
    );
}

#[test]
fn io_at_a_steady_rate_stands_for_a_run() {
    assert_eq!(
        kernel_thread_reading(&[0, 4_096, 8_192, 12_288]),
        [4_096.0; 3]
    );
}

#[test]
fn a_process_using_cpu_stores_its_cpu_alone() {
    let (dir, source) = scratch();
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    // No `smaps_rollup` and no `io`, one thread throughout: its CPU is all
    // that moves, a tick more on each sample.
    for second in 0..4_u64 {
        let ticks = second * (second + 1) / 2;
        fake_process(
            &dir,
            &FakeProcess {
                pid: 10,
                cpu_ticks: ticks,
                ..FakeProcess::default()
            },
        );
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
            true,
        );
    }
    let points = histories.of((10, 1_000)).expect("running");
    assert_eq!(points.bytes(), POINTS * size_of::<f32>(), "its CPU alone");
    let ticks =
        f32::from(u16::try_from(super::super::clock_ticks_per_second()).expect("a hundred or so"));
    let using: Vec<f32> = points.iter().map(|point| point.using).collect();
    assert_eq!(using, [1.0 / ticks, 2.0 / ticks, 3.0 / ticks]);
    assert!(points.iter().all(|point| point.threads == 1));
}

#[test]
fn a_kernel_thread_that_breaks_its_run_is_stored_from_then() {
    let (dir, source) = scratch();
    fake_process(&dir, &kernel_thread(10));
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    // Six points through a ring of four, the run broken at the fifth.
    for second in 0..7_u32 {
        let threads = if second >= 5 { 2 } else { 1 };
        fake_process(
            &dir,
            &FakeProcess {
                threads,
                ..kernel_thread(10)
            },
        );
        let at = start + Duration::from_secs(second.into());
        step(&mut reader, &mut histories, at, true);
    }
    let points = histories.of((10, 1_000)).expect("running");
    let threads: Vec<u32> = points.iter().map(|point| point.threads).collect();
    assert_eq!(threads, [1, 1, 2, 2]);
}

#[test]
fn a_sleeping_process_whose_memory_and_io_cannot_be_read_stores_nothing() {
    let (dir, source) = scratch();
    // No `smaps_rollup` and no `io`: another user's process, unprivileged.
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    for second in 0..3_u64 {
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
            true,
        );
    }
    let points = histories.of((10, 1_000)).expect("running");
    assert_eq!(
        points.bytes(),
        0,
        "nothing: its CPU (none) and its one thread stand for runs"
    );
    assert!(points.iter().all(|p| p.ram.is_nan() && p.read.is_nan()));
    assert!(points.iter().all(|point| point.threads == 1));
}

#[test]
fn a_run_broken_after_the_ring_wrapped_keeps_the_points_it_held() {
    let mut spares = Vec::new();
    let mut column = Column::Unknown;
    let size = 3;
    let values = [
        [f32::NAN; 2],
        [f32::NAN; 2],
        [0.0, 0.0],
        [0.0, 0.0],
        [5.0, 0.0],
    ];
    let mut len = 0;
    for (pushed, value) in values.into_iter().enumerate() {
        let place = Place {
            size,
            len,
            pushed: pushed as u64,
        };
        column.push(value, place, &mut spares);
        len = (len + 1).min(size);
    }
    let Column::Stored(stored) = &column else {
        panic!("a broken run is stored: {column:?}");
    };
    // Slots 2, 0, 1 hold the points given 2nd, 3rd and 4th.
    assert_eq!(stored[2], [0.0, 0.0]);
    assert_eq!(stored[0], [0.0, 0.0]);
    assert_eq!(stored[1], [5.0, 0.0]);
}

#[test]
fn a_value_that_becomes_unknown_breaks_its_run() {
    let mut spares = Vec::new();
    let mut column = Column::Unknown;
    let size = 4;
    let values = [[5.0, 0.0], [5.0, 0.0], [f32::NAN; 2]];
    for (pushed, value) in values.into_iter().enumerate() {
        let place = Place {
            size,
            len: pushed.min(size),
            pushed: pushed as u64,
        };
        column.push(value, place, &mut spares);
    }
    assert!(
        matches!(column, Column::Stored(_)),
        "memory that stops being readable is stored: {column:?}"
    );
    // Compared bit for bit, so that an unknown point (NaN) counts.
    let bits = |[a, b]: [f32; 2]| [a.to_bits(), b.to_bits()];
    let read: Vec<[u32; 2]> = (0..3_u8)
        .map(|index| bits(column.at(u64::from(index), usize::from(index))))
        .collect();
    assert_eq!(read, values.map(bits));
}
