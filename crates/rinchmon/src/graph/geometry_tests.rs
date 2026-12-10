use super::{
    VIEW_HEIGHT, line_peak, stack_band, stacked_peak, view_box, view_width, write_line_points,
    write_stacked_area_path, write_stacked_top_points, x_of, y_of,
};
use crate::history::History;

fn history(capacity: usize, samples: &[f64]) -> History<f64> {
    let mut history = History::new(capacity);
    for &sample in samples {
        history.push(sample);
    }
    history
}

#[test]
fn the_view_is_one_unit_per_interval() {
    assert_eq!(view_width(5), 4.0);
    assert_eq!(view_width(1), 1.0);
    assert_eq!(view_box(61), format!("0 0 60 {VIEW_HEIGHT}"));
}

#[test]
fn the_newest_sample_is_at_the_right_edge() {
    // A full history spans the view.
    assert_eq!(x_of(5, 5, 0), 0.0);
    assert_eq!(x_of(5, 5, 4), 4.0);
    // A history not yet full starts part way across.
    assert_eq!(x_of(5, 2, 0), 3.0);
    assert_eq!(x_of(5, 2, 1), 4.0);
    // A history of one sample, in a view one unit wide.
    assert_eq!(x_of(1, 1, 0), 1.0);
}

#[test]
fn values_scale_from_the_bottom_to_the_top() {
    assert_eq!(y_of(0.0, 50.0), VIEW_HEIGHT);
    assert_eq!(y_of(25.0, 50.0), VIEW_HEIGHT / 2.0);
    assert_eq!(y_of(50.0, 50.0), 0.0);
}

#[test]
fn values_outside_the_scale_are_clamped_to_it() {
    assert_eq!(y_of(80.0, 50.0), 0.0);
    assert_eq!(y_of(-3.0, 50.0), VIEW_HEIGHT);
    assert_eq!(y_of(f64::NAN, 50.0), VIEW_HEIGHT);
    assert_eq!(y_of(10.0, 0.0), VIEW_HEIGHT);
}

#[test]
fn a_line_is_one_point_per_sample_oldest_first() {
    let mut points = String::new();
    write_line_points(&mut points, &history(4, &[0.0, 50.0, 100.0]), 100.0).unwrap();
    assert_eq!(points, "1,100.00 2,50.00 3,0.00 ");
}

#[test]
fn a_line_follows_the_ring_around() {
    let mut points = String::new();
    write_line_points(&mut points, &history(3, &[10.0, 20.0, 30.0, 40.0]), 40.0).unwrap();
    assert_eq!(points, "0,50.00 1,25.00 2,0.00 ");
}

#[test]
fn an_empty_line_has_no_points() {
    let mut points = String::new();
    write_line_points(&mut points, &history(4, &[]), 1.0).unwrap();
    assert_eq!(points, "");
}

#[test]
fn bands_stack_in_series_order() {
    let series = [
        history(3, &[1.0, 2.0]),
        history(3, &[10.0, 20.0]),
        history(3, &[5.0, 5.0]),
    ];
    assert_eq!(stack_band(&series, 0, 0), (0.0, 1.0));
    assert_eq!(stack_band(&series, 1, 0), (1.0, 11.0));
    assert_eq!(stack_band(&series, 2, 1), (22.0, 27.0));
}

#[test]
fn a_band_counts_unusable_values_as_nothing() {
    let series = [
        history(2, &[f64::NAN]),
        history(2, &[-4.0]),
        history(2, &[3.0]),
    ];
    assert_eq!(stack_band(&series, 2, 0), (0.0, 3.0));
}

#[test]
fn a_stacked_band_is_closed_along_its_top_then_its_bottom() {
    let series = [history(2, &[25.0, 50.0]), history(2, &[25.0, 50.0])];
    let mut bottom = String::new();
    write_stacked_area_path(&mut bottom, &series, 0, 100.0).unwrap();
    assert_eq!(bottom, "M0,75.00 L1,50.00 L1,100.00 L0,100.00 Z");
    let mut upper = String::new();
    write_stacked_area_path(&mut upper, &series, 1, 100.0).unwrap();
    assert_eq!(upper, "M0,50.00 L1,0.00 L1,50.00 L0,75.00 Z");
}

#[test]
fn a_stacked_line_traces_its_bands_top() {
    let series = [history(3, &[25.0, 50.0]), history(3, &[25.0, 50.0])];
    let mut points = String::new();
    write_stacked_top_points(&mut points, &series, 1, 100.0).unwrap();
    assert_eq!(points, "1,50.00 2,0.00 ");
}

#[test]
fn an_empty_stack_has_no_path() {
    let series = [history(3, &[]), history(3, &[])];
    let mut path = String::new();
    write_stacked_area_path(&mut path, &series, 1, 1.0).unwrap();
    assert_eq!(path, "");
}

#[test]
fn a_line_graph_peaks_at_its_largest_value() {
    let series = [history(3, &[1.0, 9.0]), history(3, &[4.0, f64::INFINITY])];
    assert_eq!(line_peak(&series), 9.0);
    assert_eq!(line_peak(&[]), 0.0);
}

#[test]
fn a_stacked_graph_peaks_at_its_largest_total() {
    let series = [history(3, &[1.0, 9.0, 2.0]), history(3, &[8.0, 1.0, 3.0])];
    assert_eq!(stacked_peak(&series), 10.0);
    assert_eq!(stacked_peak(&[]), 0.0);
}
