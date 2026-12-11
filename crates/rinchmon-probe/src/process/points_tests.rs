//! History rings kept as columns: a column is stored only when a process
//! has something to put in it, and a ring reads back what it was given.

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
fn a_kernel_threads_ring_is_its_cpu_alone_and_reads_back_as_given() {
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
    assert_eq!(points.bytes(), POINTS * size_of::<f32>(), "its CPU alone");
    let read: Vec<(f32, u32)> = points.iter().map(|p| (p.ram, p.threads)).collect();
    assert!(read[0].0.is_nan(), "unknown before it was read: {read:?}");
    assert_eq!(&read[1..], [(0.0, 1); 3], "none once read, and one thread");
    assert!(points.iter().all(|point| point.read.is_nan()));
}

#[test]
fn a_kernel_threads_io_is_stored_when_it_can_be_read() {
    let (dir, source) = scratch();
    fake_process(&dir, &kernel_thread(10));
    let io = |read: u64| {
        let text = format!("rchar: 0\nwchar: 0\nread_bytes: {read}\nwrite_bytes: 0\n");
        write(&dir, "proc/10/io", &text);
    };
    io(0);
    let mut reader = ProcessReader::new(&source);
    let mut histories = histories();
    let start = Instant::now();
    for second in 0..3_u64 {
        io(second * 4_096);
        step(
            &mut reader,
            &mut histories,
            start + Duration::from_secs(second),
            true,
        );
    }
    let points = histories.of((10, 1_000)).expect("running");
    let pairs = POINTS * size_of::<[f32; 2]>();
    assert_eq!(points.bytes(), POINTS * size_of::<f32>() + pairs);
    let read: Vec<f32> = points.iter().map(|point| point.read).collect();
    assert_eq!(read, [4_096.0, 4_096.0]);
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
fn a_process_whose_memory_and_io_cannot_be_read_stores_neither() {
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
    let threads = POINTS * size_of::<u32>();
    assert_eq!(points.bytes(), POINTS * size_of::<f32>() + threads);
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
        column.push(value, place, &mut spares, true);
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
