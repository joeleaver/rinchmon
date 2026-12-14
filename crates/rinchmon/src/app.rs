//! The rinchmon window and what it shows.

use rinch::prelude::*;

use rinchmon_probe::Source;

use crate::settings::{self, Settings};
use crate::ui::{opening_size, window};

/// The window's title.
pub const TITLE: &str = "rinchmon";

/// The window's Wayland app id (and X11 `WM_CLASS`), which ties it to its
/// `.desktop` entry and icon: reverse-DNS, as the desktop entry spec asks,
/// and the name that entry and the icons under `assets/icons/hicolor` ship
/// under. Set explicitly so it does not follow the executable's name, and
/// set once, in the crate's build script.
pub const APP_ID: &str = env!("RINCHMON_APP_ID");

/// The window icon: the logo (`assets/icons/hicolor/scalable/apps/`, named
/// [`APP_ID`]) drawn 256 pixels a side as a PNG, by the build script. rinch
/// sets it as the window's icon on X11. On Wayland, where a window has no
/// icon of its own, the compositor finds it through the desktop entry named
/// after the app id. Unless a system-wide entry for the app id is installed,
/// rinch writes a copy of this PNG to `$XDG_DATA_HOME/rinch/icons` and a
/// hidden entry naming it to `$XDG_DATA_HOME/applications` when the window
/// first opens, under X11 too.
pub const WINDOW_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/window-icon.png"));

/// The window: titled, with the app id and icon, and sized to show the whole
/// overview at the zoom `settings` remember, or at 100 %.
#[must_use]
pub fn window_props(settings: &Settings) -> WindowProps {
    let (width, height) = opening_size(settings.zoom.unwrap_or(1.0));
    WindowProps {
        title: TITLE.to_owned(),
        app_id: Some(APP_ID.to_owned()),
        icon: Some(WINDOW_ICON),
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
