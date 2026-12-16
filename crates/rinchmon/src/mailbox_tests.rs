use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use rinchmon_probe::Source;
use rinchmon_probe::sampler::{Collectors, Config, Sampler};

use super::{Handoff, Reader};
use crate::store::Store;

/// The desktop the probe's fixtures were captured on.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// The programs' memory at each point of `store`: read from the same
/// files every sample, so every point is a value, never a gap.
fn programs(store: &Store) -> Vec<f64> {
    store.memory.series()[0].iter().collect()
}

#[test]
fn a_stalled_window_is_rung_once_and_loses_no_sample() {
    let mut collectors = Collectors::new(&Source::at(DESKTOP));
    let handoff = Handoff::new(60, 60);
    let mut reader = Reader::default();
    let mut rings = Vec::new();
    let start = Instant::now();
    let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    assert!(reader.take(&handoff).is_none(), "nothing posted yet");

    // Five samples are posted before the window answers once.
    for second in 0..5 {
        let sample = collectors.take(start + Duration::from_secs(second), true);
        handoff.post(&sample, taken + Duration::from_secs(second), |posted| {
            rings.push(posted);
        });
    }
    assert_eq!(rings, [1], "one ring waits, however many samples");
    let mut window = Store::new(60);
    {
        let mailbox = reader.take(&handoff).expect("a new sample");
        assert_eq!(mailbox.posted(), 5);
        window.catch_up(mailbox.store());
    }
    let points = programs(&window);
    assert_eq!(points.len(), 5, "every sample is in the history");
    assert!(points.iter().all(|point| point.is_finite()), "{points:?}");
    assert_eq!(window.latest, Some(taken + Duration::from_secs(4)));

    // A second ring for what was already copied finds nothing new.
    assert!(reader.take(&handoff).is_none());

    // Answered, the next sample rings again.
    let sample = collectors.take(start + Duration::from_secs(5), true);
    handoff.post(&sample, taken + Duration::from_secs(5), |posted| {
        rings.push(posted);
    });
    assert_eq!(rings, [1, 6]);
    let mailbox = reader.take(&handoff).expect("a new sample");
    window.catch_up(mailbox.store());
    assert_eq!(programs(&window).len(), 6);
}

#[test]
fn a_window_stalled_behind_a_running_sampler_finds_every_sample() {
    let handoff = Arc::new(Handoff::new(1_000, 600));
    let rings = Arc::new(AtomicUsize::new(0));
    let sampler = Sampler::start(
        &Source::at(DESKTOP),
        Config {
            interval: Duration::from_millis(5),
            sensors_interval: Duration::from_millis(5),
        },
        {
            let handoff = Arc::clone(&handoff);
            let rings = Arc::clone(&rings);
            move |sample| {
                handoff.post(sample, SystemTime::now(), |_| {
                    rings.fetch_add(1, Ordering::Relaxed);
                });
            }
        },
    )
    .expect("the sampler starts");

    // The window does not answer for twenty intervals and more.
    let deadline = Instant::now() + Duration::from_secs(20);
    while handoff.lock().posted() < 20 {
        assert!(Instant::now() < deadline, "the sampler posted too few");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rings.load(Ordering::Relaxed), 1, "only one ring waits");

    let mut reader = Reader::default();
    let mut window = Store::new(1_000);
    let posted = {
        let mailbox = reader.take(&handoff).expect("samples were posted");
        window.catch_up(mailbox.store());
        mailbox.posted()
    };
    drop(sampler);
    let points = programs(&window);
    // A main thread stalled long enough fills the ring and drops the
    // oldest, as the ring keeps only its capacity.
    assert_eq!(
        points.len() as u64,
        posted.min(1_000),
        "no sample is missing"
    );
    assert!(points.iter().all(|point| point.is_finite()), "{points:?}");
}

#[test]
fn a_wanted_set_reaches_the_frame_on_the_next_post_and_its_rings_the_store() {
    use crate::custom::{Keep, Series, Want, Wanted};

    let mut collectors = Collectors::new(&Source::at(DESKTOP));
    let handoff = Handoff::new(60, 60);
    let mut reader = Reader::default();
    let start = Instant::now();
    let post = |collectors: &mut Collectors, second| {
        let sample = collectors.take(start + Duration::from_secs(second), false);
        handoff.post(&sample, SystemTime::now(), |_| {});
    };
    post(&mut collectors, 0);
    let mut wanted = Wanted::new();
    let busy = wanted.push(Want::name("gpu:*/busy".parse().unwrap(), Keep::History));
    let version = handoff.wanted().set(wanted.clone());
    post(&mut collectors, 1);
    post(&mut collectors, 2);
    let mailbox = reader.take(&handoff).unwrap();
    let readings = &mailbox.frame().custom;
    assert_eq!(readings.version(), version);
    assert_eq!(readings.wanted(), &wanted);
    assert_eq!(readings.of(busy).len(), 2, "the desktop's two GPUs");
    for sensor in readings.of(busy) {
        let Series::Kept(ring) = mailbox.store().custom.series(sensor) else {
            panic!("a GPU's busy share keeps its history");
        };
        assert_eq!(ring.pushed(), 2, "from the post after it was set");
    }
}
