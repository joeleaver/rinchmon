//! The frames a display draws while a sample's dials ease (and its bars,
//! once rinch eases a percentage width: joeleaver/rinch#2051).
//!
//! rinch's test harness keeps its own clock, which moves only when told
//! to, so a test that only settles never runs a transition: a budget
//! measured that way is of a window that never eases. [`play`] moves the
//! clock through the frames a high-refresh display would draw after a
//! sample.

use std::time::Duration;

use rinch::testing::TestApp;

/// The display rate whose frames an ease is drawn at: a high-refresh
/// desktop display, the costly case the budgets must hold on. rinch draws
/// a frame only when an animated value's painted output changes, so this
/// is the most an ease can draw, never a count it is held to.
const DISPLAY_HZ: u32 = 144;

/// How long after a sample to keep drawing frames: longer than the
/// stylesheet's longest transition (250 ms), so every ease ends inside it.
const EASE_WINDOW: Duration = Duration::from_millis(400);

/// Plays the frames of the eases the last sample started, one display
/// frame at a time on the harness's clock: each step is a turn of the
/// loop, which draws a frame when an ease moved something visible.
pub(crate) fn play(app: &mut TestApp) {
    let frame = Duration::from_secs(1) / DISPLAY_HZ;
    let mut played = Duration::ZERO;
    while played < EASE_WINDOW {
        app.advance_time(frame);
        played += frame;
    }
}
