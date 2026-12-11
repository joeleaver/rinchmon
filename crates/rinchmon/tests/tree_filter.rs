//! Typing to filter a tree, in the window: in Advanced mode a panel's keys
//! go to its filter field, its tree shows what matches and says how many
//! apps and processes do, Esc clears it, and Simple mode has none.

#[expect(
    dead_code,
    reason = "this test samples the desktop as it is, so copying a fixture goes unused here"
)]
mod fixture;
mod support;

use fixture::DESKTOP;
use rinch::testing::TestApp;
use std::path::Path;
use std::time::Duration;

use support::{attributes, has_rates, mount, texts, wait_for};

/// Load's rows' names.
const LOAD_LABELS: &str = "[data-area=load] .rinchmon-apptree-label";

/// Each panel's filter field.
const LOAD_FIELD: &str = "[data-area=load] .rinchmon-filter-field";
const MEM_FIELD: &str = "[data-area=mem] .rinchmon-filter-field";

/// Load's count of the apps and processes that match.
const LOAD_COUNT: &str = "[data-area=load] .rinchmon-filter-count";

/// The desktop's window, once Load's tree shows its apps.
fn mounted() -> TestApp {
    let mut app = mount(&Path::new(DESKTOP).to_string_lossy());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the app trees' rows", |app| {
        !texts(app, LOAD_LABELS).is_empty()
    });
    app
}

/// Switches Load's tree to `mode` (`simple` or `advanced`).
fn switch(app: &mut TestApp, mode: &str) {
    let option = if mode == "simple" {
        "[data-area=load] .rinchmon-mode-option:first-child"
    } else {
        "[data-area=load] .rinchmon-mode-option:last-child"
    };
    app.click_on(option);
    wait_for(app, mode, |app| {
        attributes(app, "[data-area=load] .rinchmon-apptree", "data-mode")
            == [Some(mode.to_owned())]
    });
}

/// What `field` holds.
fn value(app: &TestApp, field: &str) -> String {
    app.query(field)
        .and_then(|field| field.live_value())
        .unwrap_or_default()
}

/// Whether Load's filter field shows.
fn field_shown(app: &TestApp) -> bool {
    attributes(app, "[data-area=load] .rinchmon-filter", "data-shown") == [Some("true".to_owned())]
}

#[test]
fn typing_in_a_panel_filters_its_tree_and_esc_clears_it() {
    let mut app = mounted();
    // Simple mode has no filter: typing in the panel does nothing.
    assert!(!field_shown(&app));
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.type_text("konsole");
    app.settle();
    assert_eq!(value(&app, LOAD_FIELD), "");

    switch(&mut app, "advanced");
    assert!(field_shown(&app));
    let everything = texts(&app, LOAD_LABELS);
    // Typed anywhere in the panel, the keys go to the field, the first
    // with the rest.
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.type_text("KONSOLE");
    assert_eq!(value(&app, LOAD_FIELD), "KONSOLE");
    assert_eq!(value(&app, MEM_FIELD), "", "each panel has its own filter");
    wait_for(&mut app, "the tree to filter", |app| {
        texts(app, LOAD_LABELS).len() < everything.len()
    });
    let labels = texts(&app, LOAD_LABELS);
    assert!(
        labels.iter().any(|label| label == "Konsole"),
        "the app, opened to show what matches: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label.contains("konsole")),
        "its process: {labels:?}"
    );
    // The app, by its name, counted apart from its processes.
    let count = app.text(LOAD_COUNT);
    let (apps, processes) = count.split_once(" · ").expect("two counts");
    assert!(
        apps.ends_with(" app") || apps.ends_with(" apps"),
        "{count:?}"
    );
    assert!(
        processes.ends_with(" process") || processes.ends_with(" processes"),
        "{count:?}"
    );

    // Esc clears it, and the tree shows everything again.
    app.press_key("Escape");
    assert_eq!(value(&app, LOAD_FIELD), "");
    wait_for(&mut app, "the whole tree", |app| {
        texts(app, LOAD_LABELS).len() == everything.len()
    });
    assert_eq!(app.text(LOAD_COUNT), "");

    // Nothing matching says so.
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.type_text("no such thing");
    wait_for(&mut app, "no rows", |app| {
        texts(app, LOAD_LABELS).is_empty()
    });
    assert_eq!(app.text(LOAD_COUNT), "no match");

    // Simple clears the filter and hides the field.
    switch(&mut app, "simple");
    assert!(!field_shown(&app));
    assert_eq!(value(&app, LOAD_FIELD), "");
    wait_for(&mut app, "the apps again", |app| {
        !texts(app, LOAD_LABELS).is_empty()
    });
}

