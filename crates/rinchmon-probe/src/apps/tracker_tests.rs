use std::time::Duration;

use super::*;
use crate::process::{ProcessReader, Reads};
use crate::test_support::{FakeProcess, desktop, fake_process, scratch};

const CLAUDE: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/app-com.anthropic.Claude-1507891.scope";
const KONSOLE: &str =
    "/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.konsole-2574662.scope";

/// The captured processes, read once.
/// 64 KiB in bytes: a whole number of pages on every page size Linux
/// uses, so that a fake process's memory survives `stat`'s count of pages.
const UNIT: u64 = 64 * 1_024;

#[expect(
    clippy::vec_box,
    reason = "processes as the reader gives them, which the tracker takes"
)]
fn captured() -> Vec<Box<Process>> {
    let mut reader = ProcessReader::new(&desktop());
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("the fixture's proc lists")
        .to_vec()
}

fn tracker() -> AppTracker {
    AppTracker::new(&desktop(), 600)
        .with_desktop_dirs(vec![desktop().host_path("/usr/share/applications")])
}

/// The pids of each app's processes, walking its tree depth first.
fn members(tracker: &AppTracker, processes: &[Box<Process>], app: usize) -> Vec<u32> {
    fn walk(nodes: &[Node], processes: &[Box<Process>], at: Option<usize>, out: &mut Vec<u32>) {
        let mut at = at;
        while let Some(index) = at {
            out.push(processes[index].pid());
            walk(nodes, processes, nodes[index].first_child, out);
            at = nodes[index].next_sibling;
        }
    }
    let mut out = Vec::new();
    walk(
        tracker.nodes(),
        processes,
        tracker.apps()[app].first_root(),
        &mut out,
    );
    out
}

fn app_named<'a>(tracker: &'a AppTracker, name: &str) -> (usize, &'a App) {
    tracker
        .apps()
        .iter()
        .enumerate()
        .find(|(_, app)| app.name() == name)
        .unwrap_or_else(|| panic!("an app named {name}"))
}

#[test]
fn the_captured_processes_in_their_apps() {
    let processes = captured();
    let mut tracker = tracker();
    tracker.update(&processes, Instant::now(), CgroupReads::All);
    let apps: Vec<(&str, AppKind)> = tracker
        .apps()
        .iter()
        .map(|app| (app.name(), app.kind()))
        .collect();
    assert_eq!(
        apps,
        [
            ("Kernel", AppKind::Kernel),
            ("init", AppKind::Unit(UnitKind::UserService)),
            ("pipewire", AppKind::Unit(UnitKind::UserService)),
            ("Claude", AppKind::Unit(UnitKind::App)),
            ("Konsole", AppKind::Unit(UnitKind::App)),
        ]
    );
    let (kernel, _) = app_named(&tracker, "Kernel");
    assert_eq!(members(&tracker, &processes, kernel).len(), 8);

    let (index, claude) = app_named(&tracker, "Claude");
    assert_eq!(claude.cgroup_path(), Some(CLAUDE));
    assert_eq!(claude.desktop_id(), Some("com.anthropic.Claude"));
    assert!(!claude.is_flatpak());
    // The run-p job (`timeout`) joins the app its parent (`flock`) is in;
    // `flock`'s parent was not captured, so it is a root of its own.
    assert_eq!(
        members(&tracker, &processes, index),
        [
            1_507_891, 2_537_082, 2_537_086, 2_537_115, 2_537_123, 2_524_738, 2_524_743
        ]
    );
    assert_eq!(claude.totals().processes, 7);

    let (index, konsole) = app_named(&tracker, "Konsole");
    assert_eq!(
        konsole.cgroup_path(),
        Some(KONSOLE),
        "its tabs' scopes are in it"
    );
    assert_eq!(members(&tracker, &processes, index), [2_574_662, 2_574_858]);
}

#[test]
fn subtrees_add_up() {
    let processes = captured();
    let mut tracker = tracker();
    tracker.update(&processes, Instant::now(), CgroupReads::All);
    let nodes = tracker.nodes();
    let at = |pid: u32| {
        processes
            .binary_search_by_key(&pid, |process| process.pid())
            .expect("captured")
    };
    let session = &nodes[at(2_537_086)];
    assert_eq!(session.parent, Some(at(2_537_082)));
    assert_eq!(session.subtree.processes, 3, "itself and its two helpers");
    let expected: u64 = [2_537_086, 2_537_115, 2_537_123]
        .into_iter()
        .map(|pid| processes[at(pid)].ram())
        .sum();
    assert_eq!(session.subtree.ram, expected);
    let threads: u32 = [2_537_086, 2_537_115, 2_537_123]
        .into_iter()
        .map(|pid| processes[at(pid)].stat().threads)
        .sum();
    assert_eq!(session.subtree.threads, threads);

    let (_, claude) = app_named(&tracker, "Claude");
    let roots = nodes[at(1_507_891)].subtree.ram + nodes[at(2_524_738)].subtree.ram;
    assert_eq!(claude.totals().ram, roots);
}

