use std::time::{Duration, Instant, SystemTime};

use rinchmon_probe::Source;
use rinchmon_probe::sampler::Collectors;

use super::{Mailbox, Recorder};
use crate::store::Store;

/// The desktop the probe's fixtures were captured on.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// How many points the store's load history holds.
fn points(store: &Store) -> usize {
    store.load.series()[0].len()
}

#[test]
fn each_sample_is_recorded_once_and_each_missed_one_is_a_gap() {
    let mut collectors = Collectors::new(&Source::at(DESKTOP));
    let mut mailbox = Mailbox::default();
    let mut recorder = Recorder::default();
    let mut store = Store::new(60);
    let start = Instant::now();
    let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    assert!(recorder.take(&mailbox).is_none(), "nothing posted yet");

    // Three samples are posted before the window looks once.
    for second in 0..3 {
        let sample = collectors.take(start + Duration::from_secs(second), true);
        mailbox.post(&sample, taken + Duration::from_secs(second));
    }
    let new = recorder.take(&mailbox).expect("a new sample");
    assert_eq!(new.missed, 2);
    assert_eq!(new.taken, taken + Duration::from_secs(2));
    new.record(&mut store);
    assert_eq!(points(&store), 3, "one point a sample");
    let load = &store.load.series()[0];
    assert!(
        load.get(0).is_some_and(f64::is_nan),
        "a missed sample is a gap"
    );
    assert!(load.get(1).is_some_and(f64::is_nan));
    assert!(
        load.get(2).is_some_and(f64::is_finite),
        "the newest is recorded"
    );
    assert_eq!(
        store.latest,
        Some(taken + Duration::from_secs(2)),
        "stamped when taken"
    );

    // The two later ticks for the same samples record nothing more.
    assert!(recorder.take(&mailbox).is_none());
    assert!(recorder.take(&mailbox).is_none());
    assert_eq!(points(&store), 3);

    // Keeping up again: one sample, one point.
    let sample = collectors.take(start + Duration::from_secs(3), true);
    mailbox.post(&sample, taken + Duration::from_secs(3));
    let new = recorder.take(&mailbox).expect("a new sample");
    assert_eq!(new.missed, 0);
    new.record(&mut store);
    assert_eq!(points(&store), 4);
}
