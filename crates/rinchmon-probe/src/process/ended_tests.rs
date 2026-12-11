//! A process that ends while it is being read.

use super::*;
use crate::test_support::{FakeProcess, fake_process, scratch};

const CGROUP: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope";

fn pids(processes: &[Process]) -> Vec<u32> {
    processes.iter().map(Process::pid).collect()
}

#[test]
fn a_new_process_that_ends_after_its_stat_is_read_is_left_out() {
    let (dir, source) = scratch();
    for pid in [10, 20] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                ppid: 1,
                cgroup: CGROUP,
                ..FakeProcess::default()
            },
        );
    }
    let mut reader = ProcessReader::new(&source);
    reader.files.end_after_stat = Some(20);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(
        pids(processes),
        [10],
        "the process that ended is shown, in no cgroup"
    );
    assert!(processes[0].cgroup().is_ok_and(|cgroup| cgroup.is_some()));
}

#[test]
fn a_process_read_again_that_ends_after_its_stat_is_left_out_and_listed() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 20,
            ppid: 1,
            cgroup: CGROUP,
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    reader.files.end_after_stat = Some(20);
    let reads = Reads {
        refresh: true,
        ..Reads::default()
    };
    assert_eq!(
        pids(reader.sample(Instant::now(), &reads).expect("lists")),
        []
    );
    assert_eq!(reader.ended(), [(20, 1_000)]);
}

#[test]
fn a_running_process_whose_cgroup_cannot_be_read_is_kept() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 20,
            ppid: 1,
            cgroup: CGROUP,
            ..FakeProcess::default()
        },
    );
    std::fs::remove_file(dir.path().join("proc/20/cgroup")).expect("removed");
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(pids(processes), [20]);
    assert!(processes[0].cgroup().is_err());
}
