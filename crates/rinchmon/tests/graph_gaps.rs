//! A graph mounted in rinch's headless test harness with missing samples:
//! its lines and bands break there rather than bridging the gap.

use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::graph::{Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, plot};
use rinchmon::store::Store;

/// A store whose load histories hold `rows`, a value per series each.
fn store(rows: &[[f64; 3]]) -> Signal<Store> {
    let mut store = Store::new(8);
    for row in rows {
        assert!(
            store.load.push(row).is_ok(),
            "each row has a value per series"
        );
    }
    Signal::new(store)
}

/// A graph of the store's load, drawn as `kind`.
fn spec(kind: PlotKind) -> PlotSpec {
    PlotSpec {
        graphed: Graphed::Load,
        kind,
        series: vec![
            PlotSeries::new("A", Colour::LoadUsing),
            PlotSeries::new("B", Colour::LoadWaiting),
            PlotSeries::new("C", Colour::LoadIo),
        ],
        unit: Unit::Plain,
        interval: 1.0,
        ..PlotSpec::default()
    }
}

#[component]
fn lines_with_a_gap() -> NodeHandle {
    let nan = f64::NAN;
    let store = store(&[
        [10.0, 5.0, 1.0],
        [20.0, 5.0, 1.0],
        [nan, nan, nan],
        [30.0, 5.0, 1.0],
        [nan, nan, nan],
    ]);
    rsx! { div { {plot(__scope, &spec(PlotKind::BareLines), store, Memo::new(|| 100.0), Memo::new(|| None))} } }
}

#[component]
fn stack_with_a_gap() -> NodeHandle {
    let nan = f64::NAN;
    let store = store(&[
        [10.0, 10.0, 10.0],
        [10.0, 10.0, 10.0],
        [10.0, nan, 10.0],
        [10.0, 10.0, 10.0],
    ]);
    rsx! { div { {plot(__scope, &spec(PlotKind::Stacked), store, Memo::new(|| 100.0), Memo::new(|| None))} } }
}

/// The `d` of every path in the graph.
fn paths(app: &TestApp) -> Vec<String> {
    app.query_all("path")
        .iter()
        .map(|node| app.attribute(node, "d").unwrap_or_default())
        .collect()
}

/// How many runs a path `d` draws: one per `M`.
fn runs(d: &str) -> usize {
    d.matches('M').count()
}

#[test]
fn a_line_breaks_at_a_missing_sample() {
    let mut app = TestApp::builder(lines_with_a_gap).mount();
    app.settle();
    let paths = paths(&app);
    assert_eq!(paths.len(), 3, "{paths:?}");
    // Two samples, a gap, one sample, a gap: two runs, the second a dot.
    for d in &paths {
        assert_eq!(runs(d), 2, "{paths:?}");
    }
}

#[test]
fn a_band_breaks_where_a_series_is_missing() {
    let mut app = TestApp::builder(stack_with_a_gap).mount();
    app.settle();
    let paths = paths(&app);
    // A band per series, then a top edge per series. Only B misses a
    // sample: its band and its edge break there, and so do C's, which
    // stand on it. A's, under it, stay whole.
    assert_eq!(paths.len(), 6, "{paths:?}");
    let counts: Vec<usize> = paths.iter().map(|d| runs(d)).collect();
    assert_eq!(counts, [1, 2, 2, 1, 2, 2], "{paths:?}");
}
