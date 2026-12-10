//! The rinchmon window and what it shows.

use rinch::prelude::*;

use rinchmon_probe::Source;
use rinchmon_probe::sampler::Config;

use crate::overview::overview;

/// The window's title.
pub const TITLE: &str = "rinchmon";

/// The window's Wayland app id (and X11 `WM_CLASS`), which ties it to its
/// `.desktop` entry and icon: reverse-DNS, as the desktop entry spec asks,
/// and the name that entry will ship under. Set explicitly so it does not
/// follow the executable's name.
pub const APP_ID: &str = "io.github.joeleaver.rinchmon";

/// How many samples each graph keeps: two minutes at one a second.
///
/// The sensors, read less often, keep as many reads as cover the same time
/// ([`sensor_capacity`](crate::overview::sensor_capacity)).
pub const HISTORY_CAPACITY: usize = 120;

/// The window rinchmon opens.
#[must_use]
pub fn window_props() -> WindowProps {
    WindowProps {
        title: TITLE.to_owned(),
        app_id: Some(APP_ID.to_owned()),
        width: 960,
        height: 640,
        ..WindowProps::default()
    }
}

/// The window's content: the [`overview`] of this machine, sampled every
/// second.
#[component]
pub fn root() -> NodeHandle {
    overview(__scope, &Source::live(), Config::default())
}