/// Whether Load shows a row labelled `label` (exactly) and one whose label
/// holds `part`.
fn shows(app: &TestApp, label: &str, part: &str) -> (bool, bool) {
    let labels = texts(app, LOAD_LABELS);
    (
        labels.iter().any(|shown| shown == label),
        labels
            .iter()
            .any(|shown| shown != label && shown.contains(part)),
    )
}

#[test]
fn a_row_the_filter_opened_stays_closed_until_the_filter_changes() {
    let mut app = mounted();
    switch(&mut app, "advanced");
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.type_text("konsole");
    wait_for(&mut app, "Konsole opened to its process", |app| {
        shows(app, "Konsole", "konsole") == (true, true)
    });

    // Closed by the reader, the app stays closed sample after sample.
    let konsole = app
        .query_all(LOAD_LABELS)
        .into_iter()
        .find(|label| app.text(label) == "Konsole")
        .expect("the Konsole row");
    app.click_on(&konsole);
    wait_for(&mut app, "Konsole closed", |app| {
        shows(app, "Konsole", "konsole") == (true, false)
    });
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        app.settle();
        assert_eq!(shows(&app, "Konsole", "konsole"), (true, false));
    }

    // Backspace, with the focus on the row rather than in the field,
    // changes the filter, and the changed filter opens the app again.
    assert_ne!(
        app.focused().map(|node| node.node_id()),
        app.query(LOAD_FIELD).map(|node| node.node_id())
    );
    app.press_key("Backspace");
    assert_eq!(value(&app, LOAD_FIELD), "konsol");
    wait_for(&mut app, "Konsole opened again", |app| {
        shows(app, "Konsole", "konsole") == (true, true)
    });

    // Esc, with the focus on a row, clears the filter.
    app.click_on(&konsole);
    app.press_key("Escape");
    assert_eq!(value(&app, LOAD_FIELD), "");
    assert_eq!(app.text(LOAD_COUNT), "");
}

#[test]
fn a_row_menu_over_a_filtered_tree_hears_the_keys_first() {
    let mut app = mounted();
    switch(&mut app, "advanced");
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.type_text("konsole");
    wait_for(&mut app, "Konsole opened to its process", |app| {
        shows(app, "Konsole", "konsole") == (true, true)
    });
    // Its process's menu, from a right-click: the focus stays in the panel.
    let process = app
        .query_all(LOAD_LABELS)
        .into_iter()
        .find(|label| {
            let text = app.text(label);
            text != "Konsole" && text.contains("konsole")
        })
        .expect("the konsole process's row");
    let (x, y) = app.center(&process);
    app.right_click(x, y);
    wait_for(&mut app, "its menu", |app| {
        !app.query_all(".rinchmon-row-menu").is_empty()
    });
    // A key typed with the menu open is not the filter's, and Esc closes
    // the menu, leaving the filter as it was.
    app.type_text("z");
    app.press_key("Escape");
    wait_for(&mut app, "the menu to close", |app| {
        app.query_all(".rinchmon-row-menu").is_empty()
    });
    assert_eq!(value(&app, LOAD_FIELD), "konsole");

    // Closed by a click beside it, the menu gives the keys back.
    app.right_click(x, y);
    wait_for(&mut app, "its menu again", |app| {
        !app.query_all(".rinchmon-row-menu").is_empty()
    });
    app.click_on(".rinchmon-row-menu-backdrop");
    wait_for(&mut app, "the menu to close", |app| {
        app.query_all(".rinchmon-row-menu").is_empty()
    });
    app.click_on("[data-area=load] .rinchmon-panel-title");
    app.press_key("Backspace");
    assert_eq!(value(&app, LOAD_FIELD), "konsol");
    // With it closed, Esc clears the filter again.
    app.press_key("Escape");
    assert_eq!(value(&app, LOAD_FIELD), "");
}
