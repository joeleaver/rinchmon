//! Launches split across units, built from the layout systemd documents
//! for a user's apps (`systemd.special(7)`, and "Desktop Environment
//! Integration" for `app.slice` and the `app-*` unit names): every unit
//! under `user@1000.service`, the manager itself in `init.scope`.

use std::time::{Duration, Instant};

use super::super::app::App;
use super::super::cgroup::CgroupReads;
use super::super::tracker::AppTracker;
use crate::process::{Process, ProcessReader, Reads};
use crate::source::Source;
use crate::test_support::{FakeProcess, fake_process, scratch, write};

const MANAGER: &str = "/user.slice/user-1000.slice/user@1000.service/init.scope";
const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";
/// The user's systemd, which reaps what its units' processes leave.
const MANAGER_PID: u32 = 50;

/// A browser that names itself by a reverse-DNS id, launched from the
/// desktop entry of an id of the launcher's: two ids, one name.
const BROWSER_SCOPE: &str = "app-org.example.Browser-200.scope";
const BROWSER_SERVICE: &str = "app-example\\x2dbrowser@5f2b9c.service";
/// A file manager and the editor it opened, which its launcher put in a
/// scope of its own.
const FILES: &str = "app-org.example.Files@3c1d.service";
const EDITOR: &str = "app-org.example.Editor-401.scope";

/// One process of the fixture: pid, parent, unit (under `app.slice`, or
/// the manager's own `init.scope` when `None`) and program.
type Spec = (u32, u32, Option<&'static str>, &'static str);

/// A machine with the desktop entries of the fixture's apps and the
/// processes `specs`, each using 1 MiB.
fn machine(specs: &[Spec]) -> (tempfile::TempDir, Source) {
    let (dir, source) = scratch();
    for (id, name) in [
        ("org.example.Browser", "Example Browser"),
        ("example-browser", "Example Browser"),
        ("org.example.Files", "Files"),
        ("org.example.Editor", "Editor"),
    ] {
        write(
            &dir,
            &format!("usr/share/applications/{id}.desktop"),
            &format!("[Desktop Entry]\nType=Application\nName={name}\n"),
        );
    }
    write_processes(&dir, specs);
    (dir, source)
}

/// Writes the processes `specs`, the manager among them.
fn write_processes(dir: &tempfile::TempDir, specs: &[Spec]) {
    let manager: Spec = (MANAGER_PID, 1, None, "systemd");
    for &(pid, ppid, unit, comm) in std::iter::once(&manager).chain(specs) {
        let cgroup = unit.map_or_else(|| MANAGER.to_owned(), |unit| format!("{APPS}/{unit}"));
        fake_process(
            dir,
            &FakeProcess {
                pid,
                ppid,
                comm,
                args: &[comm],
                cgroup: &cgroup,
                start_ticks: u64::from(pid),
                ..FakeProcess::default()
            },
        );
    }
}

/// Samples the processes on `source`, a second after the sample before.
struct Sampler {
    reader: ProcessReader,
    tracker: AppTracker,
    at: Instant,
}

impl Sampler {
    fn new(dir: &tempfile::TempDir, source: &Source) -> Self {
        Self {
            reader: ProcessReader::new(source),
            tracker: AppTracker::new(source, 8)
                .with_desktop_dirs(vec![dir.path().join("usr/share/applications")]),
            at: Instant::now(),
        }
    }

    #[expect(
        clippy::vec_box,
        reason = "processes as the reader gives them, which the tracker takes"
    )]
    fn sample(&mut self) -> Vec<Box<Process>> {
        self.at += Duration::from_secs(1);
        // A process's cgroup is read again on a refresh: the browser's,
        // which moves.
        let reads = Reads {
            refresh: true,
            ..Reads::default()
        };
        let processes = self.reader.sample(self.at, &reads).expect("lists").to_vec();
        self.tracker.update(&processes, self.at, CgroupReads::All);
        processes
    }

    /// Each app but the manager's: its name, its units' names, and the pids
    /// of its processes.
    fn apps(&self, processes: &[Box<Process>]) -> Vec<(String, Vec<String>, Vec<u32>)> {
        let apps = self.tracker.apps();
        apps.iter()
            .enumerate()
            .filter(|(_, app)| app.name() != "init")
            .map(|(index, app)| {
                let units = app
                    .units()
                    .iter()
                    .map(|unit| unit.path().rsplit('/').next().unwrap_or("").to_owned())
                    .collect();
                let mut pids: Vec<u32> = self
                    .tracker
                    .nodes()
                    .iter()
                    .zip(processes)
                    .filter(|(node, _)| node.app == index)
                    .map(|(_, process)| process.pid())
                    .collect();
                pids.sort_unstable();
                (app.name().to_owned(), units, pids)
            })
            .collect()
    }
}

fn row(name: &str, units: &[&str], pids: &[u32]) -> (String, Vec<String>, Vec<u32>) {
    (
        name.to_owned(),
        units.iter().map(|&unit| unit.to_owned()).collect(),
        pids.to_vec(),
    )
}

/// The browser as Chromium leaves it: the browser process moved into a
/// scope of its own, the children it started before that still in the
/// unit it was launched in, and their crash handler reaped by the manager.
const SPLIT: [Spec; 4] = [
    (200, MANAGER_PID, Some(BROWSER_SCOPE), "browser"),
    (201, 200, Some(BROWSER_SERVICE), "zygote"),
    (202, 201, Some(BROWSER_SERVICE), "renderer"),
    (210, MANAGER_PID, Some(BROWSER_SERVICE), "crashpad"),
];