#[test]
fn a_units_cgroup_is_read() {
    let processes = captured();
    let mut tracker = tracker();
    let at = Instant::now();
    tracker.update(&processes, at, CgroupReads::All);
    let (_, claude) = app_named(&tracker, "Claude");
    let stats = claude.units()[0]
        .cgroup()
        .expect("a unit has its cgroup read");
    assert!(stats.memory.is_ok_and(|bytes| bytes > 0));
    assert!(stats.swap.is_ok());
    assert!(stats.memory_stat.is_ok());
    assert!(stats.memory_pressure.is_ok());
    assert_eq!(
        stats
            .cpu_pressure
            .as_ref()
            .map(|pressure| pressure.some.total),
        Ok(Duration::from_micros(88_578_136)),
        "the app's waiting for a CPU"
    );
    assert_eq!(
        stats.cpu.as_ref().map(|cpu| cpu.usage_usec),
        Ok(11_533_674_100)
    );
    assert_eq!(stats.cpu_using, None, "one reading measures no rate");
    tracker.update(&processes, at + Duration::from_secs(1), CgroupReads::All);
    let (_, claude) = app_named(&tracker, "Claude");
    assert_eq!(
        claude.units()[0].cgroup().expect("read").cpu_using,
        Some(0.0)
    );
    let (_, kernel) = app_named(&tracker, "Kernel");
    assert!(kernel.units().is_empty());
}

#[test]
fn cgroups_are_read_again_only_when_asked() {
    let processes = captured();
    let mut tracker = tracker();
    let at = Instant::now();
    tracker.update(&processes, at, CgroupReads::New);
    let (_, claude) = app_named(&tracker, "Claude");
    assert!(
        claude.units()[0].cgroup().expect("a unit").cpu.is_ok(),
        "a new app's cgroup is read without being asked"
    );
    tracker.update(&processes, at + Duration::from_secs(1), CgroupReads::New);
    let (_, claude) = app_named(&tracker, "Claude");
    assert_eq!(
        claude.units()[0].cgroup().expect("a unit").cpu_using,
        None,
        "not read again"
    );
    tracker.update(&processes, at + Duration::from_secs(2), CgroupReads::All);
    let (_, claude) = app_named(&tracker, "Claude");
    assert_eq!(
        claude.units()[0].cgroup().expect("a unit").cpu_using,
        Some(0.0)
    );
}

#[test]
fn an_app_without_a_desktop_entry_is_named_by_its_id() {
    let processes = captured();
    let mut tracker = AppTracker::new(&desktop(), 4).with_desktop_dirs(Vec::new());
    tracker.update(&processes, Instant::now(), CgroupReads::All);
    let names: Vec<&str> = tracker.apps().iter().map(App::name).collect();
    assert_eq!(names, ["Kernel", "init", "pipewire", "Claude", "konsole"]);
}

#[test]
fn without_units_processes_are_grouped_under_the_one_heading_them() {
    let (dir, source) = scratch();
    for (pid, ppid, comm) in [
        (1, 0, "init"),
        (100, 1, "sddm"),
        (200, 100, "plasma"),
        (201, 200, "konsole"),
        (300, 1, "sshd"),
        (301, 300, "bash"),
    ] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                ppid,
                comm,
                args: &[comm],
                ..FakeProcess::default()
            },
        );
    }
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists")
        .to_vec();
    let mut tracker = AppTracker::new(&source, 4).with_desktop_dirs(Vec::new());
    tracker.update(&processes, Instant::now(), CgroupReads::All);
    let apps: Vec<(&str, AppKind, u32)> = tracker
        .apps()
        .iter()
        .map(|app| (app.name(), app.kind(), app.totals().processes))
        .collect();
    assert_eq!(
        apps,
        [
            ("init", AppKind::Processes, 1),
            ("sddm", AppKind::Processes, 3),
            ("sshd", AppKind::Processes, 2),
        ]
    );
    assert_eq!(members(&tracker, &processes, 1), [100, 200, 201]);
}

