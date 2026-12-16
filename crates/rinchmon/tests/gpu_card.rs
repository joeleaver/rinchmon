//! A GPU card's graph takes no height from its drawing's shape, whatever
//! history it is set to keep.
//!
//! The graph sits in the card's main column, beside the list of what holds
//! the GPU's VRAM. A graph whose height followed its drawing's shape would
//! be its width times the drawing's height over its width. Two minutes kept
//! at a sample every five seconds is a narrow drawing, so that graph would
//! be several times taller than the window. The overview scrolls, so
//! nothing else would bound it, and every card at the opening size would
//! sit far above the GPU row's end.

#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts the desktop fixture, never a copied tree"
)]
mod fixture;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts with settings of its own"
)]
mod support;

use fixture::DESKTOP;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::{Interval, Keep, Settings};
use rinchmon::ui::window;
use rinchmon_probe::Source;
use support::{QUICK, has_rates, wait_for};

/// The desktop's window, keeping two minutes of a sample every five
/// seconds: the narrowest drawing the settings offer.
fn mounted() -> TestApp {
    let settings = Settings {
        interval: Interval::FiveSeconds,
        keep: Keep::TwoMinutes,
        ..Settings::default()
    };
    let source = Source::at(DESKTOP);
    let mut app =
        TestApp::builder(move |scope| window(scope, &source, settings, Some(QUICK), None))
            .window_props(window_props(&settings))
            .theme(ThemeProviderProps::default())
            .mount();
    wait_for(&mut app, "rates", has_rates);
    app
}

#[test]
fn a_gpu_cards_graph_keeps_the_overview_inside_the_window_at_its_opening_size() {
    let app = mounted();
    let graphs: Vec<f32> = app
        .query_all(".rinchmon-gpu-main .rinchmon-graph")
        .iter()
        .map(|graph| app.bounds(graph).height)
        .collect();
    assert!(!graphs.is_empty(), "the desktop shows no GPU card");
    let overview = app.query_all(".rinchmon-overview").remove(0);
    assert!(
        overview.scroll_height() <= overview.client_height() + 0.5,
        "the overview scrolls at its opening size: {} of {}, the GPU cards' graphs {graphs:?} high",
        overview.scroll_height(),
        overview.client_height()
    );
}