#[test]
fn a_launch_split_across_two_units_is_one_app() {
    let (dir, source) = machine(&SPLIT);
    let mut sampler = Sampler::new(&dir, &source);
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [row(
            "Example Browser",
            &[BROWSER_SCOPE, BROWSER_SERVICE],
            &[200, 201, 202, 210]
        )],
        "the crash handler, whose parent is the manager, comes with its unit"
    );
    let app = &sampler.tracker.apps()[1];
    assert_eq!(app.desktop_id(), Some("org.example.Browser"));
    assert_eq!(app.totals().processes, 4);
}

#[test]
fn a_separate_launch_of_the_same_app_is_an_app_of_its_own() {
    let mut specs = SPLIT.to_vec();
    specs.extend([
        (
            300,
            MANAGER_PID,
            Some("app-org.example.Browser-300.scope"),
            "browser",
        ),
        (
            301,
            300,
            Some("app-org.example.Browser-300.scope"),
            "zygote",
        ),
    ]);
    let (dir, source) = machine(&specs);
    let mut sampler = Sampler::new(&dir, &source);
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [
            row(
                "Example Browser",
                &[BROWSER_SCOPE, BROWSER_SERVICE],
                &[200, 201, 202, 210]
            ),
            row(
                "Example Browser",
                &["app-org.example.Browser-300.scope"],
                &[300, 301]
            ),
        ]
    );
}

#[test]
fn an_app_opened_by_another_stays_apart() {
    let (dir, source) = machine(&[
        (400, MANAGER_PID, Some(FILES), "files"),
        (401, 400, Some(EDITOR), "editor"),
    ]);
    let mut sampler = Sampler::new(&dir, &source);
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [
            row("Files", &[FILES], &[400]),
            row("Editor", &[EDITOR], &[401]),
        ]
    );
}

#[test]
fn apps_named_only_from_their_ids_stay_apart() {
    // Neither has a desktop entry, so each is named from the end of its
    // id: the same name, which says nothing of whether they are one app.
    const TOOL_A: &str = "app-org.one.Tool-500.scope";
    const TOOL_B: &str = "app-com.two.Tool-501.scope";
    let (dir, source) = machine(&[
        (500, MANAGER_PID, Some(TOOL_A), "tool"),
        (501, 500, Some(TOOL_B), "tool"),
    ]);
    let mut sampler = Sampler::new(&dir, &source);
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [
            row("Tool", &[TOOL_A], &[500]),
            row("Tool", &[TOOL_B], &[501]),
        ]
    );
}

#[test]
fn a_launch_stays_one_app_after_the_process_joining_it_ends() {
    let (dir, source) = machine(&SPLIT);
    let mut sampler = Sampler::new(&dir, &source);
    sampler.sample();
    // The browser ends: its zygote is reaped by the manager, and its scope,
    // empty, goes.
    std::fs::remove_dir_all(dir.path().join("proc/200")).expect("removed");
    write_processes(
        &dir,
        &[
            (201, MANAGER_PID, Some(BROWSER_SERVICE), "zygote"),
            (202, 201, Some(BROWSER_SERVICE), "renderer"),
            (210, MANAGER_PID, Some(BROWSER_SERVICE), "crashpad"),
        ],
    );
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [row("Example Browser", &[BROWSER_SERVICE], &[201, 202, 210])],
    );
    let app = &sampler.tracker.apps()[1];
    assert_eq!(
        app.desktop_id(),
        Some("org.example.Browser"),
        "the same app, named as it was"
    );
    assert_eq!(app.history().memory.len(), 2, "its history goes on");
    assert!(
        !sampler
            .tracker
            .by_cgroup
            .contains_key(&format!("{APPS}/{BROWSER_SCOPE}"))
    );
}

#[test]
fn a_launch_joined_while_it_runs_keeps_the_app_already_shown() {
    // The browser starts in the unit it is launched in, with its first
    // child, and only then moves into its own scope.
    let (dir, source) = machine(&[
        (200, MANAGER_PID, Some(BROWSER_SERVICE), "browser"),
        (201, 200, Some(BROWSER_SERVICE), "zygote"),
    ]);
    let mut sampler = Sampler::new(&dir, &source);
    sampler.sample();
    write_processes(&dir, &[(200, MANAGER_PID, Some(BROWSER_SCOPE), "browser")]);
    let processes = sampler.sample();
    assert_eq!(
        sampler.apps(&processes),
        [row(
            "Example Browser",
            &[BROWSER_SERVICE, BROWSER_SCOPE],
            &[200, 201]
        )],
    );
    let app: &App = &sampler.tracker.apps()[1];
    assert_eq!(app.desktop_id(), Some("example-browser"));
    assert_eq!(app.history().memory.len(), 2, "the app first shown goes on");
    assert!(
        sampler.tracker.spare.is_empty(),
        "the scope's app, made and joined in one update, gave back no history"
    );
}

#[test]
fn a_steady_launch_is_left_as_it_is() {
    let (dir, source) = machine(&SPLIT);
    let mut sampler = Sampler::new(&dir, &source);
    let first = sampler.sample();
    let before = sampler.apps(&first);
    let processes = sampler.sample();
    assert_eq!(sampler.apps(&processes), before);
    assert_eq!(sampler.tracker.apps()[1].history().memory.len(), 2);
}
