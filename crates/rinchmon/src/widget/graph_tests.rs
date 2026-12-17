//! What a graph widget draws: its scale for each style and scale option,
//! and its lines and fills.

use super::{GraphModel, GraphOptions, GraphScale, PALETTE, Style, colour};
use crate::graph::Unit;
use crate::history::History;

/// A ring of `values`, oldest first.
fn ring(values: &[f64]) -> History<f64> {
    let mut history = History::new(8);
    for &value in values {
        history.push(value);
    }
    history
}

/// A graph of `style` on `scale`, its values in `unit`.
fn model(style: Style, scale: GraphScale, unit: Unit) -> GraphModel {
    GraphModel {
        options: GraphOptions {
            style,
            scale,
            ..GraphOptions::default()
        },
        unit,
    }
}

#[test]
fn an_automatic_scale_tops_the_highest_line_or_the_highest_stack() {
    let run = [ring(&[1.0, 30.0, 2.0]), ring(&[20.0, 25.0, 3.0])];
    assert_eq!(
        model(Style::Line, GraphScale::Auto, Unit::Plain).scale(&run),
        (0.0, 50.0)
    );
    assert_eq!(
        model(Style::Area, GraphScale::Auto, Unit::Plain).scale(&run),
        (0.0, 50.0)
    );
    assert_eq!(
        model(Style::Stacked, GraphScale::Auto, Unit::Plain).scale(&run),
        (0.0, 100.0),
        "30 + 25 stacked"
    );
}

#[test]
fn a_range_is_a_percentages_whole_range_and_otherwise_automatic() {
    let run = [ring(&[12.0, 40.0])];
    assert_eq!(
        model(Style::Line, GraphScale::Range, Unit::Percent).scale(&run),
        (0.0, 100.0)
    );
    assert_eq!(
        model(Style::Line, GraphScale::Range, Unit::Plain).scale(&run),
        (0.0, 50.0)
    );
}

#[test]
fn a_fixed_scale_is_kept_but_a_fill_stands_on_zero() {
    let fixed = GraphScale::Fixed {
        min: 10.0,
        max: 60.0,
    };
    let run = [ring(&[20.0])];
    assert_eq!(
        model(Style::Line, fixed, Unit::Plain).scale(&run),
        (10.0, 60.0)
    );
    assert_eq!(
        model(Style::Area, fixed, Unit::Plain).scale(&run),
        (0.0, 60.0)
    );
    assert_eq!(
        model(Style::Stacked, fixed, Unit::Plain).scale(&run),
        (0.0, 60.0)
    );
}

#[test]
fn a_line_is_drawn_for_each_ring_and_a_fill_only_under_an_area_or_band() {
    let run = [ring(&[1.0, 2.0, 3.0]), ring(&[3.0, 2.0, 1.0])];
    let draw = |style: Style, which: usize, fill: bool| {
        let model = model(style, GraphScale::Auto, Unit::Plain);
        let scale = model.scale(&run);
        let mut path = String::new();
        if fill {
            model
                .write_fill(&mut path, &run, which, scale.1, 1)
                .unwrap();
        } else {
            model.write_edge(&mut path, &run, which, scale, 1).unwrap();
        }
        path
    };
    for style in Style::ALL {
        assert!(
            draw(style, 0, false).starts_with('M'),
            "{style:?}'s first line"
        );
        assert!(
            draw(style, 1, false).starts_with('M'),
            "{style:?}'s second line"
        );
        assert_eq!(
            draw(style, 2, false),
            "",
            "{style:?}: a sensor with no ring has no line"
        );
    }
    assert_eq!(draw(Style::Line, 0, true), "", "a line has no fill");
    assert!(draw(Style::Area, 0, true).starts_with('M'));
    assert!(draw(Style::Stacked, 1, true).starts_with('M'));
    assert_ne!(
        draw(Style::Stacked, 1, false),
        draw(Style::Line, 1, false),
        "a band's top stands on the band below"
    );
}

#[test]
fn every_line_of_a_graph_has_its_own_colour() {
    for (at, colour_at) in PALETTE.iter().enumerate() {
        assert!(
            PALETTE[..at]
                .iter()
                .all(|before| before.css() != colour_at.css())
        );
        assert_eq!(colour(at), *colour_at);
    }
}
