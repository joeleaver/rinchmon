use std::time::Duration;

use super::*;
use crate::test_support::{copy_fixture, fixture, scratch};

/// The threads as (tid, name, state, CPU).
fn listed(threads: &Threads) -> Vec<(u32, &str, ProcessState, Option<f64>)> {
    threads
        .threads
        .iter()
        .map(|thread| {
            (
                thread.tid,
                threads.texts.get(thread.name),
                thread.state,
                thread.cpu,
            )
        })
        .collect()
}

#[test]
fn a_first_read_names_each_thread_without_its_cpu() {
    let mut reader = ThreadReader::new(100);
    let mut threads = Threads::default();
    reader
        .read(
            &fixture("detail-own-process"),
            1_700_532,
            Instant::now(),
            &mut threads,
        )
        .unwrap();
    assert_eq!(threads.count, 3);
    assert_eq!(
        listed(&threads),
        [
            (1_700_532, "python3", ProcessState::Sleeping, None),
            (1_700_534, "spinner", ProcessState::Running, None),
            (1_700_535, "idler", ProcessState::Sleeping, None),
        ]
    );
}

#[test]
fn a_second_read_gives_each_threads_cpu_busiest_first() {
    let (dir, source) = copy_fixture("doc-detail");
    let mut reader = ThreadReader::new(100);
    let mut threads = Threads::default();
    let start = Instant::now();
    reader.read(&source, 5_000, start, &mut threads).unwrap();
    // Over two seconds the worker runs 300 ticks more (1.5 CPUs), the main
    // thread 20 (0.1), and a new thread starts.
    let stat_line = |pid: u32, comm: &str, ticks: u64| {
        let base = std::fs::read_to_string(source.proc_path("5000/task/5000/stat")).unwrap();
        let mut fields: Vec<String> = base.split_ascii_whitespace().map(str::to_owned).collect();
        fields[0] = pid.to_string();
        fields[1] = format!("({comm})");
        fields[13] = ticks.to_string();
        fields[14] = "0".to_owned();
        fields.join(" ")
    };
    let write = |relative: &str, text: String| {
        let path = dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("proc/5000/task/5000/stat", stat_line(5_000, "server", 220));
    write(
        "proc/5000/task/5001/stat",
        stat_line(5_001, "worker one", 800),
    );
    write("proc/5000/task/5002/stat", stat_line(5_002, "new", 5));
    reader
        .read(&source, 5_000, start + Duration::from_secs(2), &mut threads)
        .unwrap();
    let cpus: Vec<(u32, Option<f64>)> = threads
        .threads
        .iter()
        .map(|thread| (thread.tid, thread.cpu))
        .collect();
    assert_eq!(
        cpus,
        [(5_001, Some(1.5)), (5_000, Some(0.1)), (5_002, None)]
    );
    assert_eq!(threads.texts.get(threads.threads[0].name), "worker one");
}

#[test]
fn another_process_s_threads_start_afresh() {
    let mut reader = ThreadReader::new(100);
    let mut threads = Threads::default();
    let start = Instant::now();
    let source = fixture("doc-detail");
    reader.read(&source, 5_000, start, &mut threads).unwrap();
    let other = fixture("detail-own-process");
    reader
        .read(
            &other,
            1_700_532,
            start + Duration::from_secs(1),
            &mut threads,
        )
        .unwrap();
    assert!(threads.threads.iter().all(|thread| thread.cpu.is_none()));
}

#[test]
fn only_the_busiest_are_kept_and_all_are_counted() {
    let (dir, source) = scratch();
    let base =
        std::fs::read_to_string(fixture("doc-detail").proc_path("5000/task/5000/stat")).unwrap();
    let write_all = |ticks: &dyn Fn(usize) -> u64| {
        for index in 0..THREADS_KEPT + 10 {
            let tid = 10_000 + index;
            let mut fields: Vec<String> =
                base.split_ascii_whitespace().map(str::to_owned).collect();
            fields[0] = tid.to_string();
            fields[13] = ticks(index).to_string();
            let path = dir.path().join(format!("proc/10000/task/{tid}/stat"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, fields.join(" ")).unwrap();
        }
    };
    write_all(&|_| 0);
    let mut reader = ThreadReader::new(100);
    let mut threads = Threads::default();
    let start = Instant::now();
    reader.read(&source, 10_000, start, &mut threads).unwrap();
    // The last threads are the busiest.
    write_all(&|index| index as u64);
    reader
        .read(
            &source,
            10_000,
            start + Duration::from_secs(1),
            &mut threads,
        )
        .unwrap();
    assert_eq!(threads.count, THREADS_KEPT + 10);
    assert_eq!(threads.threads.len(), THREADS_KEPT);
    assert_eq!(
        threads.threads[0].tid,
        10_000 + u32::try_from(THREADS_KEPT).unwrap() + 9
    );
    assert_eq!(threads.threads[THREADS_KEPT - 1].tid, 10_010);
}

#[test]
fn a_process_that_has_gone_has_no_threads_to_list() {
    let (_dir, source) = scratch();
    let mut threads = Threads::default();
    let error = ThreadReader::new(100)
        .read(&source, 5, Instant::now(), &mut threads)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

#[test]
fn a_thread_that_ends_while_listed_is_not_counted() {
    let (dir, source) = copy_fixture("doc-detail");
    // Listed, but gone before its `stat` is read.
    std::fs::create_dir_all(dir.path().join("proc/5000/task/5002")).unwrap();
    let mut threads = Threads::default();
    ThreadReader::new(100)
        .read(&source, 5_000, Instant::now(), &mut threads)
        .unwrap();
    assert_eq!(threads.count, 2);
    assert_eq!(threads.threads.len(), 2);
}
