//! The overview drawn from the layout file beside the settings: each card
//! in its place, a card of a later rinchmon kept in its own, and a file
//! this build can't show replaced by the default with a notice under the
//! bar. A GPU card on a machine with no GPU leaves no empty band.

#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts the desktop fixture, never a copied tree"
)]
mod fixture;
#[expect(
    dead_code,
    reason = "the shared test helpers are compiled into each test target, and this one uses only some"
)]
mod support;

use std::path::Path;

use fixture::DESKTOP;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::Settings;
use rinchmon::ui::window;
use rinchmon_probe::Source;
use support::{QUICK, attributes, has_rates, texts, wait_for};

/// A hand-built 2-thread virtual machine with no GPU.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// The window on the desktop fixture, its settings file in `folder`.
fn mount_beside(folder: &Path) -> TestApp {
    mount_on(DESKTOP, folder)
}

/// The window on the machine fixture at `root`, its settings file in
/// `folder`.
fn mount_on(root: &str, folder: &Path) -> TestApp {
    let source = Source::at(root);
    let settings = folder.join("settings.toml");
    TestApp::builder(move |scope| {
        window(
            scope,
            &source,
            Settings::default(),
            Some(QUICK),
            Some(settings.clone()),
        )
    })
    .window_props(window_props(&Settings::default()))
    .theme(ThemeProviderProps::default())
    .mount()
}

/// The cards in the order the layout places them, with their grid areas.
fn places(app: &TestApp) -> Vec<(Option<String>, Option<String>)> {
    attributes(app, ".rinchmon-place", "data-card")
        .into_iter()
        .zip(attributes(app, ".rinchmon-place", "style"))
        .collect()
}

#[test]
fn with_no_file_the_default_layout_is_drawn() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    let shown = places(&app);
    let cards: Vec<_> = shown
        .iter()
        .filter_map(|(card, _)| card.as_deref())
        .collect();
    assert_eq!(
        cards,
        [
            "glance",
            "load",
            "temperatures",
            "pressure",
            "memory",
            "network",
            "disks",
            "gpu"
        ]
    );
    assert_eq!(
        shown[2].1.as_deref(),
        Some("grid-area: 3 / 9 / span 4 / span 4")
    );
    assert_eq!(texts(&app, ".rinchmon-layout-notice"), Vec::<String>::new());
    assert!(
        !folder.path().join("layout.toml").exists(),
        "nothing is written until the user changes something"
    );
}

#[test]
fn a_file_places_the_cards_and_keeps_one_it_cannot_show() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("layout.toml"),
        "version = 1\n\
         [[place]]\nstock = \"load\"\nat = [0, 0, 12, 9]\n\
         [[place]]\ncard = \"each-fan\"\nat = [0, 9, 6, 4]\n\
         [[place]]\nstock = \"network\"\nat = [6, 9, 6, 4]\n",
    )
    .unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    assert_eq!(
        places(&app),
        [
            (
                Some("load".to_owned()),
                Some("grid-area: 1 / 1 / span 9 / span 12".to_owned())
            ),
            (
                Some("unknown".to_owned()),
                Some("grid-area: 10 / 1 / span 4 / span 6".to_owned())
            ),
            (
                Some("network".to_owned()),
                Some("grid-area: 10 / 7 / span 4 / span 6".to_owned())
            ),
        ]
    );
    assert_eq!(
        texts(&app, "[data-area=unknown] .rinchmon-panel-title"),
        ["each-fan"]
    );
    assert_eq!(
        texts(&app, "[data-area=unknown] .rinchmon-unknown"),
        ["Not supported by this version"]
    );
    let rows = vec!["minmax(min-content, 1fr)"; 13].join(" ");
    assert_eq!(
        attributes(&app, ".rinchmon-grid", "style"),
        [Some(format!("grid-template-rows: {rows}"))]
    );
}

#[test]
fn a_newer_file_shows_the_default_with_a_notice_and_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("layout.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    assert_eq!(places(&app).len(), 8);
    let notice = texts(&app, ".rinchmon-layout-notice");
    assert_eq!(notice.len(), 1);
    assert!(notice[0].contains("from a newer rinchmon"), "{notice:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 2\n");
}

