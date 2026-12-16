//! A device whose key changes tier while it stays: `iw dev wlp2s0
//! interface add mon0 type monitor` makes an interface with `wlp2s0`'s
//! device and address, so neither is told apart by its place any more,
//! and both fall to their names. `wlp2s0` is the same device throughout:
//! the selector's sensor of it keeps its ring, unbroken, while the key it
//! shows moves from its place to its name and back. A saved name by its
//! place finds neither while both share it, and is shown as not present,
//! with how it was last seen and why: it shares its place with `mon0`.
//! When `mon0` goes, the name finds `wlp2s0` again, under the same handle,
//! so its ring goes on through the gap, unbroken.

mod fixture;

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use rinchmon::custom::{
    Began, Collision, Keep, Readings, Sensor, Series, SharedKey, State, Want, WantId, Wanted,
};
use rinchmon::frame::Frame;
use rinchmon::mailbox::{Handoff, Reader};
use rinchmon::store::Store;
use rinchmon_probe::Source;
use rinchmon_probe::names::{Device, DeviceKey, Filter, Present, Quantity, Selector, SensorName};
use rinchmon_probe::sampler::Collectors;

use fixture::{DESKTOP, copy_tree};

/// The probe's fixture, beside the desktop's, of a machine with one device
/// of each kind of id, `wlp2s0` among them: a Wi-Fi interface with a
/// random address, told apart by its place.
const DEVICE_IDS: &str = "doc-device-ids";

/// `wlp2s0`'s device, under `sys/devices`.
const PHY: &str = "pci0000:00/0000:00:1c.0/0000:02:00.0";

/// The samples taken before `mon0` is added, while it is there, and after
/// it is gone.
const BEFORE: u64 = 4;
const WHILE: u64 = 4;
const AFTER: u64 = 4;

/// Adds `mon0` to the copied fixture at `root`: `wlp2s0`'s device and
/// address, assigned as `wlp2s0`'s is, and counters of its own.
fn add_monitor(root: &Path) {
    let dir = root.join("sys/class/net/mon0");
    std::fs::create_dir_all(&dir).unwrap_or_else(|error| panic!("mon0's directory: {error}"));
    std::os::unix::fs::symlink(format!("../../../devices/{PHY}"), dir.join("device"))
        .unwrap_or_else(|error| panic!("mon0's device link: {error}"));
    let wlp2s0 = root.join("sys/class/net/wlp2s0");
    for file in ["type", "addr_assign_type", "address"] {
        std::fs::copy(wlp2s0.join(file), dir.join(file))
            .unwrap_or_else(|error| panic!("one of wlp2s0's attributes: {error}"));
    }
    std::fs::write(dir.join("ifindex"), "9\n")
        .unwrap_or_else(|error| panic!("mon0's index: {error}"));
    std::fs::write(dir.join("operstate"), "up\n")
        .unwrap_or_else(|error| panic!("mon0's state: {error}"));
}

/// `/proc/net/dev`'s text `base`, with `mon0` listed when `monitor`, and
/// each interface's received bytes counted up to `round`.
fn net_dev(base: &str, monitor: bool, round: u64) -> String {
    let mut text = String::new();
    for line in base.lines() {
        match line.split_once(':') {
            Some((name, _)) if !name.contains('|') => {
                let bytes = 1_000 + round * 4_096;
                writeln!(text, "{name}: {bytes} 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0")
                    .unwrap_or_else(|error| panic!("a line written: {error}"));
            }
            _ => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    if monitor {
        writeln!(
            text,
            "  mon0: {} 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0",
            round * 1_024
        )
        .unwrap_or_else(|error| panic!("mon0's line written: {error}"));
    }
    text
}

/// The sensor of `want` whose device is seen as `name`.
fn by_name<'a>(readings: &'a Readings, want: WantId, name: &str) -> Sensor<'a> {
    readings
        .of(want)
        .find(|sensor| sensor.seen().is_some_and(|seen| seen.name == name))
        .unwrap_or_else(|| panic!("{name}'s sensor"))
}

/// How many samples `sensor`'s ring has had pushed.
fn pushed(store: &Store, sensor: Sensor<'_>) -> u64 {
    match store.custom.series(sensor) {
        Series::Kept(ring) => ring.pushed(),
        other => panic!("a kept series, not {other:?}"),
    }
}

