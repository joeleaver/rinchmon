use std::time::Duration;

use super::*;
use crate::test_support::{desktop, scratch, write};

const BOTH: &str = "\
some avg10=1.50 avg60=0.25 avg300=100.00 total=1500000
full avg10=0.00 avg60=0.00 avg300=0.00 total=0
";

fn parse(text: &str) -> Result<ResourcePressure, ParseError> {
    let mut pressure = ResourcePressure::default();
    parse_pressure(text, &mut pressure).map(|()| pressure)
}

/// A stall with the averages given as the kernel writes them, in percent.
fn stall(avg10: f32, avg60: f32, avg300: f32, micros: u64) -> Stall {
    Stall {
        avg10: avg10 / 100.0,
        avg60: avg60 / 100.0,
        avg300: avg300 / 100.0,
        total: Duration::from_micros(micros),
    }
}

#[test]
fn reads_real_pressure() {
    let mut reader = PressureReader::new(&desktop());
    let pressure = *reader.sample();
    assert_eq!(
        pressure.cpu,
        Ok(ResourcePressure {
            some: stall(5.56, 4.64, 3.27, 2_658_364_274),
            full: Some(stall(0.0, 0.0, 0.0, 0)),
        })
    );
    assert_eq!(
        pressure.memory,
        Ok(ResourcePressure {
            some: stall(3.57, 4.08, 4.05, 448_531_667),
            full: Some(stall(3.01, 3.40, 3.27, 355_073_107)),
        })
    );
    assert_eq!(
        pressure.io,
        Ok(ResourcePressure {
            some: stall(7.20, 10.58, 8.66, 745_488_162),
            full: Some(stall(5.27, 8.34, 6.74, 547_146_386)),
        })
    );
}

#[test]
fn averages_become_shares() {
    let pressure = parse(BOTH).unwrap();
    assert_eq!(pressure.some, stall(1.50, 0.25, 100.0, 1_500_000));
    assert_eq!(pressure.full, Some(stall(0.0, 0.0, 0.0, 0)));
}

#[test]
fn full_is_absent_on_old_kernels() {
    let pressure = parse("some avg10=0.00 avg60=0.00 avg300=0.00 total=7\n").unwrap();
    assert_eq!(pressure.full, None);
}

#[test]
fn a_kernel_without_psi_is_not_available() {
    let (_dir, source) = scratch();
    let missing = Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound));
    let pressure = *PressureReader::new(&source).sample();
    assert_eq!(pressure.cpu, missing);
    assert_eq!(pressure.memory, missing);
    assert_eq!(pressure.io, missing);
}

#[test]
fn each_resource_fails_on_its_own() {
    let (dir, source) = scratch();
    write(&dir, "proc/pressure/cpu", BOTH);
    write(&dir, "proc/pressure/io", "some avg10=0.00\n");
    let pressure = *PressureReader::new(&source).sample();
    assert_eq!(
        pressure.cpu,
        Ok(ResourcePressure {
            some: stall(1.50, 0.25, 100.0, 1_500_000),
            full: Some(stall(0.0, 0.0, 0.0, 0)),
        })
    );
    assert_eq!(
        pressure.memory,
        Err(Unavailable::Unreadable(std::io::ErrorKind::NotFound))
    );
    assert_eq!(pressure.io, Err(Unavailable::Malformed { line: 1 }));
}

#[test]
fn malformed_lines_are_errors() {
    let cases = [
        ("", ParseError::new(1, "no `some` line")),
        (
            "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
            ParseError::new(1, "no `some` line"),
        ),
        (
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\nhalf avg10=0.00\n",
            ParseError::new(2, "unknown line \"half\""),
        ),
        (
            "some avg10=0.00 avg60=0.00\n",
            ParseError::new(1, "`avg300` is missing"),
        ),
        (
            "some avg10=0.00 avg300=0.00 avg60=0.00 total=0\n",
            ParseError::new(1, "expected `avg60=`: \"avg300=0.00\""),
        ),
        (
            "some avg10=101.00 avg60=0.00 avg300=0.00 total=0\n",
            ParseError::new(1, "`avg10` is not a percentage: \"101.00\""),
        ),
        (
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=-5\n",
            ParseError::new(1, "`total` is not a count: \"-5\""),
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(parse(text), Err(expected), "{text:?}");
    }
}

#[test]
fn share_of_an_interval_stalled() {
    let earlier = stall(0.0, 0.0, 0.0, 1_000_000);
    let later = stall(0.0, 0.0, 0.0, 1_250_000);
    let share = later.share_since(&earlier, Duration::from_secs(1));
    assert!((share - 0.25).abs() < 1e-6, "{share}");
}

#[test]
fn a_share_is_kept_within_zero_and_one() {
    let earlier = stall(0.0, 0.0, 0.0, 1_000_000);
    let over = stall(0.0, 0.0, 0.0, 2_100_000);
    assert!((over.share_since(&earlier, Duration::from_secs(1)) - 1.0).abs() < f32::EPSILON);
    assert!(earlier.share_since(&over, Duration::from_secs(1)).abs() < f32::EPSILON);
    assert!(over.share_since(&earlier, Duration::ZERO).abs() < f32::EPSILON);
}
