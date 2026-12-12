use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::test_support::{copy_fixture, fixture};

/// The captured process: its pid and start time.
const OWN: (u32, u64) = (1_700_532, 25_678_616);
/// The documentation's service, kernel thread and zombie.
const SERVER: (u32, u64) = (5_000, 1_234);
const KERNEL_THREAD: (u32, u64) = (4_242, 50);
const ZOMBIE: (u32, u64) = (6_000, 2_000);

fn read(source: &Source, process: (u32, u64), sections: &[Section]) -> Detail {
    let mut reader = DetailReader::new(source);
    let mut detail = Detail::default();
    for &section in sections {
        reader.read(process, section, &mut detail, Instant::now());
    }
    detail
}

#[test]
fn a_section_reads_its_own_files_and_the_cgroup_only() {
    let detail = read(&fixture("detail-own-process"), OWN, &[Section::Memory]);
    assert_eq!(detail.process, Some(OWN));
    assert!(!detail.kernel_thread);
    assert_eq!(detail.status.gap, None);
    assert_eq!(detail.status.value.rss_anon, 6_000 * 1024);
    assert_eq!(detail.rollup.gap, None);
    assert_eq!(detail.mappings.gap, None);
    assert!(detail.mappings.value.group_count > 0);
    let cgroup = detail.cgroup.get().unwrap();
    assert_eq!(cgroup.hierarchy, Some(CgroupHierarchy::Unified));
    assert!(
        cgroup
            .path
            .ends_with("app-com.anthropic.Claude-1507891.scope")
    );
    for gap in [
        detail.files.gap,
        detail.threads.gap,
        detail.environment.gap,
        detail.limits.gap,
    ] {
        assert_eq!(gap, Some(Gap::NotRead));
    }
}

#[test]
fn every_section_reads_and_earlier_ones_are_kept() {
    let detail = read(
        &fixture("detail-own-process"),
        OWN,
        &[
            Section::Files,
            Section::Threads,
            Section::Environment,
            Section::Limits,
            Section::History,
        ],
    );
    assert_eq!(detail.files.get().unwrap().count, 18);
    assert_eq!(detail.threads.get().unwrap().count, 3);
    let environment = detail.environment.get().unwrap();
    let names: Vec<&str> = environment
        .variables
        .iter()
        .map(|variable| environment.texts.get(variable.name))
        .collect();
    assert_eq!(names, ["FIXTURE", "LANG", "OPTS", "PATH"]);
    assert_eq!(detail.limits.get().unwrap().limits.len(), 16);
    assert_eq!(detail.mappings.gap, Some(Gap::NotRead));
}

#[test]
fn threads_cpu_is_never_measured_across_another_tab() {
    let mut reader = DetailReader::new(&fixture("doc-detail"));
    let mut detail = Detail::default();
    let start = Instant::now();
    let cpus = |detail: &Detail| -> Vec<Option<f64>> {
        let threads = detail.threads.get().expect("threads read");
        threads.threads.iter().map(|thread| thread.cpu).collect()
    };
    reader.read(SERVER, Section::Threads, &mut detail, start);
    reader.read(
        SERVER,
        Section::Threads,
        &mut detail,
        start + Duration::from_secs(1),
    );
    assert!(
        cpus(&detail).iter().all(Option::is_some),
        "shown twice in a row"
    );
    reader.read(
        SERVER,
        Section::Memory,
        &mut detail,
        start + Duration::from_secs(2),
    );
    let later = start + Duration::from_secs(300);
    reader.read(SERVER, Section::Threads, &mut detail, later);
    assert!(
        cpus(&detail).iter().all(Option::is_none),
        "not a 5-minute average"
    );
}

#[test]
fn a_cgroup_v1_process_is_placed_by_systemds_hierarchy() {
    let detail = read(&fixture("doc-detail"), SERVER, &[Section::Limits]);
    let cgroup = detail.cgroup.get().unwrap();
    assert_eq!(cgroup.path, "/system.slice/example.service");
    assert_eq!(cgroup.hierarchy, Some(CgroupHierarchy::SystemdV1));
    let limits = detail.limits.get().unwrap();
    let files = limits
        .limits
        .iter()
        .find(|limit| limits.texts.get(limit.name) == "Max open files")
        .unwrap();
    assert_eq!(
        (files.soft, files.hard),
        (Bound::Value(1024), Bound::Value(4096))
    );
}

#[test]
fn a_kernel_thread_is_marked_and_has_nothing_of_its_own() {
    let detail = read(
        &fixture("doc-detail"),
        KERNEL_THREAD,
        &[Section::Memory, Section::Files, Section::Environment],
    );
    assert!(detail.kernel_thread);
    assert_eq!(detail.mappings.get().unwrap().group_count, 0);
    // The kernel refuses a kernel thread's rollup (ESRCH); the fixture
    // has none.
    assert!(matches!(detail.rollup.gap, Some(Gap::Unavailable(_))));
    assert_eq!(detail.files.get().unwrap().count, 0);
    assert_eq!(detail.environment.get().unwrap().count, 0);
}

