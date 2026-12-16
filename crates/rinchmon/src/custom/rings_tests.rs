//! The rings: one per history-keeping sensor up to the cap, following its
//! sensor as the set changes, and copied to the window a sample at a time.

use std::time::{Duration, Instant, SystemTime};

use rinchmon_probe::Source;
use rinchmon_probe::names::{Device, DeviceKey, Quantity, SensorName};
use rinchmon_probe::sampler::Collectors;

use super::resolve_tests::{copy_fixture, fixture, give_wwid, name};
use super::{Began, Keep, MAX_KEPT, OverCap, Series, State, Want, WantId, Wanted};
use crate::frame::Frame;
use crate::store::Store;

/// The desktop's frames, recorded into a store.
struct Recorded {
    collectors: Collectors,
    frame: Frame,
    store: Store,
    start: Instant,
    seconds: u64,
}

impl Recorded {
    fn new() -> Self {
        Self::of(&fixture("desktop-32-threads"))
    }

    fn of(source: &Source) -> Self {
        Self {
            collectors: Collectors::new(source),
            frame: Frame::default(),
            store: Store::new(60),
            start: Instant::now(),
            seconds: 0,
        }
    }

    fn step(&mut self) {
        self.seconds += 1;
        let at = self.start + Duration::from_secs(self.seconds);
        self.frame.fill(&self.collectors.take(at, false));
        self.store.record(&self.frame, SystemTime::now());
    }

    fn want(&mut self, wanted: &Wanted, version: u64) {
        self.frame.custom.want(wanted, version);
        self.step();
    }

    /// How many samples the ring of `want`'s first sensor holds.
    fn pushed(&self, want: WantId) -> Option<u64> {
        let sensor = self.frame.custom.of(want).next()?;
        match self.store.custom.series(sensor) {
            Series::Kept(history) => Some(history.pushed()),
            Series::Latest | Series::OverCap | Series::NotYet => None,
        }
    }
}

/// `count` wants of the disks' total read rate, each keeping a history.
fn totals(count: usize) -> Wanted {
    let mut wanted = Wanted::new();
    for _ in 0..count {
        wanted.push(Want::name(name("disk:total/read-rate"), Keep::History));
    }
    wanted
}

#[test]
fn the_series_past_the_cap_are_refused_and_reported() {
    let mut recorded = Recorded::new();
    recorded.want(&totals(MAX_KEPT), 1);
    assert_eq!(recorded.frame.custom.over_cap(), None, "{MAX_KEPT} fit");
    assert_eq!(recorded.store.custom.len(), MAX_KEPT);

    recorded.want(&totals(MAX_KEPT + 1), 2);
    let over = recorded.frame.custom.over_cap();
    assert_eq!(
        over,
        Some(OverCap {
            asked: MAX_KEPT + 1,
            kept: MAX_KEPT
        })
    );
    assert_eq!(
        over.map(|over| over.to_string()).as_deref(),
        Some("too many graphed series: showing the first 256 of 257")
    );
    assert_eq!(
        recorded.store.custom.len(),
        MAX_KEPT,
        "no ring for the 257th"
    );
    let sensors: Vec<_> = recorded.frame.custom.sensors().collect();
    assert!(matches!(
        recorded.store.custom.series(sensors[MAX_KEPT - 1]),
        Series::Kept(_)
    ));
    assert_eq!(
        recorded.store.custom.series(sensors[MAX_KEPT]),
        Series::OverCap,
        "the 257th keeps its latest value alone"
    );
    assert!(!sensors[MAX_KEPT].value().is_nan(), "which is still read");
}

#[test]
fn a_latest_value_keeps_no_ring() {
    let mut recorded = Recorded::new();
    let mut wanted = Wanted::new();
    let latest = wanted.push(Want::name(name("gpu:*/busy"), Keep::Latest));
    recorded.want(&wanted, 1);
    assert!(recorded.store.custom.is_empty());
    let sensor = recorded.frame.custom.of(latest).next().unwrap();
    assert_eq!(recorded.store.custom.series(sensor), Series::Latest);
}

