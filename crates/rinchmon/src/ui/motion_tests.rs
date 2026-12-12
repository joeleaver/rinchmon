//! A dial eases to a new sample: its value is a dash along its whole
//! track (`pathLength` 100), so a sample changes only the dash's offset,
//! which the stylesheet transitions, and never the path.
//!
//! What the eased values are mid-way can't be read in rinch's test harness
//! yet (joeleaver/rinch#3333), and a bar's percentage width doesn't ease in
//! rinch yet (joeleaver/rinch#2051); the tests of the easing itself, and of
//! reduced motion turning it off, come with the rinch bump that fixes them.

use rinch::prelude::*;
use rinch::testing::TestApp;

use super::gauge::{Ring, dial, rings};
use crate::STYLESHEET;

#[test]
fn a_dial_draws_its_value_as_a_dash_along_its_track() {
    let value = Signal::new(Some(20.0));
    let ring = Signal::new(Some(0.5));
    let mut app = TestApp::mount(move |__scope: &mut RenderScope| {
        let main = dial(
            __scope,
            Memo::new(|| "CPU"),
            Memo::new(move || value.get()),
            "%",
            None,
        );
        let share = Memo::new(move || ring.get());
        let stroke = "stroke: red";
        let psi = rings(__scope, "PSI", [Ring { share, stroke }; 3]);
        rsx! { div { style { {STYLESHEET} } div { id: "dial", {main} } div { id: "rings", {psi} } } }
    });
    app.settle();

    for gauge in ["#dial", "#rings"] {
        let paths = app.query_all(&format!("{gauge} path"));
        let fills = app.query_all(&format!("{gauge} path.rinchmon-gauge-fill"));
        assert_eq!(
            paths.len(),
            fills.len() * 2,
            "{gauge}: a track under each value"
        );
        for (track, fill) in paths.iter().zip(&fills) {
            assert_eq!(
                app.attribute(fill, "d"),
                app.attribute(track, "d"),
                "{gauge}: the value runs along the whole track, which never changes"
            );
            assert_eq!(app.attribute(fill, "pathLength").as_deref(), Some("100"));
        }
    }
    let dial_fill = app
        .query("#dial .rinchmon-gauge-fill")
        .expect("the dial's value");
    let style = |app: &TestApp| app.attribute(&dial_fill, "style").unwrap_or_default();
    assert!(
        style(&app).ends_with("stroke-dashoffset: 80.00"),
        "{}",
        style(&app)
    );
    let track_d = app.attribute(&dial_fill, "d");

    value.set(Some(75.0));
    app.settle();
    assert!(
        style(&app).ends_with("stroke-dashoffset: 25.00"),
        "{}",
        style(&app)
    );
    assert_eq!(
        app.attribute(&dial_fill, "d"),
        track_d,
        "a new value leaves the path alone"
    );
    let ring_fill = app
        .query("#rings .rinchmon-gauge-fill")
        .expect("a ring's value");
    assert_eq!(
        app.attribute(&ring_fill, "style").as_deref(),
        Some("stroke: red; stroke-dashoffset: 50.00")
    );
}
