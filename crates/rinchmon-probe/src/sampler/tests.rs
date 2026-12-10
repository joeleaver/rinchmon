use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::test_support::desktop;

/// What a test keeps of a sample: whether it had CPU usage and sensors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    usage: bool,
    sensors: bool,
}

/// Starts a sampler on the dev machine's files, sending what it sees.
fn sampler(config: Config) -> (Sampler, mpsc::Receiver<Seen>) {
    let (sender, receiver) = mpsc::channel();
    let sampler = Sampler::start(&desktop(), config, move |sample| {
        let seen = Seen {
            usage: sample.cpu.as_ref().is_ok_and(|cpu| cpu.usage.is_some()),
            sensors: sample.sensors.is_some_and(|chips| chips.is_ok()),
        };
        // The test may have stopped listening; that is not this side's concern.
        let _sent = sender.send(seen);
    })
    .unwrap();
    (sampler, receiver)
}

#[test]
fn it_samples_on_its_thread_with_rates_and_sensors_on_their_cadence() {
    // The sensors are due again only in an hour: when they come due between
    // samples is the schedule's to say, tested on its own below.
    let (running, received) = sampler(Config {
        interval: Duration::from_millis(10),
        sensors_interval: Duration::from_secs(3600),
    });
    let seen: Vec<Seen> = received.iter().take(7).collect();
    drop(running);

    // Rates from the second sample on; the sensors on the first.
    let usage: Vec<bool> = seen.iter().map(|s| s.usage).collect();
    assert_eq!(usage, [false, true, true, true, true, true, true]);
    let sensors: Vec<bool> = seen.iter().map(|s| s.sensors).collect();
    assert_eq!(sensors, [true, false, false, false, false, false, false]);
}

#[test]
fn dropping_it_stops_the_thread_at_once() {
    let (running, received) = sampler(Config {
        interval: Duration::from_secs(3600),
        sensors_interval: Duration::from_secs(3600),
    });
    // The first sample is taken at once; the next is an hour away.
    assert!(received.recv().is_ok());
    let dropped = Instant::now();
    drop(running);
    assert!(dropped.elapsed() < Duration::from_secs(1));
    // The thread has ended and dropped the callback, and its sender with it.
    assert_eq!(received.recv(), Err(mpsc::RecvError));
}

#[test]
fn stopping_it_reports_a_panicking_callback() {
    let (called, calls) = mpsc::channel();
    let sampler = Sampler::start(&desktop(), Config::default(), move |_| {
        // Say the callback ran before it fails, so the test stops the
        // sampler only once the panic is on its way.
        let _sent = called.send(());
        panic!("the callback failed");
    })
    .unwrap();
    assert!(calls.recv().is_ok());
    assert!(sampler.stop().is_err());

    let (sampler, _samples) = self::sampler(Config::default());
    assert!(sampler.stop().is_ok());
}

#[test]
fn the_schedule_reads_the_sensors_on_their_own_cadence() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    let mut schedule = Schedule::new(start, Config::default());
    let mut reads = Vec::new();
    for _ in 0..11 {
        reads.push(schedule.reads_sensors());
        let due = schedule.due();
        schedule.advance(due);
    }
    let expected = [true, false, false, false, false, true];
    assert_eq!(reads[..6], expected);
    assert_eq!(reads[6..], expected[1..]);
    assert_eq!(schedule.due(), start + 11 * second);
}

#[test]
fn a_late_schedule_skips_what_it_missed() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    let mut schedule = Schedule::new(start, Config::default());
    // On time: the next is a second after the last was due.
    schedule.advance(start + Duration::from_millis(300));
    assert_eq!(schedule.due(), start + second);
    // Ten seconds late (the machine slept): the next is a second from now.
    schedule.advance(start + 11 * second);
    assert_eq!(schedule.due(), start + 12 * second);
}