#[test]
fn a_ring_follows_its_sensor_when_the_set_changes() {
    let mut recorded = Recorded::new();
    let mut first = Wanted::new();
    let busy = first.push(Want::name(name("gpu:*/busy"), Keep::History));
    recorded.want(&first, 1);
    recorded.step();
    recorded.step();
    assert_eq!(recorded.pushed(busy), Some(3));

    let mut second = Wanted::new();
    let total = second.push(Want::name(name("net:total/rx-rate"), Keep::History));
    let moved = second.push(Want::name(name("gpu:*/busy"), Keep::History));
    recorded.want(&second, 2);
    assert_eq!(recorded.pushed(moved), Some(4), "the GPUs' rings were kept");
    assert_eq!(
        recorded.pushed(total),
        Some(1),
        "a new series starts afresh"
    );
    assert_eq!(recorded.store.custom.len(), 3);

    recorded.want(&Wanted::new(), 3);
    assert!(
        recorded.store.custom.is_empty(),
        "a series that goes takes its ring"
    );
}

/// Checks that `window`'s rings are each a copy of the one of the same
/// sensor in `recorded`, as many samples long. (A gap is `NaN`, which is
/// equal to nothing, so rings are compared by what they hold, not by `==`.)
fn caught_up(window: &Store, recorded: &Recorded) {
    assert_eq!(window.custom.len(), recorded.store.custom.len());
    for sensor in recorded.frame.custom.sensors() {
        match (
            window.custom.series(sensor),
            recorded.store.custom.series(sensor),
        ) {
            (Series::Kept(copy), Series::Kept(source)) => {
                assert_eq!(copy.pushed(), source.pushed());
                assert!(copy.follows(source));
                let bits = |history: &crate::history::History<f64>| -> Vec<u64> {
                    history.iter().map(f64::to_bits).collect()
                };
                assert_eq!(bits(copy), bits(source));
            }
            (copy, source) => assert_eq!(copy, source),
        }
    }
}

#[test]
fn the_window_copies_only_what_is_new_and_finds_a_ring_that_moved() {
    let mut recorded = Recorded::new();
    let mut first = Wanted::new();
    first.push(Want::name(name("gpu:*/busy"), Keep::History));
    recorded.want(&first, 1);
    let mut window = Store::new(60);
    let mut latest = Frame::default();
    window.catch_up(&recorded.store);
    latest.clone_from(&recorded.frame);
    recorded.step();
    window.catch_up(&recorded.store);
    caught_up(&window, &recorded);

    let mut second = Wanted::new();
    second.push(Want::name(name("disk:*/busy"), Keep::History));
    let moved = second.push(Want::name(name("gpu:*/busy"), Keep::History));
    recorded.want(&second, 2);
    // Before the copy catches up, its rings are in the old layout's
    // places, and each GPU's is found by its sensor, a sample behind.
    for sensor in recorded.frame.custom.of(moved) {
        let (Series::Kept(copy), Series::Kept(source)) = (
            window.custom.series(sensor),
            recorded.store.custom.series(sensor),
        ) else {
            panic!("the GPUs keep their rings");
        };
        assert_eq!((copy.pushed(), source.pushed()), (2, 3));
        assert!(copy.follows(source), "so only the new sample is copied");
    }
    window.catch_up(&recorded.store);
    latest.clone_from(&recorded.frame);
    caught_up(&window, &recorded);
    assert_eq!(
        latest.custom.generation(),
        recorded.frame.custom.generation()
    );
}

