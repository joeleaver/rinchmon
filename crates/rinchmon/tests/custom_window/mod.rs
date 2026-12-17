//! What the window tests of the layout file's own cards share: mounting
//! the window with a layout file, changing a fixture's files as the
//! kernel does, and reading the cards.

use std::path::Path;

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::Settings;
use rinchmon::ui::window;
use rinchmon_probe::Source;

use crate::support::{QUICK, attributes};

/// The places of a file showing Load, and the card `id` below it.
pub(crate) fn beside_load(id: &str) -> String {
    format!(
        "version = 1\n\
         [[place]]\nstock = \"load\"\nat = [0, 0, 12, 9]\n\
         [[place]]\ncard = \"{id}\"\nat = [0, 9, 12, 6]\n"
    )
}

/// The window on the machine at `root`, its settings in `folder`, with
/// the layout file `layout`.
pub(crate) fn mounted(root: &Path, folder: &Path, layout: &str) -> TestApp {
    std::fs::write(folder.join("layout.toml"), layout)
        .unwrap_or_else(|error| panic!("the layout file written: {error}"));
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

/// Writes `text` to `path` whole, as the kernel's files change: the
/// sampler, reading meanwhile, sees the old text or the new.
pub(crate) fn replace(path: &Path, text: &str) {
    let new = path.with_extension("new");
    std::fs::write(&new, text).unwrap_or_else(|error| panic!("{} written: {error}", new.display()));
    std::fs::rename(&new, path)
        .unwrap_or_else(|error| panic!("{} replaced: {error}", path.display()));
}

/// The `name` attribute of every node `selector` finds, with none as "".
pub(crate) fn attribute(app: &TestApp, selector: &str, name: &str) -> Vec<String> {
    attributes(app, selector, name)
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect()
}

/// Whether the card `id`'s graphs have lines, and each line of a device
/// that is there has points.
pub(crate) fn lines_drawn(app: &TestApp, id: &str) -> bool {
    let lines = attribute(
        app,
        &format!("[data-custom={id}] .rinchmon-widget-graph path[stroke-linejoin=round]"),
        "d",
    );
    let gone = attribute(
        app,
        &format!("[data-custom={id}] .rinchmon-legend-item"),
        "data-gone",
    );
    !lines.is_empty()
        && lines.len() == gone.len()
        && lines
            .iter()
            .zip(&gone)
            .all(|(d, gone)| gone == "true" || d.starts_with('M'))
}