#[test]
fn a_key_that_moves_tier_keeps_its_devices_ring() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    copy_tree(&Path::new(DESKTOP).with_file_name(DEVICE_IDS), dir.path())
        .expect("the fixture copied");
    let source = Source::at(dir.path());
    let mut collectors = Collectors::new(&source);
    let place = {
        let sample = collectors.take(Instant::now(), false);
        let interfaces = sample.interfaces.expect("the interfaces are listed");
        let wlp2s0 = interfaces
            .items()
            .iter()
            .find(|interface| interface.stat.name == "wlp2s0")
            .expect("the fixture's wlp2s0");
        Present::interface(wlp2s0).key().expect("wlp2s0 has a key")
    };
    assert!(
        matches!(place, DeviceKey::Dev(_)),
        "wlp2s0 is told apart by its place, not {place:?}"
    );
    let mut wanted = Wanted::new();
    let saved = SensorName::new(Device::One(place.clone()), Quantity::NetRxRate)
        .expect("a name by its place");
    let named = wanted.push(Want::name(saved, Keep::History));
    let selected: SensorName = "net:*/rx-rate".parse().expect("a selector's name");
    let physical = wanted.push(Want::selector(
        Selector::new(&selected, Filter::Physical, Vec::new()).expect("a selector"),
        Keep::History,
    ));

    let handoff = Handoff::new(60, 60);
    handoff.wanted().set(wanted);
    let mut reader = Reader::default();
    let mut latest = Frame::default();
    let mut store = Store::new(60);
    let dev = dir.path().join("proc/net/dev");
    let base = std::fs::read_to_string(&dev).expect("net/dev");
    let start = Instant::now();
    let mut monitor_since = None;
    for round in 0..BEFORE + WHILE + AFTER {
        let monitor = (BEFORE..BEFORE + WHILE).contains(&round);
        if round == BEFORE {
            add_monitor(dir.path());
        }
        std::fs::write(&dev, net_dev(&base, monitor, round)).expect("net/dev written");
        let sample = collectors.take(start + Duration::from_secs(round + 1), false);
        handoff.post(&sample, SystemTime::now(), |_| {});
        let mailbox = reader.take(&handoff).expect("a new sample");
        latest.clone_from(mailbox.frame());
        store.catch_up(mailbox.store());
        drop(mailbox);
        let readings = &latest.custom;

        let wlp2s0 = by_name(readings, physical, "wlp2s0");
        let key = wlp2s0.key().expect("a present device's key");
        if monitor {
            assert_eq!(
                key,
                &DeviceKey::Name("wlp2s0".to_owned()),
                "round {round}: with mon0 present, wlp2s0 is told apart by its name"
            );
        } else {
            assert_eq!(key, &place, "round {round}: alone, by its place");
        }
        assert_eq!(
            pushed(&store, wlp2s0),
            round + 1,
            "round {round}: wlp2s0's ring is the one it had from the start"
        );
        if monitor {
            let since = *monitor_since.get_or_insert(round);
            let mon0 = by_name(readings, physical, "mon0");
            assert_eq!(
                pushed(&store, mon0),
                round - since + 1,
                "round {round}: mon0's ring is its own, from when it came"
            );
        } else {
            assert!(
                readings
                    .of(physical)
                    .all(|sensor| sensor.seen().is_none_or(|seen| seen.name != "mon0")),
                "round {round}: no sensor of mon0 while it is not there"
            );
        }

        let sensor = readings.of(named).next().expect("the name's sensor");
        check_named(&store, sensor, round, monitor);
    }
}

/// Checks the saved name's `sensor` in `round`: present while `wlp2s0` is
/// alone, and while `mon0` is there too (`monitor`) not present, with how
/// it was last seen and why; its ring the one it had from the start.
fn check_named(store: &Store, sensor: Sensor<'_>, round: u64, monitor: bool) {
    match (monitor, sensor.state()) {
        (false, State::Present) => {}
        (
            true,
            State::NotPresent {
                last_seen,
                collision,
            },
        ) => {
            assert_eq!(
                last_seen.map(|seen| seen.name.as_str()),
                Some("wlp2s0"),
                "round {round}: a place two share finds neither, and says what it last found"
            );
            let shares = Collision {
                key: SharedKey::Place,
                with: Box::new(["mon0".to_owned()]),
            };
            assert_eq!(collision, Some(&shares), "round {round}: and why");
            assert_eq!(shares.to_string(), "shares its place with mon0");
        }
        (_, state) => panic!("round {round}: the name's sensor is {state:?}"),
    }
    assert_eq!(
        pushed(store, sensor),
        round + 1,
        "round {round}: the name's ring goes on through the gap"
    );
    assert_eq!(
        sensor.began(),
        Began::Fresh,
        "round {round}: wlp2s0 came back under its own handle: no break"
    );
}
