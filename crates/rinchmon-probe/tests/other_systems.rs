//! Processes and apps on systems unlike the one the probe was written on,
//! from fixtures built from the kernel's and systemd's documentation
//! (`proc(5)`, `cgroups(7)`, systemd's "Control Group APIs and Delegation"):
//!
//! - `openrc-no-systemd`: `OpenRC`, no systemd, a kernel built without
//!   scheduler statistics, users root and 1001, and a process that ended
//!   between the listing and the reading of its files.
//! - `systemd-cgroup-v1`: systemd on cgroup v1 alone, user 1001.
//! - `systemd-hybrid`: systemd with cgroup v2 mounted at
//!   `/sys/fs/cgroup/unified` beside v1, user 1002.

use std::path::Path;
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::apps::{App, AppKind, AppTracker, CgroupReads, UnitKind};
use rinchmon_probe::process::{ProcessReader, Reads};

/// Every pid in any of the fixtures, to read the waiting of all of them.
const EVERY_PID: &[u32] = &[
    1, 2, 3, 350, 410, 520, 521, 522, 540, 600, 700, 800, 900, 905, 1000, 1100, 1101,
];

fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

/// Every app's name, kind and pids, after three samples a second apart.
#[cfg(test)] // `expect` is how a test helper reports a broken expectation.
fn apps(source: &Source) -> (Vec<(String, AppKind, Vec<u32>)>, AppTracker) {
    let mut reader = ProcessReader::new(source);
    let mut tracker = AppTracker::new(source, 4).with_desktop_dirs(Vec::new());
    let reads = Reads {
        waiting_of: EVERY_PID,
        refresh: true,
        ..Reads::default()
    };
    let at = Instant::now();
    for second in 0..2 {
        let at = at + Duration::from_secs(second);
        let processes = reader.sample(at, &reads).expect("lists");
        tracker.update(processes, at, CgroupReads::All);
    }
    let processes = reader
        .sample(at + Duration::from_secs(2), &reads)
        .expect("lists");
    tracker.update(processes, at + Duration::from_secs(2), CgroupReads::All);
    let mut apps: Vec<_> = tracker
        .apps()
        .iter()
        .map(|app| (app.name().to_owned(), app.kind(), Vec::new()))
        .collect();
    for (process, node) in processes.iter().zip(tracker.nodes()) {
        apps[node.app].2.push(process.pid());
    }
    (apps, tracker)
}

#[test]
fn without_systemd_processes_are_grouped_by_parent() {
    let source = fixture("openrc-no-systemd");
    let (apps, tracker) = apps(&source);
    assert_eq!(
        apps,
        [
            ("init".to_owned(), AppKind::Processes, vec![1]),
            ("Kernel".to_owned(), AppKind::Kernel, vec![2, 3]),
            (
                "sshd".to_owned(),
                AppKind::Processes,
                vec![410, 520, 521, 522, 540]
            ),
            ("crond".to_owned(), AppKind::Processes, vec![600]),
        ]
    );
    assert!(
        tracker.apps().iter().all(|app| app.units().is_empty()),
        "no units, so no unit's accounting"
    );
}

#[test]
fn a_process_that_ended_mid_read_is_left_out() {
    let source = fixture("openrc-no-systemd");
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let pids: Vec<_> = processes.iter().map(|process| process.pid()).collect();
    assert_eq!(pids, [1, 2, 3, 410, 520, 521, 522, 540, 600]);
    assert_eq!(reader.ended(), [], "never read, so never ended");
}

#[test]
fn each_process_has_its_own_user() {
    let source = fixture("openrc-no-systemd");
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let uid = |pid| {
        processes
            .iter()
            .find(|process| process.pid() == pid)
            .and_then(|process| process.status().ok())
            .map(|status| status.uid)
    };
    assert_eq!(uid(520), Some(0));
    assert_eq!(uid(521), Some(1001));
    assert_eq!(uid(540), Some(1001));
}

#[test]
fn without_schedstat_waiting_is_unavailable() {
    let source = fixture("openrc-no-systemd");
    let mut reader = ProcessReader::new(&source);
    let reads = Reads {
        waiting_of: EVERY_PID,
        ..Reads::default()
    };
    let at = Instant::now();
    reader.sample(at, &reads).expect("lists");
    let processes = reader
        .sample(at + Duration::from_secs(1), &reads)
        .expect("lists");
    for process in processes {
        let load = process.load();
        assert_eq!(load.waiting, None, "pid {}", process.pid());
        assert_eq!(load.io, None, "pid {}", process.pid());
        assert!(load.using.is_some(), "pid {}: from stat", process.pid());
    }
}

#[test]
fn systemd_on_cgroup_v1_names_units_without_their_accounting() {
    let source = fixture("systemd-cgroup-v1");
    let (apps, tracker) = apps(&source);
    let firefox = apps
        .iter()
        .position(|(name, ..)| name == "firefox")
        .expect("an app from systemd's v1 hierarchy");
    assert_eq!(apps[firefox].1, AppKind::Unit(UnitKind::App));
    assert_eq!(apps[firefox].2, [900, 905]);
    assert_eq!(
        tracker.apps()[firefox].cgroup_path(),
        Some(
            "/user.slice/user-1001.slice/user@1001.service/app.slice/app-org.mozilla.firefox-900.scope"
        )
    );
    assert!(
        tracker
            .apps()
            .iter()
            .flat_map(App::units)
            .all(|unit| unit.cgroup().is_none()),
        "no cgroup v2 hierarchy to read"
    );
    assert!(
        tracker.apps()[firefox].totals().ram > 0,
        "totals from the processes"
    );
}

#[test]
fn systemd_hybrid_reads_the_v2_hierarchy_where_it_is_mounted() {
    let source = fixture("systemd-hybrid");
    let (apps, tracker) = apps(&source);
    let terminal = apps
        .iter()
        .position(|(_, _, pids)| pids == &[1100, 1101])
        .expect("the terminal's app");
    assert_eq!(apps[terminal].0, "Terminal");
    let stats = tracker.apps()[terminal].units()[0]
        .cgroup()
        .expect("a v2 cgroup");
    assert_eq!(stats.cpu.map(|cpu| cpu.usage_usec), Ok(4_200_000));
    assert_eq!(stats.cpu_using, Some(0.0), "the counter did not move");
    assert!(
        stats.memory.is_err(),
        "no memory controller on v2: unavailable, not zero"
    );
}
