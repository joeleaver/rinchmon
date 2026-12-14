//! The frames a display draws while a sample's dials and bars ease.
//!
//! rinch's test harness keeps its own clock, which moves only when told
//! to, so a test that only settles never runs a transition: a budget
//! measured that way is of a window that never eases. [`play`] moves the
//! clock through the frames a high-refresh display would draw after a
//! sample, and says whether a dial and a bar were caught part of the way
//! to their new values. A test that plays the frames counts those in a
//! [`Tally`] and [`Tally::check`]s that both were caught, so it can't pass
//! on a window whose transitions stopped running.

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

/// When in an ease to look at the first dial and bar: well inside the
/// stylesheet's 250 ms, where an ease that runs has them between their two
/// values.
const MID_EASE: Duration = Duration::from_millis(100);

/// The first dial's value, the dash offset that draws it.
const DIAL: &str = ".rinchmon-gauge-fill";

/// The Load card's bar's first segment (the share of threads using a
/// CPU), which moves with nearly every sample: its width is a percentage
/// of the bar.
const SEGMENT: &str = "[data-area=load] .rinchmon-capbar > .rinchmon-seg";

/// How far, in logical pixels, a segment's width mid-ease must be from its
/// width at rest to count as on its way there: rinch lays boxes out on
/// whole pixels, so more than a pixel.
const BAR_SLACK: f32 = 1.5;

/// What [`play`] caught part of the way to a new sample.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Eased {
    /// The first dial was between its old and new value.
    pub(crate) dial: bool,
    /// The Load bar's first segment was between its old and new width.
    pub(crate) bar: bool,
}

/// How many plays caught a dial easing, and how many a bar.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tally {
    dials: usize,
    bars: usize,
}

impl Tally {
    /// Counts what one play caught.
    pub(crate) fn add(&mut self, eased: Eased) {
        self.dials += usize::from(eased.dial);
        self.bars += usize::from(eased.bar);
    }

    /// Reports the counts, and fails the test unless a dial and a bar were
    /// each caught easing at least once: otherwise the easing frames ran no
    /// transition, and the test measured a window that doesn't ease.
    /// `rounds` names what a play was, for the report ("rounds",
    /// "seconds").
    pub(crate) fn check(&self, rounds: &str) {
        eprintln!(
            "a dial caught easing in {} {rounds}, a bar in {}",
            self.dials, self.bars
        );
        assert!(
            self.dials > 0,
            "no dial was ever caught easing to a new sample: the easing frames ran no \
             transition, so this measured a window that doesn't ease"
        );
        assert!(
            self.bars > 0,
            "no bar was ever caught easing to a new sample: the easing frames ran no \
             width transition, so this measured a window whose bars snap"
        );
    }
}

/// Plays the frames of the eases the last sample started, one display
/// frame at a time on the harness's clock: each step is a turn of the
/// loop, which draws a frame when an ease moved something visible.
///
/// Returns what was part of the way to its value [`MID_EASE`] in. The
/// first dial was if it was drawn then somewhere other than where its
/// style asks, read at the same moment (a sample may land while the frames
/// play). The Load bar's first segment was if its width then differs from
/// its width once the frames end, its style unchanged in between: the
/// width it comes to rest at is not simply the share its style asks for,
/// because a bar whose shares add up to more than its track squeezes its
/// segments. Each is false when the sample left it where it was, and every
/// time when transitions don't run. Looking reads three style attributes,
/// the dial's computed style (which rinch writes out whole) and two boxes
/// a sample, against the 58 frames played around it; the CPU budgets count
/// it with them.
pub(crate) fn play(app: &mut TestApp) -> Eased {
    let frame = Duration::from_secs(1) / DISPLAY_HZ;
    let mut played = Duration::ZERO;
    let mut dial = false;
    let mut segment_mid = None;
    while played < EASE_WINDOW {
        app.advance_time(frame);
        played += frame;
        if played >= MID_EASE && played < MID_EASE + frame {
            dial = dial_easing(app);
            segment_mid = segment(app);
        }
    }
    let bar = match (segment_mid, segment(app)) {
        (Some((style, mid)), Some((rest_style, rest))) => {
            style == rest_style && (mid - rest).abs() > BAR_SLACK
        }
        _ => false,
    };
    Eased { dial, bar }
}

/// Whether the first dial is drawn somewhere other than where its style
/// asks: on its way there.
fn dial_easing(app: &TestApp) -> bool {
    let Some(dial) = app.query(DIAL) else {
        return false;
    };
    let asked = app
        .attribute(&dial, "style")
        .and_then(|style| number(style.rsplit("stroke-dashoffset:").next()?));
    let drawn = app
        .computed_style(&dial, "stroke-dashoffset")
        .and_then(|value| number(value.strip_suffix("px")?));
    matches!((drawn, asked), (Some(drawn), Some(asked)) if (drawn - asked).abs() > 0.01)
}

/// The Load bar's first segment: its style attribute, and its width as
/// laid out now, in logical pixels. The width is read from the segment's
/// box, not its computed style, whose spelling for a length is rinch's
/// internal one.
fn segment(app: &TestApp) -> Option<(String, f32)> {
    let segment = app.query(SEGMENT)?;
    let style = app.attribute(&segment, "style")?;
    Some((style, app.bounds(&segment).width))
}

/// A number as a style writes it, without its unit.
fn number(text: &str) -> Option<f64> {
    text.trim().parse().ok()
}
