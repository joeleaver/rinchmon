//! The overview drawn from the layout file beside the settings: each card
//! in its place, a card of a later rinchmon kept in its own, and a file
//! this build can't show replaced by the default with a notice.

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

/// The window on the desktop fixture, its settings file in `folder`.
fn mount_beside(folder: &Path) -> TestApp {
    let source = Source::at(DESKTOP);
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
    assert_eq!(texts(&app, ".rinchmon-notice"), Vec::<String>::new());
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
    assert_eq!(
        attributes(&app, ".rinchmon-grid", "style"),
        [Some(
            "grid-template-rows: repeat(13, minmax(min-content, 1fr))".to_owned()
        )]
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
    let notice = texts(&app, ".rinchmon-notice");
    assert_eq!(notice.len(), 1);
    assert!(notice[0].contains("from a newer rinchmon"), "{notice:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 2\n");
}
