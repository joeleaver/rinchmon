//! Acting on a process from its row's menu: what is offered to its owner,
//! what is shown unavailable to another user and why, and the dialogs
//! that confirm an action. The window samples a copy of a captured
//! machine, so no action reaches a real process: one confirmed is told as
//! not done, since the copy's pids are not this system's.

mod claude_process;
mod fixture;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts every window with its own sampling, never the default"
)]
mod support;

use std::io;
use std::path::Path;

use claude_process::{LOAD_LABELS, PID, claude_opened, dialog_open, open_details, open_menu, row};
use rinch::testing::TestApp;
use support::{QUICK, attributes, texts, wait_for};

/// The captured process's limits: `RLIMIT_NICE` of 0.
const LIMITS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/detail-own-process/proc/1700532/limits"
);

/// The initial user namespace's map.
const INITIAL: &str = "         0          0 4294967295\n";

/// Gives the copy at `machine` the process's limits, and rinchmon a
/// `/proc/self` that runs as `uid` with no capabilities, in a session of
/// its own.
fn as_user(machine: &Path, uid: u32) -> io::Result<()> {
    let proc = machine.join("proc");
    std::fs::copy(LIMITS, proc.join(PID).join("limits"))?;
    let me = proc.join("self");
    std::fs::create_dir_all(&me)?;
    std::fs::write(
        me.join("status"),
        format!("Name:\trinchmon\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nCapEff:\t0000000000000000\n"),
    )?;
    std::fs::write(
        me.join("stat"),
        "4242 (rinchmon) S 1 4242 4242 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0 \
         18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n",
    )?;
    std::fs::write(me.join("uid_map"), INITIAL)
}

/// Each item's `data-action`, with whether it is disabled.
fn items(app: &TestApp) -> Vec<(String, bool)> {
    let actions = attributes(app, ".rinchmon-row-menu-item", "data-action");
    let disabled = attributes(app, ".rinchmon-row-menu-item", "aria-disabled");
    actions
        .into_iter()
        .zip(disabled)
        .map(|(action, disabled)| {
            (
                action.unwrap_or_default(),
                disabled.as_deref() == Some("true"),
            )
        })
        .collect()
}

fn item(action: &str) -> String {
    format!(".rinchmon-row-menu-item[data-action={action}]")
}

#[test]
fn the_owner_is_offered_every_action() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1000)).expect("the desktop copied");
    open_menu(&mut app);
    let offered: Vec<(String, bool)> = ["details", "end", "kill", "stop", "priority", "signal"]
        .into_iter()
        .map(|action| (action.to_owned(), false))
        .collect();
    assert_eq!(items(&app), offered);
    let no_notes: [String; 0] = [];
    assert_eq!(texts(&app, ".rinchmon-row-menu-note"), no_notes);
}

#[test]
fn details_stays_open_to_another_users_process() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1001)).expect("the desktop copied");
    open_details(&mut app);
    assert!(dialog_open(&app));
}

#[test]
fn another_users_process_says_why_nothing_can_be_done() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1001)).expect("the desktop copied");
    open_menu(&mut app);
    let shown = items(&app);
    assert_eq!(shown[0], ("details".to_owned(), false));
    assert!(
        shown[1..].iter().all(|(_, disabled)| *disabled),
        "{shown:?}"
    );
    assert_eq!(
        texts(&app, ".rinchmon-row-menu-note"),
        ["It belongs to another user (uid 1000)."]
    );
    // A click on an unavailable action does nothing.
    app.click_on(item("end").as_str());
    app.settle();
    assert!(app.query_all(".rinchmon-act").is_empty());
}

#[test]
fn end_and_stop_are_confirmed_naming_the_process_and_the_outcome_is_told() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1000)).expect("the desktop copied");
    open_menu(&mut app);
    app.click_on(item("end").as_str());
    wait_for(&mut app, "the confirmation", |app| {
        !app.query_all(".rinchmon-act[data-ask=end]").is_empty()
    });
    assert_eq!(
        texts(&app, ".rinchmon-act .rinchmon-dialog-title"),
        [format!("End claude-desktop (pid {PID})?")]
    );
    // Cancel closes it, with nothing done.
    app.click_on(".rinchmon-act .rinchmon-button:first-child");
    app.settle();
    assert!(app.query_all(".rinchmon-act").is_empty());
    assert!(app.query_all(".rinchmon-notice").is_empty());

    // Stop is confirmed too: what it stops may be what the screen needs.
    open_menu(&mut app);
    app.click_on(item("stop").as_str());
    wait_for(&mut app, "the confirmation", |app| {
        !app.query_all(".rinchmon-act[data-ask=stop]").is_empty()
    });
    assert_eq!(
        texts(&app, ".rinchmon-act .rinchmon-dialog-title"),
        [format!("Stop claude-desktop (pid {PID})?")]
    );
    app.click_on(".rinchmon-act .rinchmon-button:first-child");
    app.settle();
    assert!(app.query_all(".rinchmon-act").is_empty());
    assert!(app.query_all(".rinchmon-notice").is_empty());

    open_menu(&mut app);
    app.click_on(item("kill").as_str());
    wait_for(&mut app, "the confirmation", |app| {
        !app.query_all(".rinchmon-act[data-ask=kill]").is_empty()
    });
    app.click_on(".rinchmon-act [data-confirm=true]");
    wait_for(&mut app, "the outcome", |app| {
        !app.query_all(".rinchmon-notice").is_empty()
    });
    assert!(app.query_all(".rinchmon-act").is_empty());
    assert_eq!(
        texts(&app, ".rinchmon-notice-text"),
        [format!(
            "SIGKILL was not sent to claude-desktop (pid {PID}): it is not a process of this system."
        )]
    );
    assert_eq!(
        attributes(&app, ".rinchmon-notice", "data-failed"),
        [Some("true".to_owned())]
    );
    app.click_on(".rinchmon-notice-close");
    app.settle();
    assert!(app.query_all(".rinchmon-notice").is_empty());
}

