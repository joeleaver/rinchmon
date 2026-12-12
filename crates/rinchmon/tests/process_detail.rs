//! A process in detail, past its history: each tab reads its part of the
//! process while it is shown, says why a part cannot be read, and says so
//! once the process has ended.

mod claude_process;
mod fixture;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts every window with its own sampling, never the default"
)]
mod support;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use claude_process::{PID, claude_opened, open_details};
use fixture::copy_tree;
use rinch::testing::TestApp;
use support::{QUICK, attributes, texts, wait_for};

/// A process captured with its open files, sockets, threads, environment
/// and limits: the reader's own, so every part could be read.
const CAPTURED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/detail-own-process/proc/1700532"
);

/// Gives the desktop's process, in the copy at `machine`, the captured
/// process's parts the desktop's capture left out.
fn add_parts(machine: &Path) -> std::io::Result<()> {
    let process = machine.join("proc").join(PID);
    for file in ["environ", "limits", "smaps"] {
        std::fs::copy(Path::new(CAPTURED).join(file), process.join(file))?;
    }
    for dir in ["fd", "net", "task"] {
        std::fs::create_dir_all(process.join(dir))?;
        copy_tree(&Path::new(CAPTURED).join(dir), &process.join(dir))?;
    }
    Ok(())
}

/// Shows tab `value`.
fn show(app: &mut TestApp, value: &str) {
    app.click_on(format!(".rinch-tabs__tab[data-tab-value={value}]").as_str());
    app.settle();
}

/// The texts of `class` in section `section`.
fn in_section(app: &TestApp, section: &str, class: &str) -> Vec<String> {
    texts(
        app,
        &format!("[data-section={section}] .rinchmon-detail-{class}"),
    )
}

