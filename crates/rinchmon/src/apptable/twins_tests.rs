//! Same-named apps told apart, on machines laid out as systemd documents a
//! user's apps: units in `user@1000.service/app.slice` named
//! `app-<id>-<random>.scope` and `app-<id>@<random>.service`.

use std::time::Instant;

use rinchmon_probe::Source;
use rinchmon_probe::apps;
use rinchmon_probe::process::clock_ticks_per_second;

use super::super::tests::{app, collectors, fill, process};
use super::super::{AppTable, Twin};

const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";
/// When the machine booted, in seconds since the epoch: on a minute.
const BOOT: u64 = 1_800_000_000;

/// A machine that booted at [`BOOT`], running `processes` (pid, parent,
/// program, unit under `app.slice`). A process starts `1000 + pid` clock
/// ticks after boot.
fn machine(processes: &[(u32, u32, &str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch directory");
    std::fs::create_dir_all(dir.path().join("proc")).expect("proc");
    std::fs::write(
        dir.path().join("proc/stat"),
        format!("cpu 1 2 3 4 5 6 7 8\ncpu0 1 2 3 4 5 6 7 8\nbtime {BOOT}\n"),
    )
    .expect("stat");
    process(dir.path(), 1, 0, "init", "/init.scope");
    for &(pid, parent, comm, unit) in processes {
        process(dir.path(), pid, parent, comm, &format!("{APPS}/{unit}"));
    }
    dir
}

fn filled(dir: &tempfile::TempDir) -> AppTable {
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    fill(&mut table, &mut collectors, Instant::now());
    table
}

/// When the process `pid` of [`machine`] started, in seconds since the
/// epoch.
fn started(pid: u32) -> u64 {
    BOOT + (1_000 + u64::from(pid)) / clock_ticks_per_second()
}

/// Each app row's label and twin but `init`'s, in order of both.
fn twins(table: &AppTable) -> Vec<(String, Twin)> {
    let mut rows: Vec<_> = table
        .apps()
        .filter(|(_, row)| table.text(row.label) != "init")
        .map(|(_, row)| (table.text(row.label).to_owned(), row.twin))
        .collect();
    rows.sort_by_key(|(label, twin)| (label.clone(), format!("{twin:?}")));
    rows
}

#[test]
fn apps_of_one_name_are_told_apart_by_start_or_else_pid() {
    // Three apps named "Tool" from their reverse-DNS ids, with no desktop
    // entry: the first and third started in the same minute, the second
    // minutes later.
    let late = 60 * u32::try_from(clock_ticks_per_second()).expect("ticks");
    let dir = machine(&[
        (300, 1, "tool", "app-org.example.Tool-300.scope"),
        (301, 1, "tool", "app-net.example.Tool-301.scope"),
        (300 + late, 1, "tool", "app-com.example.Tool@ab12.service"),
        (500, 1, "editor", "app-org.example.Editor-500.scope"),
    ]);
    let table = filled(&dir);
    assert_eq!(started(300) / 60, started(301) / 60, "the fixture's minute");
    let mut expected = vec![
        ("Editor".to_owned(), Twin::None),
        ("Tool".to_owned(), Twin::Pid(300)),
        ("Tool".to_owned(), Twin::Pid(301)),
        ("Tool".to_owned(), Twin::Since(started(300 + late))),
    ];
    expected.sort_by_key(|(label, twin)| (label.clone(), format!("{twin:?}")));
    assert_eq!(twins(&table), expected);
}

#[test]
fn a_launch_split_across_units_is_one_row_naming_both() {
    let dir = machine(&[
        (300, 1, "tool", "app-org.example.Tool-300.scope"),
        (301, 300, "tool", "app-com.example.Tool@ab12.service"),
        (302, 1, "tool", "app-com.example.Tool@ab12.service"),
    ]);
    // Both ids have desktop entries named "Tool": a launch is joined only
    // on names its entries give.
    let source = Source::at(dir.path().to_path_buf());
    let applications = apps::desktop_dirs(&source)
        .into_iter()
        .next()
        .expect("a desktop entry directory");
    std::fs::create_dir_all(&applications).expect("applications");
    for id in ["org.example.Tool", "com.example.Tool"] {
        std::fs::write(
            applications.join(format!("{id}.desktop")),
            "[Desktop Entry]\nType=Application\nName=Tool\n",
        )
        .expect("a desktop entry");
    }
    let table = filled(&dir);
    assert_eq!(twins(&table), [("Tool".to_owned(), Twin::None)]);
    let (_, tool) = app(&table, "Tool");
    assert_eq!(tool.figures.processes, 3);
    assert_eq!(tool.card.pid, Some(300));
    assert_eq!(
        table.text(tool.card.cgroup),
        "app-org.example.Tool-300.scope, app-com.example.Tool@ab12.service"
    );
}

#[test]
fn without_a_boot_time_starts_are_not_known_and_pids_tell_apart() {
    let dir = machine(&[
        (300, 1, "tool", "app-org.example.Tool-300.scope"),
        (9_000, 1, "tool", "app-com.example.Tool@ab12.service"),
    ]);
    std::fs::remove_file(dir.path().join("proc/stat")).expect("removed");
    let table = filled(&dir);
    assert_eq!(
        twins(&table),
        [
            ("Tool".to_owned(), Twin::Pid(300)),
            ("Tool".to_owned(), Twin::Pid(9_000)),
        ]
    );
}
