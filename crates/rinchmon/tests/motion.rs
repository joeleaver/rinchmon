//! The stylesheet's motion: a dial's value, a dash along its track, and a
//! bar's width, a percentage of its track, ease to a new sample over a
//! quarter second, and don't move at all when the desktop asks for reduced
//! motion.
//!
//! The dial is the stylesheet's `rinchmon-gauge-fill` path with an offset
//! in its style attribute, as `ui::gauge` draws it (its own tests check
//! that it does); a bar is each of the stylesheet's bar classes with a
//! percentage width in its style attribute, as `ui::text::Width` writes it.
//! Reduced motion is a process-wide setting (`rinch::set_reduced_motion`),
//! so this binary holds one test that sets it each way in turn: tests run
//! in parallel, and another test here would see whichever way it was last
//! set.

use std::time::Duration;

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::STYLESHEET;

/// A dial's value at `offset`, which `offset` moves.
fn dial(offset: Signal<f64>) -> TestApp {
    let mut app = TestApp::mount(move |__scope: &mut RenderScope| {
        rsx! {
            div {
                style { {STYLESHEET} }
                svg { viewBox: "0 0 64 64",
                    path { id: "fill", class: "rinchmon-gauge-fill", d: "M8 40 A25 25 0 1 1 56 40",
                        pathLength: "100", style: {move || format!("stroke-dashoffset: {:.2}", offset.get())} }
                }
            }
        }
    });
    app.settle();
    app
}

/// The dial's offset as rinch has it now, a running transition included.
fn offset(app: &TestApp) -> f64 {
    let value = app.computed_style("#fill", "stroke-dashoffset");
    value
        .as_deref()
        .and_then(|value| value.strip_suffix("px"))
        .and_then(|px| px.parse().ok())
        .unwrap_or_else(|| panic!("an offset in px, not {value:?}"))
}

/// The stylesheet's classes for a bar's filled part, each given a width in
/// its style attribute.
const BARS: [&str; 4] = [
    "rinchmon-seg",
    "rinchmon-meter-fill",
    "rinchmon-temp-fill",
    "rinchmon-capbar-part",
];

/// The width of the track a bar fills, in logical pixels.
const TRACK: f32 = 200.0;

/// A bar of class `class` filling `share` percent of a track [`TRACK`]
/// wide, which `share` moves.
fn bar(class: &'static str, share: Signal<f64>) -> TestApp {
    let mut app = TestApp::mount(move |__scope: &mut RenderScope| {
        rsx! {
            div {
                style { {STYLESHEET} }
                div { style: "display: flex; width: 200px; height: 10px",
                    div { id: "bar", class: class,
                        style: {move || format!("width: {:.2}%; height: 10px", share.get())} }
                }
            }
        }
    });
    app.settle();
    app
}

/// The bar's width as laid out now, a running transition included.
fn width(app: &TestApp) -> f32 {
    app.bounds("#bar").width
}

/// Checks that a bar of each class eases from 80 % to 20 % of its track,
/// or, under reduced motion, is there at once.
fn bars_move(reduced: bool) {
    for class in BARS {
        let share = Signal::new(80.0);
        let mut app = bar(class, share);
        assert_eq!(width(&app), 0.8 * TRACK, "{class} starts at 80 %");
        share.set(20.0);
        app.settle();
        app.advance_time(Duration::from_millis(100));
        let mid = width(&app);
        if reduced {
            assert_eq!(
                mid,
                0.2 * TRACK,
                "{class} doesn't ease under reduced motion"
            );
            continue;
        }
        assert!(
            0.2 * TRACK + 1.0 < mid && mid < 0.8 * TRACK - 1.0,
            "{class} eased part of the way: {mid}"
        );
        app.advance_time(Duration::from_millis(200));
        assert_eq!(
            width(&app),
            0.2 * TRACK,
            "{class} is there after a quarter second"
        );
    }
}

#[test]
fn dials_and_bars_ease_unless_reduced_motion_is_asked_for() {
    rinch::set_reduced_motion(Some(false));
    bars_move(false);
    let value = Signal::new(80.0);
    let mut app = dial(value);
    assert_eq!(
        app.computed_style("#fill", "stroke-dasharray").as_deref(),
        Some("100px, 200px"),
        "one dash the whole arc long, and a gap long enough that no second shows"
    );
    assert_eq!(offset(&app), 80.0);
    value.set(25.0);
    app.settle();
    app.advance_time(Duration::from_millis(100));
    let mid = offset(&app);
    assert!(25.0 < mid && mid < 80.0, "eased part of the way: {mid}");
    app.advance_time(Duration::from_millis(200));
    assert_eq!(offset(&app), 25.0, "there after a quarter second");

    rinch::set_reduced_motion(Some(true));
    let value = Signal::new(80.0);
    let mut app = dial(value);
    value.set(25.0);
    app.settle();
    app.advance_time(Duration::from_millis(16));
    assert_eq!(offset(&app), 25.0, "no easing under reduced motion");
    bars_move(true);
}
