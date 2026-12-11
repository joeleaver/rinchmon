//! A process's history, opened from its row in Load's tree: its graphs
//! fill from the process's own history, stay, marked ended, once it ends,
//! and go when the dialog is closed.

mod fixture;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts every window with its own sampling, never the default"
)]
mod support;

use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use rinchmon_probe::sampler::Config;
use support::{QUICK, attributes, has_rates, mount_with, texts, wait_for};

/// Load's rows' names.
const LOAD_LABELS: &str = "[data-area=load] .rinchmon-apptree-label";

/// The history dialog.
const DIALOG: &str = ".rinchmon-process";

/// The process opened: the Claude app's first, `claude-desktop`.
const PID: &str = "1507891";

/// The index of the first of Load's rows whose name holds `name`.
fn row(app: &TestApp, name: &str) -> Option<usize> {
    texts(app, LOAD_LABELS)
        .iter()
        .position(|label| label.contains(name))
}

/// The `d` of every path in the dialog's graphs that draws something.
fn drawn(app: &TestApp) -> Vec<String> {
    app.query_all(".rinchmon-process path")
        .iter()
        .filter_map(|node| app.attribute(node, "d"))
        .filter(|d| d.contains('M'))
        .collect()
}

/// Whether the dialog marks its process ended.
fn ended(app: &TestApp) -> bool {
    attributes(app, ".rinchmon-process-ended", "data-ended") == [Some("true".to_owned())]
}

/// Load's row of the process opened.
const ITS_ROW: &str = "[data-area=load] .rinchmon-apptree-row[data-active=true]";

/// Whether the dialog is open.
fn dialog_open(app: &TestApp) -> bool {
    !app.query_all(DIALOG).is_empty()
}

/// A copy of the desktop, in its window, with Load's tree in Advanced and
/// the Claude app opened to show its first process; `before` changes the
/// copy before the window opens.
fn claude_opened(
    config: Config,
    before: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<(tempfile::TempDir, TestApp)> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(DESKTOP), machine.path())?;
    before(machine.path())?;
    let mut app = mount_with(&machine.path().to_string_lossy(), config);
    wait_for(&mut app, "rates", has_rates);
    app.click_on("[data-area=load] .rinchmon-mode-option:last-child");
    wait_for(&mut app, "Claude's row", |app| row(app, "Claude").is_some());
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    let Some(claude) = row(&app, "Claude") else {
        panic!("no Claude row in {:?}", texts(&app, LOAD_LABELS));
    };
    app.click_on(&names[claude]);
    wait_for(&mut app, "Claude's first process", |app| {
        row(app, "claude-desktop").is_some()
    });
    Ok((machine, app))
}

/// Puts the pointer on the process's name, which marks its row active.
fn point_at_process(app: &mut TestApp) {
    let Some(at) = row(app, "claude-desktop") else {
        panic!("no process row in {:?}", texts(app, LOAD_LABELS));
    };
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    app.hover(&names[at]);
    wait_for(app, "its row to be active", |app| {
        !app.query_all(ITS_ROW).is_empty()
    });
}

/// Waits for the dialog to show the process's graphs.
fn wait_for_graphs(app: &mut TestApp) {
    wait_for(app, "the dialog", dialog_open);
    let title = texts(app, ".rinchmon-process .rinchmon-dialog-title");
    assert_eq!(title.len(), 1);
    assert!(title[0].ends_with(&format!("· pid {PID}")), "{title:?}");
    wait_for(app, "its graphs", |app| {
        attributes(app, ".rinchmon-process-graphs", "data-current") == [Some("true".to_owned())]
            && drawn(app).len() >= 3
    });
}

/// The dialog's loading note's `data-current`: `false` while it shows,
/// the history not yet come.
fn loading(app: &TestApp) -> Vec<Option<String>> {
    attributes(app, ".rinchmon-process-loading", "data-current")
}

/// Whether the dialog's memory and disk I/O graphs are unavailable, in
/// that order.
fn unavailable(app: &TestApp) -> Vec<Option<String>> {
    attributes(
        app,
        ".rinchmon-process-graph[data-unavailable]",
        "data-unavailable",
    )
}

