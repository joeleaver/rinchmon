//! A graph mounted in rinch's headless test harness with missing samples:
//! its lines and bands break there, and a missing latest value is a dash.

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::graph::{Graph, GraphKind, GraphSpec, Palette, Samples, Scale, SeriesSpec, Unit};

/// A spec of `series` series named after their index.
fn spec(kind: GraphKind, series: usize) -> GraphSpec {
    GraphSpec {
        title: "Gaps".to_owned(),
        kind,
        scale: Scale::Fixed(100.0),
        unit: Unit::Plain,
        series: (0..series)
            .map(|which| SeriesSpec {
                label: format!("S{which}"),
                colour: Palette::Blue,
            })
            .collect(),
    }
}

/// Samples holding `rows`, one value per series each.
fn samples(rows: &[&[f64]]) -> Signal<Samples> {
    let mut samples = Samples::new(rows[0].len(), 8);
    for row in rows {
        assert!(samples.push(row).is_ok(), "each row has a value per series");
    }
    Signal::new(samples)
}

#[component]
fn line_with_a_gap() -> NodeHandle {
    let nan = f64::NAN;
    let samples = samples(&[&[10.0], &[20.0], &[nan], &[30.0], &[nan]]);
    rsx! { div { Graph { spec: spec(GraphKind::Line, 1), samples: samples } } }
}

#[component]
fn stack_with_a_gap() -> NodeHandle {
    let nan = f64::NAN;
    let samples = samples(&[&[10.0, 10.0], &[10.0, 10.0], &[10.0, nan], &[10.0, 10.0]]);
    rsx! { div { Graph { spec: spec(GraphKind::StackedArea, 2), samples: samples } } }
}

/// A line whose next sample, a second on, is missing.
#[component]
fn line_losing_a_sample() -> NodeHandle {
    let samples = samples(&[&[10.0], &[20.0]]);
    set_interval(1000, move || {
        samples.update(|samples| {
            assert!(samples.push(&[f64::NAN]).is_ok(), "one value per series");
        });
    });
    rsx! { div { Graph { spec: spec(GraphKind::Line, 1), samples: samples } } }
}

fn d(app: &TestApp, node: &NodeHandle) -> String {
    app.attribute(node, "d").unwrap_or_default()
}

#[test]
fn a_line_breaks_at_a_missing_sample() {
    let app = TestApp::builder(line_with_a_gap)
        .theme(ThemeProviderProps::default())
        .mount();
    let lines = app.query_all(".rinchmon-series");
    assert_eq!(lines.len(), 1);
    // Two samples, a gap, then one alone as a dot; never a point at 0.
    assert_eq!(d(&app, &lines[0]), "M3,90.00 L4,80.00 M6,70.00 L6,70.00 ");
    // The latest sample is missing, so its value is a dash, not 0.
    let values = app.query_all(".rinchmon-graph-value");
    assert_eq!(app.text(&values[0]).trim(), "S0 –");
}

#[test]
fn a_stack_breaks_at_a_missing_sample_and_above_it() {
    let app = TestApp::builder(stack_with_a_gap)
        .theme(ThemeProviderProps::default())
        .mount();
    let bands = app.query_all(".rinchmon-band");
    assert_eq!(bands.len(), 2);
    // The bottom band is whole; the top one is two shapes around the gap.
    assert_eq!(d(&app, &bands[0]).matches('Z').count(), 1);
    assert_eq!(d(&app, &bands[1]).matches('Z').count(), 2);
    let edges = app.query_all(".rinchmon-series");
    assert_eq!(d(&app, &edges[0]).matches('M').count(), 1);
    assert_eq!(d(&app, &edges[1]), "M4,80.00 L5,80.00 M7,80.00 L7,80.00 ");
}

#[test]
fn a_missing_sample_arriving_changes_attributes_not_elements() {
    let mut app = TestApp::builder(line_losing_a_sample)
        .theme(ThemeProviderProps::default())
        .mount();
    let lines = app.query_all(".rinchmon-series");
    let element_count = app.query_all("*").len();
    assert_eq!(d(&app, &lines[0]), "M6,90.00 L7,80.00 ");

    app.advance_time(std::time::Duration::from_millis(1000));

    let after = app.query_all(".rinchmon-series");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].node_id(), lines[0].node_id());
    assert_eq!(app.query_all("*").len(), element_count);
    // The two samples step left; the gap at the right edge draws nothing.
    assert_eq!(d(&app, &lines[0]), "M5,90.00 L6,80.00 ");
    let values = app.query_all(".rinchmon-graph-value");
    assert_eq!(app.text(&values[0]).trim(), "S0 –");
}