#[test]
fn a_ring_follows_its_device_by_the_probes_handle_when_the_list_moves_under_it() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    let diskstats = dir.path().join("proc/diskstats");
    let text = std::fs::read_to_string(&diskstats).unwrap();
    let mut recorded = Recorded::of(&source);
    let mut wanted = Wanted::new();
    let each = wanted.push(Want::name(name("disk:*/read-rate"), Keep::History));
    recorded.want(&wanted, 1);
    recorded.step();
    let pushed = |recorded: &Recorded, disk: &str| {
        let sensor = recorded
            .frame
            .custom
            .of(each)
            .find(|sensor| sensor.seen().is_some_and(|seen| seen.name == disk))?;
        match recorded.store.custom.series(sensor) {
            Series::Kept(history) => Some(history.pushed()),
            _ => None,
        }
    };
    assert_eq!(pushed(&recorded, "nvme1n1"), Some(2));

    // The first disk goes: every other moves up the list, and keeps its
    // ring, since it is followed by its handle, not its place in the list.
    let without: String = text
        .split_inclusive('\n')
        .filter(|line| line.split_whitespace().nth(2) != Some("nvme0n1"))
        .collect();
    std::fs::write(&diskstats, without).unwrap();
    recorded.step();
    assert_eq!(pushed(&recorded, "nvme0n1"), None, "the disk that went");
    assert_eq!(pushed(&recorded, "nvme1n1"), Some(3), "moved, and kept");

    // It comes back: as a device found again, with a new handle and ring.
    std::fs::write(&diskstats, &text).unwrap();
    recorded.step();
    assert_eq!(pushed(&recorded, "nvme0n1"), Some(1));
    assert_eq!(pushed(&recorded, "nvme1n1"), Some(4));
}

#[test]
fn a_name_that_finds_another_device_starts_a_new_ring_and_says_so() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    give_wwid(dir.path());
    let block = dir.path().join("sys/class/block");
    let diskstats = dir.path().join("proc/diskstats");
    let text = std::fs::read_to_string(&diskstats).unwrap();
    let mut recorded = Recorded::of(&source);
    let mut wanted = Wanted::new();
    let key = DeviceKey::Wwid("eui.0025385b71b0a1c2".to_owned());
    let named = SensorName::new(Device::One(key), Quantity::DiskReadRate).unwrap();
    let by_wwid = wanted.push(Want::name(named, Keep::History));
    recorded.want(&wanted, 1);
    recorded.step();
    let sensor = |recorded: &Recorded| {
        let sensor = recorded.frame.custom.of(by_wwid).next().unwrap();
        let seen = sensor.seen().map(|seen| seen.name.clone());
        (
            sensor.began(),
            matches!(sensor.state(), State::Present),
            seen,
        )
    };
    assert_eq!(
        sensor(&recorded),
        (Began::Fresh, true, Some("nvme0n1".to_owned()))
    );
    assert_eq!(recorded.pushed(by_wwid), Some(2));

    // Both NVMe disks go; while gone, the name keeps its ring, with a gap.
    let without: String = text
        .split_inclusive('\n')
        .filter(|line| {
            !line
                .split_whitespace()
                .nth(2)
                .is_some_and(|disk| disk.starts_with("nvme"))
        })
        .collect();
    std::fs::write(&diskstats, without).unwrap();
    recorded.step();
    assert_eq!(
        sensor(&recorded),
        (Began::Fresh, false, Some("nvme0n1".to_owned()))
    );
    assert_eq!(recorded.pushed(by_wwid), Some(3));

    // They come back with the wwid moved to the other disk: the name finds
    // another device, with another handle, and starts a new ring there.
    std::fs::write(block.join("nvme0n1/wwid"), "eui.00000000000000ff\n").unwrap();
    std::fs::write(block.join("nvme1n1/wwid"), "eui.0025385b71b0a1c2\n").unwrap();
    std::fs::write(&diskstats, &text).unwrap();
    recorded.step();
    assert_eq!(
        sensor(&recorded),
        (Began::NewDevice, true, Some("nvme1n1".to_owned())),
        "the break is reported"
    );
    assert_eq!(recorded.pushed(by_wwid), Some(1), "a new ring");
    assert_eq!(recorded.store.custom.len(), 1, "the old ring went");
    recorded.step();
    assert_eq!(recorded.pushed(by_wwid), Some(2), "and it goes on");
    assert_eq!(sensor(&recorded).0, Began::NewDevice);
}
