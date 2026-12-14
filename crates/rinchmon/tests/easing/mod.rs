//! The frames a display draws while a sample's dials ease (and its bars,
//! once rinch eases a percentage width: joeleaver/rinch#2051).
//!
//! rinch's test harness keeps its own clock, which moves only when told
//! to, so a test that only settles never runs a transition: a budget
//! measured that way is of a window that never eases. [`play`] moves the
//! clock through the frames a high-refresh display would draw after a
//! sample, and says whether a dial was caught part of the way to its new
//! value: a test that plays the frames checks that some did, so it can't
//! pass on a window whose transitions stopped running.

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

/// When in an ease to look at the first dial: well inside the stylesheet's
/// 250 ms, where an ease that runs has the dial between its two values.
const MID_EASE: Duration = Duration::from_millis(100);

/// The first dial's value, the dash offset that draws it.
const DIAL: &str = ".rinchmon-gauge-fill";

/// Plays the frames of the eases the last sample started, one display
/// frame at a time on the harness's clock: each step is a turn of the
/// loop, which draws a frame when an ease moved something visible.
///
/// Returns whether the first dial was part of the way to its value
/// [`MID_EASE`] in: its offset as drawn then differed from the one its
/// style asks for, read at the same moment (a sample may land while the
/// frames play). False when the sample left the dial where it was, and
/// every time when transitions don't run. Looking reads the dial's style
/// attribute and its computed style (which rinch writes out whole) once a
/// sample, against the 58 frames played around it; the CPU budgets count
/// it with them.
pub(crate) fn play(app: &mut TestApp) -> bool {
    let frame = Duration::from_secs(1) / DISPLAY_HZ;
    let mut played = Duration::ZERO;
    let mut eased = false;
    while played < EASE_WINDOW {
        app.advance_time(frame);
        played += frame;
        if played >= MID_EASE && played < MID_EASE + frame {
            eased = easing_now(app);
        }
    }
    eased
}

/// Whether the first dial is drawn somewhere other than where its style
/// asks: on its way there.
fn easing_now(app: &TestApp) -> bool {
    let Some(dial) = app.query(DIAL) else {
        return false;
    };
    let asked = app
        .attribute(&dial, "style")
        .and_then(|style| offset(style.rsplit("stroke-dashoffset:").next()?));
    let drawn = app
        .computed_style(&dial, "stroke-dashoffset")
        .and_then(|value| offset(value.strip_suffix("px")?));
    matches!((drawn, asked), (Some(drawn), Some(asked)) if (drawn - asked).abs() > 0.01)
}

/// A dash offset written as a number of pixels.
fn offset(text: &str) -> Option<f64> {
    text.trim().parse().ok()
}
