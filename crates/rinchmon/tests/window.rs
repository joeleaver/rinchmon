//! The rinchmon window, mounted in rinch's headless test harness: it renders
//! its graphs, and a new sample changes only their reactive attributes.

use rinch::core::dom::NodeId;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::{APP_ID, HISTORY_CAPACITY, SAMPLE_PERIOD_MS, TITLE, root, window_props};

fn mount() -> TestApp {
    TestApp::builder(root)
        .window_props(window_props())
        .theme(ThemeProviderProps::default())
        .mount()
}

/// The number of points in a line's path `d` of a single run (no gaps).
fn point_count(d: &str) -> usize {
    d.split_whitespace().count()
}

/// The nodes' ids, to tell whether two queries found the same elements.
fn ids(nodes: &[NodeHandle]) -> Vec<NodeId> {
    nodes.iter().map(NodeHandle::node_id).collect()
}

#[test]
fn the_window_is_rinchmon() {
    let app = mount();
    let props = app.window_props();
    assert_eq!(props.title, TITLE);
    assert_eq!(props.app_id.as_deref(), Some(APP_ID));
    assert_eq!(APP_ID, "io.github.joeleaver.rinchmon");
    assert!(app.is_visible());
}

#[test]
fn the_window_renders_its_graphs() {
    let app = mount();
    let graphs = app.query_all(".rinchmon-graph");
    assert_eq!(graphs.len(), 3);
    let titles: Vec<String> = app
        .query_all(".rinchmon-graph-title")
        .iter()
        .map(|title| app.text(title))
        .collect();
    assert_eq!(titles, ["CPU", "Memory", "Network"]);

    for graph in &graphs {
        let bounds = app.bounds(graph);
        assert!(bounds.width > 100.0 && bounds.height > 100.0, "{bounds:?}");
    }
    let svgs = app.query_all("svg");
    assert_eq!(svgs.len(), 3);
    for svg in &svgs {
        let bounds = app.bounds(svg);
        assert!(bounds.width > 100.0 && bounds.height >= 100.0, "{bounds:?}");
        assert_eq!(
            app.attribute(svg, "preserveAspectRatio").as_deref(),
            Some("none")
        );
    }

    // Only SVG shapes inside each `<svg>`: SVG paint does not enter an HTML
    // wrapper, so a shape put in one would not be drawn.
    assert!(app.query_all("svg div").is_empty());
    assert_eq!(app.query_all("svg > line.rinchmon-gridline").len(), 3 * 3);
    assert_eq!(app.query_all("svg > path.rinchmon-series").len(), 4 + 3 + 2);
    assert_eq!(app.query_all("svg > path.rinchmon-band").len(), 3);

    // Four CPU lines, three memory bands with their edges, two network lines,
    // each with half a history of samples.
    assert_eq!(app.query_all(".rinchmon-series").len(), 4 + 3 + 2);
    let lines = app.query_all(".rinchmon-series");
    for line in &lines {
        let d = app.attribute(line, "d").unwrap_or_default();
        assert!(d.starts_with('M') && !d[1..].contains('M'), "{d}");
        assert_eq!(point_count(&d), HISTORY_CAPACITY / 2, "{d}");
    }
    let bands = app.query_all(".rinchmon-band");
    assert_eq!(bands.len(), 3);
    for band in &bands {
        let d = app.attribute(band, "d").unwrap_or_default();
        assert!(d.starts_with('M') && d.ends_with('Z'), "{d}");
    }

    // Every series shows its current value.
    let values: Vec<String> = app
        .query_all(".rinchmon-graph-value")
        .iter()
        .map(|value| app.text(value))
        .collect();
    assert_eq!(values.len(), 4 + 3 + 2);
    assert!(
        values[0].starts_with("CPU 0 ") && values[0].ends_with('%'),
        "{values:?}"
    );
    assert!(
        values[4].starts_with("Used ") && values[4].ends_with("GiB"),
        "{values:?}"
    );
    assert!(
        values[7].starts_with("Received ") && values[7].ends_with("/s"),
        "{values:?}"
    );
}

#[test]
fn a_sample_changes_attributes_not_elements() {
    let mut app = mount();
    let lines = app.query_all(".rinchmon-series");
    let bands = app.query_all(".rinchmon-band");
    let before: Vec<Option<String>> = lines.iter().map(|line| app.attribute(line, "d")).collect();
    let bands_before: Vec<Option<String>> =
        bands.iter().map(|band| app.attribute(band, "d")).collect();
    let values_before: Vec<String> = app
        .query_all(".rinchmon-graph-value")
        .iter()
        .map(|value| app.text(value))
        .collect();
    let element_count = app.query_all("*").len();

    app.advance_time(std::time::Duration::from_millis(u64::from(
        SAMPLE_PERIOD_MS,
    )));

    // The same elements, each holding one more sample.
    assert_eq!(ids(&app.query_all(".rinchmon-series")), ids(&lines));
    assert_eq!(ids(&app.query_all(".rinchmon-band")), ids(&bands));
    assert_eq!(app.query_all("*").len(), element_count);
    for (line, before) in lines.iter().zip(&before) {
        let after = app.attribute(line, "d").unwrap_or_default();
        assert_ne!(Some(&after), before.as_ref());
        assert_eq!(point_count(&after), HISTORY_CAPACITY / 2 + 1);
    }
    for (band, before) in bands.iter().zip(&bands_before) {
        assert_ne!(&app.attribute(band, "d"), before);
    }
    let values_after: Vec<String> = app
        .query_all(".rinchmon-graph-value")
        .iter()
        .map(|value| app.text(value))
        .collect();
    assert_eq!(values_after.len(), values_before.len());
    assert!(
        values_after
            .iter()
            .zip(&values_before)
            .any(|(after, before)| after != before)
    );
}