#[test]
fn the_layout_notice_sits_under_the_bar_above_the_cards() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("layout.toml"), "version = 2\n").unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    app.settle();
    let bar = app.bounds(".rinchmon-bar");
    let notice = app.bounds(".rinchmon-layout-notice");
    let grid = app.bounds(".rinchmon-grid");
    assert!(notice.height > 0.0, "the notice is drawn: {notice:?}");
    assert!(
        notice.y >= bar.y + bar.height - 0.5,
        "the notice {notice:?} is below the bar {bar:?}"
    );
    assert!(
        notice.y + notice.height <= grid.y + 0.5,
        "the notice {notice:?} is above the grid {grid:?}"
    );
    // In the flow, not floating over a card as the action toast does.
    for place in app.query_all(".rinchmon-place") {
        let card = app.bounds(&place);
        let apart = card.height == 0.0
            || card.y >= notice.y + notice.height - 0.5
            || card.y + card.height <= notice.y + 0.5;
        assert!(apart, "the notice {notice:?} overlaps a card at {card:?}");
    }
    assert!(
        app.query_all(".rinchmon-notice").is_empty(),
        "no action toast"
    );
}

#[test]
fn an_unreadable_file_is_moved_aside_and_the_default_drawn() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("layout.toml");
    let text = "version = 1\n[[place]\nstock = \"load\"\n";
    std::fs::write(&path, text).unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    assert_eq!(places(&app).len(), 8, "the default's cards");
    let notice = texts(&app, ".rinchmon-layout-notice");
    assert_eq!(notice.len(), 1);
    assert!(notice[0].contains("could not be read"), "{notice:?}");
    assert!(notice[0].contains("layout.toml.unreadable"), "{notice:?}");
    let aside = folder.path().join("layout.toml.unreadable");
    assert_eq!(
        std::fs::read_to_string(aside).unwrap(),
        text,
        "moved as it was"
    );
    assert!(!path.exists(), "nothing is written in its place");
}

#[test]
fn a_file_of_another_width_shows_the_default_and_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("layout.toml");
    let text = "# sixteen wide\nversion = 1\ncolumns = 16\n\n[[place]]\nstock = \"load\"\nat = [0, 0, 16, 9]\n";
    std::fs::write(&path, text).unwrap();
    let mut app = mount_beside(folder.path());
    wait_for(&mut app, "rates", has_rates);
    assert_eq!(places(&app).len(), 8, "the default's cards");
    let notice = texts(&app, ".rinchmon-layout-notice");
    assert_eq!(notice.len(), 1);
    assert!(notice[0].contains("16 columns wide"), "{notice:?}");
    assert_eq!(std::fs::read(&path).unwrap(), text.as_bytes());
    assert!(!folder.path().join("layout.toml.unreadable").exists());
}

#[test]
fn a_gpu_card_above_the_others_leaves_no_band_with_no_gpu() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("layout.toml"),
        "version = 1\n\
         [[place]]\nstock = \"gpu\"\nat = [0, 0, 12, 4]\n\
         [[place]]\nstock = \"load\"\nat = [0, 4, 12, 9]\n",
    )
    .unwrap();
    let mut app = mount_on(SMALL_VM, folder.path());
    wait_for(&mut app, "rates", has_rates);
    app.settle();
    assert_eq!(
        attributes(&app, ".rinchmon-place[data-card=gpu]", "style"),
        [Some("display: none".to_owned())]
    );
    let rows = attributes(&app, ".rinchmon-grid", "style");
    let rows = rows[0].as_deref().unwrap_or_default();
    assert!(
        rows.starts_with("grid-template-rows: 0px 0px 0px 0px minmax(min-content, 1fr)"),
        "{rows}"
    );
    let grid = app.bounds(".rinchmon-grid");
    let load = app.bounds(".rinchmon-place[data-card=load]");
    assert!(
        (load.y - grid.y).abs() < 0.5,
        "Load {load:?} is at the top of the grid {grid:?}"
    );
    assert!(
        (load.y + load.height - (grid.y + grid.height)).abs() < 0.5,
        "Load {load:?} fills the grid {grid:?}"
    );
}