#[test]
fn a_history_is_kept_while_its_app_lasts_and_reused_after() {
    let (dir, source) = scratch();
    let first = FakeProcess {
        pid: 100,
        args: &["one"],
        rss_kib: 64,
        ..FakeProcess::default()
    };
    fake_process(&dir, &first);
    let mut reader = ProcessReader::new(&source);
    let mut tracker = AppTracker::new(&source, 3).with_desktop_dirs(Vec::new());
    let at = Instant::now();
    for (second, rss_kib) in [(0, 1), (1, 2), (2, 4), (3, 8)] {
        fake_process(
            &dir,
            &FakeProcess {
                rss_kib: rss_kib * 64,
                ..first
            },
        );
        let processes = reader
            .sample(at + Duration::from_secs(second), &Reads::default())
            .expect("lists");
        tracker.update(
            processes,
            at + Duration::from_secs(second),
            CgroupReads::All,
        );
    }
    let history = tracker.apps()[0].history();
    assert_eq!(history.memory.len(), 3, "the ring holds three samples");
    assert_eq!(history.memory.back(0), Some(8 * UNIT));
    assert_eq!(
        history.memory_change(10),
        Some((8 - 2) * UNIT.cast_signed())
    );
    assert_eq!(history.memory_change(1), Some((8 - 4) * UNIT.cast_signed()));

    // It ends and another starts in the same update: the new app takes the
    // history the old one gave back, emptied, and no other is kept or made.
    std::fs::remove_dir_all(dir.path().join("proc/100")).expect("removed");
    fake_process(
        &dir,
        &FakeProcess {
            pid: 200,
            args: &["two"],
            ..first
        },
    );
    let processes = reader
        .sample(at + Duration::from_secs(4), &Reads::default())
        .expect("lists");
    tracker.update(processes, at + Duration::from_secs(4), CgroupReads::All);
    let apps = tracker.apps();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].name(), "two");
    assert_eq!(apps[0].history().memory.len(), 1);
    assert_eq!(apps[0].history().memory.capacity(), 3);
    assert_eq!(apps[0].history().memory_change(10), None);
    assert!(
        tracker.spare.is_empty(),
        "{} histories kept beside the app's: one was made for it while its \
         predecessor's was still held",
        tracker.spare.len()
    );

    // It ends with nothing in its place: its history is kept for the next.
    std::fs::remove_dir_all(dir.path().join("proc/200")).expect("removed");
    let processes = reader
        .sample(at + Duration::from_secs(5), &Reads::default())
        .expect("lists");
    tracker.update(processes, at + Duration::from_secs(5), CgroupReads::All);
    assert!(tracker.apps().is_empty());
    assert_eq!(tracker.spare.len(), 1);
}

#[test]
fn an_app_ending_between_others_leaves_them_in_line() {
    let (dir, source) = scratch();
    let heads = [(100, "one", 1), (200, "two", 2), (300, "three", 3)];
    for (pid, name, rss_kib) in heads {
        let args = [name];
        let head = FakeProcess {
            pid,
            args: &args,
            rss_kib: rss_kib * 64,
            ..FakeProcess::default()
        };
        fake_process(&dir, &head);
        fake_process(
            &dir,
            &FakeProcess {
                pid: pid + 1,
                ppid: pid,
                ..head
            },
        );
    }
    let mut reader = ProcessReader::new(&source);
    let mut tracker = AppTracker::new(&source, 8).with_desktop_dirs(Vec::new());
    let at = Instant::now();
    let mut sample = |tracker: &mut AppTracker, second| {
        let at = at + Duration::from_secs(second);
        let processes = reader
            .sample(at, &Reads::default())
            .expect("lists")
            .to_vec();
        tracker.update(&processes, at, CgroupReads::All);
        processes
    };
    sample(&mut tracker, 0);
    sample(&mut tracker, 1);
    for pid in [200, 201] {
        std::fs::remove_dir_all(dir.path().join(format!("proc/{pid}"))).expect("removed");
    }
    sample(&mut tracker, 2);
    let processes = sample(&mut tracker, 3);

    let apps = tracker.apps();
    let names: Vec<_> = apps.iter().map(App::name).collect();
    assert_eq!(names, ["one", "three"]);
    assert_eq!(members(&tracker, &processes, 0), [100, 101]);
    assert_eq!(members(&tracker, &processes, 1), [300, 301]);
    let in_app: Vec<_> = tracker.nodes().iter().map(|node| node.app).collect();
    assert_eq!(in_app, [0, 0, 1, 1]);
    for (app, rss_kib) in [(0, 1), (1, 3)] {
        let history = apps[app].history();
        assert_eq!(
            history.memory.len(),
            4,
            "{}: kept through the drop",
            apps[app].name()
        );
        assert_eq!(history.memory.back(0), Some(2 * rss_kib * UNIT));
        assert_eq!(history.memory.back(3), Some(2 * rss_kib * UNIT));
    }
}
