use super::super::Stack;
use super::{
    VIEW_HEIGHT, line_peak, spark_peak, stride, view_box, view_width, write_line_path,
    write_spark_half, write_stacked_area_path, write_stacked_top_path, x_of, y_of,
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

/// A line's path.
fn line(capacity: usize, samples: &[f64], top: f64) -> String {
    let mut d = String::new();
    write_line_path(&mut d, &history(capacity, samples), 0.0, top, 1).unwrap();
    d
}

#[test]
fn a_line_is_one_point_per_sample_oldest_first() {
    assert_eq!(
        line(4, &[0.0, 50.0, 100.0], 100.0),
        "M1,100.00 L2,50.00 L3,0.00 "
    );
}

#[test]
fn a_line_follows_the_ring_around() {
    assert_eq!(
        line(3, &[10.0, 20.0, 30.0, 40.0], 40.0),
        "M0,50.00 L1,25.00 L2,0.00 "
    );
}

#[test]
fn an_empty_line_has_no_path() {
    assert_eq!(line(4, &[], 1.0), "");
}

#[test]
fn a_missing_sample_breaks_a_line() {
    let nan = f64::NAN;
    assert_eq!(
        line(5, &[10.0, 20.0, nan, 30.0, 40.0], 40.0),
        "M0,75.00 L1,50.00 M3,25.00 L4,0.00 "
    );
    // Not drawn at 0, whatever kind of not finite it is.
    assert_eq!(
        line(3, &[f64::INFINITY, 40.0, f64::NEG_INFINITY], 40.0),
        "M1,0.00 L1,0.00 "
    );
    assert_eq!(line(3, &[nan, nan], 1.0), "");
}

#[test]
fn a_lone_sample_between_gaps_is_a_dot() {
    let nan = f64::NAN;
    assert_eq!(
        line(4, &[nan, 20.0, nan, 40.0], 40.0),
        "M1,50.00 L1,50.00 M3,0.00 L3,0.00 "
    );
}

#[test]
fn bands_stack_in_series_order() {
    let series = [
        history(3, &[1.0, 2.0]),
        history(3, &[10.0, 20.0]),
        history(3, &[5.0, 5.0]),
    ];
    assert_eq!(Stack::of(&series).band(0, 0), Some((0.0, 1.0)));
    assert_eq!(Stack::of(&series).band(1, 0), Some((1.0, 11.0)));
    assert_eq!(Stack::of(&series).band(2, 1), Some((22.0, 27.0)));
    assert_eq!(Stack::of(&series).band(0, 2), None);
}

#[test]
fn a_band_counts_values_below_zero_as_nothing() {
    let series = [history(2, &[-4.0]), history(2, &[3.0])];
    assert_eq!(Stack::of(&series).band(1, 0), Some((0.0, 3.0)));
}

#[test]
fn a_missing_sample_is_a_gap_in_its_band_and_those_above() {
    let nan = f64::NAN;
    let series = [history(2, &[1.0]), history(2, &[nan]), history(2, &[3.0])];
    assert_eq!(Stack::of(&series).band(0, 0), Some((0.0, 1.0)));
    assert_eq!(Stack::of(&series).band(1, 0), None);
    assert_eq!(Stack::of(&series).band(2, 0), None);
}

/// A stacked band's area path.
fn area(series: &[History<f64>], which: usize, top: f64) -> String {
    let mut d = String::new();
    write_stacked_area_path(&mut d, Stack::of(series), which, top, 1).unwrap();
    d
}

#[test]
fn a_stacked_band_is_closed_along_its_top_then_its_bottom() {
    let series = [history(2, &[25.0, 50.0]), history(2, &[25.0, 50.0])];
    assert_eq!(
        area(&series, 0, 100.0),
        "M0,75.00 L1,50.00 L1,100.00 L0,100.00 Z"
    );
    assert_eq!(
        area(&series, 1, 100.0),
        "M0,50.00 L1,0.00 L1,50.00 L0,75.00 Z"
    );
}

#[test]
fn a_stacked_band_is_one_closed_shape_per_run() {
    let nan = f64::NAN;
    let series = [
        history(5, &[10.0, 10.0, 10.0, 10.0, 10.0]),
        history(5, &[10.0, 10.0, nan, 10.0, nan]),
    ];
    assert_eq!(
        area(&series, 1, 40.0),
        "M0,50.00 L1,50.00 L1,75.00 L0,75.00 ZM3,50.00 L3,75.00 Z"
    );
    // The band under the gap is whole.
    assert_eq!(
        area(&series, 0, 40.0),
        "M0,75.00 L1,75.00 L2,75.00 L3,75.00 L4,75.00 \
         L4,100.00 L3,100.00 L2,100.00 L1,100.00 L0,100.00 Z"
    );
}

#[test]
fn a_stacked_line_traces_its_bands_top() {
    let nan = f64::NAN;
    let series = [
        history(4, &[25.0, 50.0, 25.0]),
        history(4, &[25.0, 50.0, nan]),
    ];
    let mut d = String::new();
    write_stacked_top_path(&mut d, Stack::of(&series), 1, 100.0, 1).unwrap();
    assert_eq!(d, "M1,50.00 L2,0.00 ");
}

#[test]
fn an_empty_stack_has_no_path() {
    let series = [history(3, &[]), history(3, &[])];
    assert_eq!(area(&series, 1, 1.0), "");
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
    assert_eq!(Stack::of(&series).peak(), 10.0);
    assert_eq!(Stack::of(&[]).peak(), 0.0);
}

#[test]
fn a_stacked_graph_peaks_below_its_gaps() {
    let nan = f64::NAN;
    let series = [history(3, &[4.0, 6.0]), history(3, &[nan, 1.0])];
    // 4 at the first sample, where the upper band is a gap; 7 at the second.
    assert_eq!(Stack::of(&series).peak(), 7.0);
    let series = [history(3, &[50.0, 6.0]), history(3, &[nan, 1.0])];
    assert_eq!(Stack::of(&series).peak(), 50.0);
    // A gap low in the stack hides every band above it, however high.
    let series = [history(3, &[nan, 1.0]), history(3, &[50.0, 2.0])];
    assert_eq!(Stack::of(&series).peak(), 3.0);
}

#[test]
fn a_band_of_one_sample_has_no_area() {
    let nan = f64::NAN;
    let series = [history(3, &[nan, 40.0, nan])];
    assert_eq!(area(&series, 0, 40.0), "M1,0.00 L1,100.00 Z");
}

#[test]
fn a_long_history_is_drawn_in_buckets() {
    assert_eq!(stride(120), 1);
    assert_eq!(stride(600), 3);
    assert_eq!(stride(7_200), 36);
}

#[test]
fn a_bucket_keeps_its_highest_sample() {
    let mut d = String::new();
    write_line_path(
        &mut d,
        &history(6, &[0.0, 100.0, 0.0, 0.0, 0.0, 50.0]),
        0.0,
        100.0,
        3,
    )
    .unwrap();
    // Buckets of three, each at its newest sample's x: the spike survives.
    assert_eq!(d, "M2,0.00 L5,50.00 ");
}

#[test]
fn buckets_stay_put_as_the_ring_turns() {
    // Seven samples through a ring of six: the oldest was dropped, so the
    // first bucket is short, and the buckets keep the samples they had.
    let mut d = String::new();
    let samples = [9.0, 0.0, 100.0, 0.0, 0.0, 0.0, 50.0];
    write_line_path(&mut d, &history(6, &samples), 0.0, 100.0, 3).unwrap();
    assert_eq!(d, "M1,0.00 L4,100.00 L5,50.00 ");
}

#[test]
fn a_spark_half_rises_from_the_midline_on_a_square_root_scale() {
    let up = history(4, &[0.0, 4.0, 16.0]);
    let down = history(4, &[1.0]);
    let peak = spark_peak(&up, &down, 4);
    assert!((peak - 4.0).abs() < 1e-9, "the root of the largest, 16");
    let mut d = String::new();
    write_spark_half(&mut d, &up, 4, true, peak).unwrap();
    assert_eq!(d, "M1,20 L1,20.00 L2,10.50 L3,1.00 L3,20 Z");
    let mut d = String::new();
    write_spark_half(&mut d, &down, 4, false, peak).unwrap();
    assert_eq!(d, "M3,20 L3,24.75 L3,20 Z");
}

/// Bits of which series a machine had, one sample per entry.
fn had(capacity: usize, samples: &[u8]) -> History<u8> {
    let mut had = History::new(capacity);
    for bits in samples {
        had.push(*bits);
    }
    had
}

#[test]
fn a_series_the_machine_did_not_have_is_left_out_of_the_stack() {
    let nan = f64::NAN;
    // Using, waiting, I/O: waiting is not counted at the first two
    // samples, and failed to read at the third.
    let series = [
        history(4, &[2.0, 2.0, 2.0]),
        history(4, &[nan, nan, nan]),
        history(4, &[1.0, 1.0, 1.0]),
    ];
    let had = had(4, &[0b101, 0b101, 0b111]);
    let stack = Stack::had(&series, Some(&had));
    assert_eq!(stack.band(1, 0), None, "not drawn where it was not had");
    assert_eq!(stack.band(2, 0), Some((2.0, 3.0)), "I/O sits on using");
    assert_eq!(stack.band(2, 2), None, "a failed reading is a gap above");
    assert_eq!(stack.peak(), 3.0);
    let mut d = String::new();
    write_stacked_top_path(&mut d, stack, 2, 10.0, 1).unwrap();
    assert_eq!(d.matches('M').count(), 1, "one run, broken at the gap: {d}");
    // Without the bits, the missing band is a gap all along.
    assert_eq!(Stack::of(&series).band(2, 0), None);
    assert_eq!(Stack::of(&series).peak(), 2.0);
}