#[test]
fn priority_offers_only_lower_values_without_the_right_to_raise() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1000)).expect("the desktop copied");
    open_menu(&mut app);
    app.click_on(item("priority").as_str());
    wait_for(&mut app, "the priority dialog", |app| {
        !app.query_all(".rinchmon-act[data-ask=priority]").is_empty()
    });
    let values = attributes(&app, ".rinchmon-act-nice option", "value");
    let expected: Vec<Option<String>> = (0..=19).map(|nice| Some(nice.to_string())).collect();
    assert_eq!(values, expected);
    let note = texts(&app, ".rinchmon-act-raise");
    assert!(
        note.len() == 1 && note[0].contains("RLIMIT_NICE (its limit is 0"),
        "{note:?}"
    );
}

#[test]
fn send_signal_lists_the_standard_signals() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1000)).expect("the desktop copied");
    open_menu(&mut app);
    app.click_on(item("signal").as_str());
    wait_for(&mut app, "the signal dialog", |app| {
        !app.query_all(".rinchmon-act[data-ask=signal]").is_empty()
    });
    let signals = texts(&app, ".rinchmon-act-signal option");
    assert_eq!(signals.len(), 30, "{signals:?}");
    assert!(signals.contains(&"SIGHUP · Hang up, or reload".to_owned()));
    assert_eq!(
        texts(&app, ".rinchmon-act-effect"),
        ["Unless the program handles it, SIGTERM ends it."]
    );
}

/// Opens the Claude app's row's menu, by a right-click on the row.
fn open_app_menu(app: &mut TestApp) {
    let Some(claude) = row(app, "Claude") else {
        panic!("no Claude row in {:?}", texts(app, LOAD_LABELS));
    };
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    let (x, y) = app.center(&names[claude]);
    app.right_click(x, y);
    wait_for(app, "its menu", |app| {
        !app.query_all(".rinchmon-row-menu").is_empty()
    });
}

#[test]
fn an_apps_tree_is_confirmed_with_its_count_and_the_outcome_is_told() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1000)).expect("the desktop copied");
    open_app_menu(&mut app);
    assert_eq!(
        items(&app),
        [
            ("end-tree".to_owned(), false),
            ("kill-tree".to_owned(), false)
        ]
    );
    app.click_on(item("end-tree").as_str());
    wait_for(&mut app, "the confirmation", |app| {
        !app.query_all(".rinchmon-act[data-ask=end-tree]").is_empty()
    });
    assert_eq!(
        texts(&app, ".rinchmon-act .rinchmon-dialog-title"),
        ["End every process of Claude?"]
    );
    let text = texts(&app, ".rinchmon-act .rinchmon-act-text");
    // Its other process has no `limits` in the copy, so it reads as gone.
    assert!(
        text[0].starts_with("It will ask 1 process to end (SIGTERM)"),
        "{text:?}"
    );
    app.click_on(".rinchmon-act [data-confirm=true]");
    wait_for(&mut app, "the outcome", |app| {
        !app.query_all(".rinchmon-notice").is_empty()
    });
    assert_eq!(
        texts(&app, ".rinchmon-notice-text"),
        ["SIGTERM was not sent to Claude: it is not a process of this system."]
    );
}

#[test]
fn another_users_app_says_why_its_tree_cannot_be_ended() {
    let (_machine, mut app) =
        claude_opened(QUICK, |machine| as_user(machine, 1001)).expect("the desktop copied");
    open_app_menu(&mut app);
    assert_eq!(
        items(&app),
        [
            ("end-tree".to_owned(), true),
            ("kill-tree".to_owned(), true)
        ]
    );
    assert_eq!(
        texts(&app, ".rinchmon-row-menu-note"),
        ["Nothing in its tree can be ended: another user's processes (uid 1000)."]
    );
}
