//! The rinchmon window and what it shows.

use rinch::prelude::*;

use rinchmon_probe::Source;

use crate::settings::{self, Settings};
use crate::ui::{opening_size, window};

/// The window's title.
pub const TITLE: &str = "rinchmon";

/// The window's Wayland app id (and X11 `WM_CLASS`), which ties it to its
/// `.desktop` entry and icon: reverse-DNS, as the desktop entry spec asks,
/// and the name that entry will ship under. Set explicitly so it does not
/// follow the executable's name.
pub const APP_ID: &str = "io.github.joeleaver.rinchmon";

/// The window: titled, with the app id, and sized to show the whole
/// overview at the zoom `settings` remember, or at 100 %.
#[must_use]
pub fn window_props(settings: &Settings) -> WindowProps {
    let (width, height) = opening_size(settings.zoom.unwrap_or(1.0));
    WindowProps {
        title: TITLE.to_owned(),
        app_id: Some(APP_ID.to_owned()),
        width,
        height,
        ..WindowProps::default()
    }
}

/// The window's content: this machine, sampled as the kept settings say.
#[component]
pub fn root() -> NodeHandle {
    window(
        __scope,
        &Source::live(),
        Settings::load(),
        None,
        settings::file(),
    )
}
