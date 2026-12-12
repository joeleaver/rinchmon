//! Opening the desktop's Claude app in Load's tree, to show its first
//! process, `claude-desktop`: what the process dialog's window tests share.

use std::io;
use std::path::Path;

use rinch::testing::TestApp;
use rinchmon_probe::sampler::Config;

use crate::fixture::{DESKTOP, copy_tree};
use crate::support::{has_rates, mount_with, texts, wait_for};

/// Load's rows' names.
pub(crate) const LOAD_LABELS: &str = "[data-area=load] .rinchmon-apptree-label";

/// The history dialog.
pub(crate) const DIALOG: &str = ".rinchmon-process";

/// The process opened: the Claude app's first, `claude-desktop`.
pub(crate) const PID: &str = "1507891";

/// The index of the first of Load's rows whose name holds `name`.
pub(crate) fn row(app: &TestApp, name: &str) -> Option<usize> {
    texts(app, LOAD_LABELS)
        .iter()
        .position(|label| label.contains(name))
}

/// Load's row of the process opened.
pub(crate) const ITS_ROW: &str = "[data-area=load] .rinchmon-apptree-row[data-active=true]";

/// Whether the dialog is open.
pub(crate) fn dialog_open(app: &TestApp) -> bool {
    !app.query_all(DIALOG).is_empty()
}

/// A copy of the desktop, in its window, with Load's tree in Advanced and
/// the Claude app opened to show its first process; `before` changes the
/// copy before the window opens.
pub(crate) fn claude_opened(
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
pub(crate) fn point_at_process(app: &mut TestApp) {
    let Some(at) = row(app, "claude-desktop") else {
        panic!("no process row in {:?}", texts(app, LOAD_LABELS));
    };
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    app.hover(&names[at]);
    wait_for(app, "its row to be active", |app| {
        !app.query_all(ITS_ROW).is_empty()
    });
}

/// Opens the process's row's ⋯ menu.
pub(crate) fn open_menu(app: &mut TestApp) {
    point_at_process(app);
    app.click_on(format!("{ITS_ROW} .rinchmon-apptree-actions").as_str());
    wait_for(app, "its menu", |app| {
        !app.query_all(".rinchmon-row-menu").is_empty()
    });
}

/// Opens the process's detail from its row's ⋯ menu.
pub(crate) fn open_details(app: &mut TestApp) {
    open_menu(app);
    app.click_on(".rinchmon-row-menu-item[data-action=details]");
    wait_for(app, "the dialog", dialog_open);
}