#[test]
fn a_process_that_ended_is_ended_everywhere() {
    let source = fixture("doc-detail");
    // A zombie, a pid that now stands for another process, and a pid gone.
    for process in [ZOMBIE, (SERVER.0, SERVER.1 + 1), (31_337, 1)] {
        let detail = read(&source, process, &[Section::Memory]);
        assert!(detail.ended(), "{process:?}");
        assert_eq!(detail.status.gap, Some(Gap::Ended));
        assert_eq!(detail.mappings.gap, Some(Gap::Ended));
        assert_eq!(detail.limits.gap, Some(Gap::Ended));
    }
}

#[test]
fn a_process_ending_after_a_read_marks_what_was_read_ended() {
    let (dir, source) = copy_fixture("doc-detail");
    let mut reader = DetailReader::new(&source);
    let mut detail = Detail::default();
    reader.read(SERVER, Section::Environment, &mut detail, Instant::now());
    assert_eq!(detail.environment.gap, None);
    std::fs::remove_dir_all(dir.path().join("proc/5000")).unwrap();
    reader.read(SERVER, Section::Environment, &mut detail, Instant::now());
    assert_eq!(detail.environment.gap, Some(Gap::Ended));
}

#[test]
fn another_process_starts_with_nothing_read() {
    let mut reader = DetailReader::new(&fixture("doc-detail"));
    let mut detail = Detail::default();
    reader.read(SERVER, Section::Environment, &mut detail, Instant::now());
    reader.read(KERNEL_THREAD, Section::Files, &mut detail, Instant::now());
    assert_eq!(detail.process, Some(KERNEL_THREAD));
    assert_eq!(detail.environment.gap, Some(Gap::NotRead));
    assert_eq!(detail.files.gap, None);
}

#[test]
fn what_the_kernel_refuses_says_why_and_the_rest_is_read() {
    // Root reads any file whatever its mode, so it cannot be refused one,
    // as another user's process's are refused to anyone else.
    if std::fs::metadata("/proc/self").is_ok_and(|me| me.uid() == 0) {
        eprintln!("skipped: run as root, which no file mode refuses");
        return;
    }
    let (dir, source) = copy_fixture("doc-detail");
    let process = dir.path().join("proc/5000");
    for name in ["environ", "smaps", "smaps_rollup", "fd"] {
        std::fs::set_permissions(process.join(name), std::fs::Permissions::from_mode(0o000))
            .unwrap();
    }
    let detail = read(
        &source,
        SERVER,
        &[Section::Memory, Section::Files, Section::Environment],
    );
    let denied = Some(Gap::Unavailable(Unavailable::Unreadable(
        ErrorKind::PermissionDenied,
    )));
    assert_eq!(detail.environment.gap, denied);
    assert_eq!(detail.mappings.gap, denied);
    assert_eq!(detail.rollup.gap, denied);
    assert_eq!(detail.files.gap, denied);
    // `status` is anyone's to read.
    assert_eq!(detail.status.gap, None);
    assert_eq!(detail.status.value.swap, 512 * 1024);
    std::fs::set_permissions(process.join("fd"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_malformed_file_says_where() {
    let (dir, source) = copy_fixture("doc-detail");
    std::fs::write(dir.path().join("proc/5000/limits"), "nonsense\n").unwrap();
    let detail = read(&source, SERVER, &[Section::Limits]);
    assert_eq!(
        detail.limits.gap,
        Some(Gap::Unavailable(Unavailable::Malformed { line: 1 }))
    );
}

#[test]
fn reads_are_paced_by_what_they_cost() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    // A cheap read comes again at the interval.
    assert_eq!(
        next_due(start, Duration::from_millis(5), second),
        start + second
    );
    // A dear one waits fifty times what it took.
    assert_eq!(
        next_due(start, Duration::from_millis(100), second),
        start + Duration::from_secs(5)
    );
}

#[test]
fn a_watcher_reads_what_it_is_asked_until_dropped() {
    let (sender, received) = mpsc::channel();
    let watcher = Watcher::start(
        &fixture("doc-detail"),
        Duration::from_secs(3600),
        move |detail| {
            let _sent = sender.send(detail.clone());
        },
    )
    .unwrap();
    let wait = || received.recv_timeout(Duration::from_secs(10)).unwrap();
    // Nothing is read until a process is named.
    assert!(received.recv_timeout(Duration::from_millis(50)).is_err());
    watcher.watch(Some(SERVER), Section::Environment);
    let first = wait();
    assert_eq!(first.process, Some(SERVER));
    assert_eq!(first.environment.get().unwrap().count, 3);
    // A new section is read at once, though the next read is an hour away.
    watcher.watch(Some(SERVER), Section::Limits);
    let second = wait();
    assert_eq!(second.limits.gap, None);
    assert_eq!(second.environment.gap, None, "the environment is kept");
    // Asking again for the same changes nothing; none stops the reads.
    watcher.watch(Some(SERVER), Section::Limits);
    watcher.watch(None, Section::Limits);
    assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
    drop(watcher);
    assert!(matches!(
        received.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
}
