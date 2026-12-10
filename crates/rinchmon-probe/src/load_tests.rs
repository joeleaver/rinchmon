use std::time::Duration;

use super::*;
use crate::test_support::{desktop, scratch, write};

fn loadavg(text: &str) -> Result<LoadAvg, ParseError> {
    let mut load = LoadAvg::default();
    parse_loadavg(text, &mut load).map(|()| load)
}

fn uptime(text: &str) -> Result<Uptime, ParseError> {
    let mut up = Uptime::default();
    parse_uptime(text, &mut up).map(|()| up)
}

#[test]
fn reads_a_real_loadavg() {
    let mut reader = LoadAvgReader::new(&desktop());
    assert_eq!(
        *reader.sample().unwrap(),
        LoadAvg {
            one: 23.84,
            five: 20.99,
            fifteen: 23.57,
            runnable: 19,
            threads: 12_649,
            last_pid: 2_844_623,
        }
    );
}

#[test]
fn reads_a_real_uptime() {
    let mut reader = UptimeReader::new(&desktop());
    assert_eq!(
        *reader.sample().unwrap(),
        Uptime {
            since_boot: Duration::from_millis(32_077_700),
            idle: Duration::from_millis(749_584_990),
        }
    );
}

#[test]
fn malformed_loadavg_is_an_error() {
    let cases = [
        ("", "`one` is missing"),
        ("0.1 0.2", "`fifteen` is missing"),
        ("0.1 0.2 high 1/2 3", "`fifteen` is not a load: \"high\""),
        ("0.1 0.2 -1 1/2 3", "`fifteen` is not a load: \"-1\""),
        ("0.1 0.2 NaN 1/2 3", "`fifteen` is not a load: \"NaN\""),
        ("0.1 0.2 0.3", "`runnable/threads` is missing"),
        ("0.1 0.2 0.3 12", "expected `runnable/threads`: \"12\""),
        ("0.1 0.2 0.3 1/x 3", "`threads` is not a count: \"x\""),
        ("0.1 0.2 0.3 1/2", "`last_pid` is missing"),
        ("0.1 0.2 0.3 1/2 99999999999", "`last_pid` is too large"),
    ];
    for (text, message) in cases {
        assert_eq!(loadavg(text), Err(ParseError::new(1, message)), "{text:?}");
    }
}

#[test]
fn malformed_uptime_is_an_error() {
    assert_eq!(uptime("12.5"), Err(ParseError::new(1, "`idle` is missing")));
    assert_eq!(
        uptime("-3 4"),
        Err(ParseError::new(1, "`uptime` is not seconds: \"-3\""))
    );
}

#[test]
fn reader_errors_name_the_file() {
    let (dir, source) = scratch();
    write(&dir, "proc/uptime", "soon\n");
    let error = UptimeReader::new(&source).sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Parse { path, .. } if path.ends_with("proc/uptime")),
        "{error}"
    );
    let error = LoadAvgReader::new(&source).sample().unwrap_err();
    assert!(
        matches!(&error, ProbeError::Read { path, .. } if path.ends_with("proc/loadavg")),
        "{error}"
    );
}
