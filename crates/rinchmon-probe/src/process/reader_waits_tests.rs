//! A process's waits: read for the processes asked for, summed over
//! their threads, and spread over samples by part.

use std::time::Duration;

use super::*;
use crate::test_support::{FakeProcess, desktop, fake_process, scratch, write};

const SESSION: u32 = 2_537_086;
const DESKTOP_APP: u32 = 1_507_891;

fn find(processes: &[Box<Process>], pid: u32) -> &Process {
    processes
        .iter()
        .find(|process| process.pid() == pid)
        .unwrap_or_else(|| panic!("process {pid} was read"))
}

#[test]
fn waiting_sums_every_thread() {
    let mut reader = ProcessReader::new(&desktop());
    let reads = Reads {
        waiting_of: &[DESKTOP_APP],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    let app = find(processes, DESKTOP_APP);
    assert_eq!(app.load().waiting, Some(0.0), "the same files twice");
    assert_eq!(app.load().io, None, "delay accounting is off");
    assert_eq!(app.load().using, Some(0.0));
    assert_eq!(
        find(processes, SESSION).load().waiting,
        None,
        "only the processes asked for"
    );
}

#[test]
fn waiting_and_using_as_threads_worth() {
    let (dir, source) = scratch();
    let busy = FakeProcess {
        pid: 300,
        threads: 2,
        ..FakeProcess::default()
    };
    fake_process(&dir, &busy);
    write(&dir, "proc/300/task/300/schedstat", "0 1000000000 1\n");
    write(&dir, "proc/300/task/301/schedstat", "0 0 1\n");
    write(&dir, "proc/sys/kernel/task_delayacct", "0\n");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: &[300],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    // In two seconds: 2 s of CPU (one thread's worth), and the two threads
    // waited 1 s and 2 s for a CPU (one and a half threads' worth).
    let ticks = rustix::param::clock_ticks_per_second() * 2;
    fake_process(
        &dir,
        &FakeProcess {
            cpu_ticks: ticks,
            ..busy
        },
    );
    write(&dir, "proc/300/task/300/schedstat", "0 2000000000 2\n");
    write(&dir, "proc/300/task/301/schedstat", "0 2000000000 2\n");
    let processes = reader
        .sample(at + Duration::from_secs(2), &reads)
        .expect("lists");
    let load = processes[0].load();
    assert_eq!(load.using, Some(1.0));
    assert_eq!(load.waiting, Some(1.5));

    // Waits that cannot be read are unknown, not zero.
    std::fs::remove_dir_all(dir.path().join("proc/300/task")).expect("removed");
    let processes = reader
        .sample(at + Duration::from_secs(3), &reads)
        .expect("lists");
    assert_eq!(processes[0].load().waiting, None);
}

#[test]
fn io_waits_with_delay_accounting_on() {
    let (dir, source) = scratch();
    let process = FakeProcess {
        pid: 300,
        ..FakeProcess::default()
    };
    fake_process(&dir, &process);
    write(&dir, "proc/sys/kernel/task_delayacct", "1\n");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: &[300],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    // Field 42 of `stat`: blocked on I/O for a second.
    let stat_path = dir.path().join("proc/300/stat");
    let stat = std::fs::read_to_string(&stat_path).expect("written");
    let mut fields: Vec<String> = stat.split(' ').map(str::to_owned).collect();
    fields[41] = rustix::param::clock_ticks_per_second().to_string();
    std::fs::write(&stat_path, fields.join(" ")).expect("written");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    assert_eq!(processes[0].load().io, Some(1.0));
}

#[test]
fn delay_accounting_is_read_at_start_and_on_a_refresh() {
    let (dir, source) = scratch();
    write(&dir, "proc/sys/kernel/task_delayacct", "0\n");
    let mut reader = ProcessReader::new(&source);
    assert!(!reader.delay_accounting());
    write(&dir, "proc/sys/kernel/task_delayacct", "1\n");
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert!(!reader.delay_accounting(), "not read on every sample");
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    reader.sample(Instant::now(), &refresh).expect("lists");
    assert!(reader.delay_accounting(), "turned on, it is seen");
}

#[test]
fn waiting_not_asked_for_is_forgotten() {
    let mut reader = ProcessReader::new(&desktop());
    let asked = Reads {
        waiting_of: &[DESKTOP_APP],
        ..Reads::default()
    };
    let at = Instant::now();
    for second in [0, 1] {
        reader
            .sample(at + Duration::from_secs(second), &asked)
            .expect("lists");
    }
    assert!(
        find(reader.processes(), DESKTOP_APP)
            .load()
            .waiting
            .is_some(),
        "known while asked for"
    );
    reader
        .sample(at + Duration::from_secs(2), &Reads::default())
        .expect("lists");
    assert_eq!(
        find(reader.processes(), DESKTOP_APP).load().waiting,
        None,
        "not left standing"
    );
    reader
        .sample(at + Duration::from_secs(3), &asked)
        .expect("lists");
    assert_eq!(
        find(reader.processes(), DESKTOP_APP).load().waiting,
        None,
        "nothing current to take the next read against"
    );
}

#[test]
fn waits_out_of_their_part_keep_their_figure_until_its_turn() {
    let (dir, source) = scratch();
    let process = FakeProcess {
        pid: 300,
        ..FakeProcess::default()
    };
    fake_process(&dir, &process);
    write(&dir, "proc/300/schedstat", "0 0 1\n");
    write(&dir, "proc/sys/kernel/task_delayacct", "0\n");
    let mut reader = ProcessReader::new(&source);
    // Pid 300 is in part 0 of 2, not part 1.
    let reads = |index| Reads {
        waiting_of: &[300],
        waiting: Part { index, of: 2 },
        ..Reads::default()
    };
    let at = Instant::now();
    // Asked for with no figure yet: read out of turn, until it has one.
    reader.sample(at, &reads(1)).expect("lists");
    write(&dir, "proc/300/schedstat", "0 1000000000 2\n");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads(1))
        .expect("lists");
    assert_eq!(processes[0].load().waiting, Some(1.0));

    // Out of turn: the figure stands, and the next read is taken against
    // the counters it came from, over both seconds.
    write(&dir, "proc/300/schedstat", "0 1500000000 3\n");
    let processes = reader
        .sample(at + Duration::from_secs(2), &reads(1))
        .expect("lists");
    assert_eq!(processes[0].load().waiting, Some(1.0), "kept");
    write(&dir, "proc/300/schedstat", "0 2200000000 4\n");
    let processes = reader
        .sample(at + Duration::from_secs(3), &reads(0))
        .expect("lists");
    assert_eq!(
        processes[0].load().waiting,
        Some(0.6),
        "1.2 s waited in 2 s"
    );
}

#[test]
fn a_sleepers_whole_sleep_reported_as_waiting_is_bounded() {
    // The kernel's over-count (see `run_delay`): thread 301, asleep, wakes
    // and reports 143,166 s of run delay in one second. The column shows
    // what two threads can have waited in that second, at most.
    let (dir, source) = scratch();
    let app = FakeProcess {
        pid: 300,
        threads: 2,
        ..FakeProcess::default()
    };
    fake_process(&dir, &app);
    write(&dir, "proc/300/task/300/schedstat", "0 0 1\n");
    write(&dir, "proc/300/task/301/schedstat", "0 0 1\n");
    write(&dir, "proc/sys/kernel/task_delayacct", "0\n");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: &[300],
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    write(&dir, "proc/300/task/300/schedstat", "0 250000000 2\n");
    write(&dir, "proc/300/task/301/schedstat", "0 143166000000000 2\n");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    assert_eq!(find(processes, 300).load().waiting, Some(1.25));
}