#[test]
fn a_process_history_opens_from_its_row_menu_and_stays_once_it_ends() {
    let (machine, mut app) = claude_opened(QUICK, |_| Ok(())).expect("the desktop copied");

    // A process's row has the ⋯ button, an app's has none: the one action,
    // its history, is a process's.
    point_at_process(&mut app);
    assert_eq!(
        attributes(
            &app,
            &format!("{ITS_ROW} .rinchmon-apptree-actions"),
            "data-has"
        ),
        [Some("true".to_owned())]
    );
    let apps = attributes(
        &app,
        "[data-area=load] .rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-apptree-actions",
        "data-has",
    );
    assert!(
        apps.iter().all(|has| has.as_deref() == Some("false")),
        "{apps:?}"
    );
    app.click_on(format!("{ITS_ROW} .rinchmon-apptree-actions").as_str());
    wait_for(&mut app, "its menu", |app| {
        !app.query_all("[data-area=load] .rinchmon-row-menu")
            .is_empty()
    });
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-row-menu-item"),
        ["History"]
    );
    app.click_on("[data-area=load] .rinchmon-row-menu-item[data-action=history]");
    assert!(
        app.query_all("[data-area=load] .rinchmon-row-menu")
            .is_empty(),
        "the menu closes"
    );
    // The dialog names the process, and graphs its history as it comes:
    // CPU, memory (stacked), disk I/O and threads. The fixture's process
    // is the reader's own, its I/O readable.
    wait_for_graphs(&mut app);
    assert_eq!(app.query_all(".rinchmon-process .rinchmon-plot").len(), 4);
    assert_eq!(
        unavailable(&app),
        [Some("false".to_owned()), Some("false".to_owned())]
    );
    assert_eq!(
        loading(&app),
        [Some("true".to_owned())],
        "loading gives way to the graphs"
    );
    assert!(!ended(&app), "it is running");

    // It ends: its graphs stay, marked ended.
    std::fs::remove_dir_all(machine.path().join("proc").join(PID)).expect("its directory");
    wait_for(&mut app, "it to be marked ended", ended);
    assert!(drawn(&app).len() >= 3, "its graphs stay: {:?}", drawn(&app));
    assert_eq!(
        attributes(&app, ".rinchmon-process-graphs", "data-current"),
        [Some("true".to_owned())]
    );

    // ✕ takes the dialog away.
    app.click_on(".rinchmon-process-close");
    wait_for(&mut app, "the dialog to close", |app| !dialog_open(app));
}

#[test]
fn right_click_opens_a_process_menu_and_esc_closes_its_history() {
    // Root reads any file whatever its mode, so it cannot be refused one,
    // as another user's process's are refused to anyone else.
    if std::fs::metadata("/proc/self").is_ok_and(|me| me.uid() == 0) {
        eprintln!("skipped: run as root, which no file mode refuses");
        return;
    }
    // Another user's process: neither its memory nor its I/O can be read.
    let (_machine, mut app) = claude_opened(QUICK, |machine| {
        let process = machine.join("proc").join(PID);
        for file in ["io", "smaps_rollup"] {
            std::fs::set_permissions(process.join(file), std::fs::Permissions::from_mode(0o000))?;
        }
        Ok(())
    })
    .expect("the desktop copied");
    // An app's row has nothing to do with it, so no menu.
    let Some(claude) = row(&app, "Claude") else {
        panic!("no Claude row in {:?}", texts(&app, LOAD_LABELS));
    };
    let rows = app.query_all("[data-area=load] .rinchmon-apptree-row");
    let (x, y) = app.center(&rows[claude]);
    app.right_click(x, y);
    app.settle();
    assert!(
        app.query_all(".rinchmon-row-menu").is_empty(),
        "an app's row has a menu"
    );

    point_at_process(&mut app);
    let its_row = app.query_all(ITS_ROW);
    let (x, y) = app.center(&its_row[0]);
    app.right_click(x, y);
    wait_for(&mut app, "its menu", |app| {
        texts(app, ".rinchmon-row-menu-item") == ["History"]
    });
    app.click_on(".rinchmon-row-menu-item[data-action=history]");
    wait_for_graphs(&mut app);

    // Its memory and disk I/O are unavailable, and say why: never zeros.
    wait_for(&mut app, "its memory and I/O to be unavailable", |app| {
        unavailable(app) == [Some("true".to_owned()), Some("true".to_owned())]
    });
    let why = texts(&app, ".rinchmon-process-unavailable");
    assert_eq!(why.len(), 2, "{why:?}");
    for why in &why {
        assert!(why.starts_with("Not available: "), "{why:?}");
        assert!(why.contains("permission"), "{why:?}");
    }
    let note = attributes(&app, ".rinchmon-process-graph-title[title]", "title");
    assert!(
        note.iter()
            .flatten()
            .any(|note| note.contains("storage") && note.contains("cache")),
        "{note:?}"
    );

    app.press_key("Escape");
    wait_for(&mut app, "the dialog to close", |app| !dialog_open(app));
}

#[test]
fn the_dialog_says_its_history_is_loading_until_the_next_sample_brings_it() {
    // A sample every two seconds, as a slow machine's might be: the
    // history is asked for when the dialog opens, and comes with the
    // sample after.
    let slow = Config {
        interval: Duration::from_secs(2),
        sensors_interval: Duration::from_secs(2),
    };
    let (_machine, mut app) = claude_opened(slow, |_| Ok(())).expect("the desktop copied");
    point_at_process(&mut app);
    app.click_on(format!("{ITS_ROW} .rinchmon-apptree-actions").as_str());
    wait_for(&mut app, "its menu", |app| {
        !app.query_all(".rinchmon-row-menu").is_empty()
    });
    app.click_on(".rinchmon-row-menu-item[data-action=history]");
    wait_for(&mut app, "the dialog", dialog_open);
    assert_eq!(
        loading(&app),
        [Some("false".to_owned())],
        "it says its history is loading"
    );
    assert_eq!(
        attributes(&app, ".rinchmon-process-graphs", "data-current"),
        [Some("false".to_owned())],
        "no graphs of another process stand in"
    );
    wait_for_graphs(&mut app);
    assert_eq!(
        loading(&app),
        [Some("true".to_owned())],
        "loading gives way to the graphs"
    );
}