/// Each row of table `table`, its cells joined by " | ".
fn table(app: &TestApp, table: &str) -> Vec<String> {
    app.query_all(&format!("[data-table={table}] .rinchmon-detail-row"))
        .iter()
        .map(|row| {
            row.children()
                .iter()
                .map(|cell| app.text(cell))
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
}

#[test]
fn each_tab_shows_its_part_of_the_process() {
    let (machine, mut app) = claude_opened(QUICK, add_parts).expect("the desktop copied");
    open_details(&mut app);
    // History is shown first; the others have read nothing yet.
    assert_eq!(
        attributes(&app, ".rinch-tabs__tab[data-active=true]", "data-tab-value"),
        [Some("history".to_owned())]
    );
    assert_eq!(in_section(&app, "files", "note"), ["Loading…"]);
    // The head names its app and its cgroup.
    wait_for(&mut app, "its cgroup", |app| {
        texts(app, ".rinchmon-detail-cgroup")
            .iter()
            .any(|cgroup| cgroup.ends_with("app-com.anthropic.Claude-1507891.scope"))
    });
    let its_app = texts(&app, ".rinchmon-detail-app");
    assert!(
        its_app.iter().any(|name| name.contains("Claude")),
        "{its_app:?}"
    );

    show(&mut app, "memory");
    wait_for(&mut app, "its memory", |app| {
        !table(app, "mappings").is_empty()
    });
    let labels = in_section(&app, "memory", "fact-label");
    for label in [
        "Resident",
        "Anonymous",
        "Swap",
        "Proportional (PSS)",
        "Unique (USS)",
    ] {
        assert!(
            labels.iter().any(|shown| shown == label),
            "{label} in {labels:?}"
        );
    }
    let summary = in_section(&app, "memory", "summary");
    assert!(
        summary.iter().any(|text| text.ends_with("names")),
        "{summary:?}"
    );

    show(&mut app, "files");
    wait_for(&mut app, "its open files", |app| {
        table(app, "files").len() == 18
    });
    let files = table(&app, "files");
    assert!(
        files.contains(&"6 | socket | UDP unconnected 127.0.0.1:58409".to_owned()),
        "{files:?}"
    );
    assert!(
        files
            .iter()
            .any(|file| file.starts_with("14 | pipe | pipe:[")),
        "{files:?}"
    );
    assert!(
        files.iter().any(|file| file.contains("| deleted |")),
        "{files:?}"
    );
    assert_eq!(in_section(&app, "files", "summary"), ["18 open"]);
    assert_eq!(in_section(&app, "files", "cut"), Vec::<String>::new());

    show(&mut app, "threads");
    wait_for(&mut app, "its threads", |app| {
        table(app, "threads").len() == 3
    });
    let threads = table(&app, "threads");
    assert!(
        threads
            .iter()
            .any(|thread| thread.contains("| spinner | running |")),
        "{threads:?}"
    );

    show(&mut app, "environment");
    wait_for(&mut app, "its environment", |app| {
        table(app, "environment").contains(&"FIXTURE | rinchmon".to_owned())
    });

    show(&mut app, "limits");
    wait_for(&mut app, "its limits", |app| {
        table(app, "limits")
            .iter()
            .any(|limit| limit.starts_with("Max open files | "))
    });

    // It ends: the tab shown says so, and so does the head.
    std::fs::remove_dir_all(machine.path().join("proc").join(PID)).expect("its directory");
    wait_for(&mut app, "it to be marked ended", |app| {
        in_section(app, "limits", "note") == ["The process has ended."]
    });
    assert_eq!(
        attributes(&app, ".rinchmon-process-ended", "data-ended"),
        [Some("true".to_owned())]
    );
}

/// A directory made unreadable, made readable again when dropped, so the
/// copy it is in can be removed.
struct Searchable(PathBuf);

impl Drop for Searchable {
    fn drop(&mut self) {
        let _restored = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn another_users_process_says_why_each_part_cannot_be_read() {
    // Root reads any file whatever its mode, so it cannot be refused one.
    if std::fs::metadata("/proc/self").is_ok_and(|me| me.uid() == 0) {
        eprintln!("skipped: run as root, which no file mode refuses");
        return;
    }
    // As proc(5) has it: another user's process's status and limits are
    // anyone's to read; its memory map, files and environment are not.
    let (machine, mut app) = claude_opened(QUICK, |machine| {
        add_parts(machine)?;
        let process = machine.join("proc").join(PID);
        for file in ["smaps", "smaps_rollup", "environ", "fd"] {
            std::fs::set_permissions(process.join(file), std::fs::Permissions::from_mode(0o000))?;
        }
        Ok(())
    })
    .expect("the desktop copied");
    let _searchable = Searchable(machine.path().join("proc").join(PID).join("fd"));
    open_details(&mut app);
    let refused = |notes: &[String]| {
        !notes.is_empty()
            && notes
                .iter()
                .all(|note| note.starts_with("Not available: ") && note.contains("permission"))
    };

    show(&mut app, "memory");
    wait_for(&mut app, "its memory map to be refused", |app| {
        in_section(app, "memory", "note").len() == 2
    });
    let notes = in_section(&app, "memory", "note");
    assert!(refused(&notes), "{notes:?}");
    // Its status is still read: its resident memory shows.
    let labels = in_section(&app, "memory", "fact-label");
    assert!(labels.iter().any(|label| label == "Resident"), "{labels:?}");
    assert!(table(&app, "mappings").is_empty(), "no mappings stand in");

    show(&mut app, "files");
    wait_for(&mut app, "its files to be refused", |app| {
        refused(&in_section(app, "files", "note"))
    });
    assert!(table(&app, "files").is_empty(), "never as no files");
    assert_eq!(
        app.query_all("[data-table=files][data-missing=true]").len(),
        1,
        "no empty table under the reason"
    );

    show(&mut app, "environment");
    wait_for(&mut app, "its environment to be refused", |app| {
        refused(&in_section(app, "environment", "note"))
    });

    show(&mut app, "limits");
    wait_for(&mut app, "its limits", |app| {
        !table(app, "limits").is_empty()
    });
    assert_eq!(in_section(&app, "limits", "note"), Vec::<String>::new());
    assert_eq!(
        app.query_all("[data-table=limits][data-missing=false]")
            .len(),
        1
    );
}
