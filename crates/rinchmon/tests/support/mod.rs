//! What the window tests share: mounting the window on a fixture, and
//! reading what it shows.

use std::time::{Duration, Instant};

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::Settings;
use rinchmon::ui::window;
use rinchmon_probe::Source;
use rinchmon_probe::sampler::Config;

/// Samples every few milliseconds, sensors included, so a test sees several
/// at once.
pub(crate) const QUICK: Config = Config {
    interval: Duration::from_millis(5),
    sensors_interval: Duration::from_millis(5),
};

/// The overview of `source`, sampled as `config` says.
pub(crate) fn mount_with(source: &str, config: Config) -> TestApp {
    let source = Source::at(source);
    TestApp::builder(move |scope| window(scope, &source, Settings::default(), Some(config), None))
        .window_props(window_props(&Settings::default()))
        .theme(ThemeProviderProps::default())
        .mount()
}

/// The overview of `source`, sampled quickly.
pub(crate) fn mount(source: &str) -> TestApp {
    mount_with(source, QUICK)
}

/// Runs the app's loop until `ready` holds, as the sampler's frames arrive.
pub(crate) fn wait_for(app: &mut TestApp, what: &str, ready: impl Fn(&TestApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.settle();
        if ready(app) {
            return;
        }
        assert!(Instant::now() < deadline, "no {what} after 20 s");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The text of every node `selector` finds.
pub(crate) fn texts(app: &TestApp, selector: &str) -> Vec<String> {
    app.query_all(selector)
        .iter()
        .map(|node| app.text(node))
        .collect()
}

/// The `name` attribute of every node `selector` finds.
pub(crate) fn attributes(app: &TestApp, selector: &str, name: &str) -> Vec<Option<String>> {
    app.query_all(selector)
        .iter()
        .map(|node| app.attribute(node, name))
        .collect()
}

/// Whether the Load figure shows a value: from the second sample on.
pub(crate) fn has_rates(app: &TestApp) -> bool {
    texts(app, "[data-area=load] .rinchmon-figure")
        .first()
        .is_some_and(|figure| figure != "–")
}
