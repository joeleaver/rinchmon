//! The stylesheet's motion: a dial's value, a dash along its track, eases
//! to a new sample over a quarter second, and doesn't move at all when the
//! desktop asks for reduced motion.
//!
//! The dial is the stylesheet's `rinchmon-gauge-fill` path with an offset
//! in its style attribute, as `ui::gauge` draws it (its own tests check
//! that it does). Reduced motion is a process-wide setting
//! (`rinch::set_reduced_motion`), so this binary holds one test that sets
//! it each way in turn: tests run in parallel, and another test here would
//! see whichever way it was last set.
//!
//! A bar's width is a percentage, and rinch doesn't yet ease a percentage
//! width (joeleaver/rinch#2051): the bars' easing is tested with the rinch
//! bump that fixes it.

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

#[test]
fn a_dial_eases_unless_reduced_motion_is_asked_for() {
    rinch::set_reduced_motion(Some(false));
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
}
