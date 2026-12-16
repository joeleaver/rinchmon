//! Devices that come and go under a wanted set of names and selectors: a
//! disk and an interface leave and come back, again and again, on a copy
//! of the desktop fixture. Each time, the slots are resolved again (and
//! only then), the selectors follow the devices, and a name whose device
//! went is shown as not present, with how it was last seen, until it comes
//! back. Its ring goes on through the gap, so its history is unbroken.
//! What the window shows is checked on the window's copies.

mod fixture;

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use rinchmon::custom::{Keep, Readings, Series, State, Want, WantId, Wanted};
use rinchmon::frame::Frame;
use rinchmon::mailbox::{Handoff, Reader};
use rinchmon::store::Store;
use rinchmon_probe::Source;
use rinchmon_probe::names::{Device, Filter, Kind, Present, Quantity, Selector, SensorName};
use rinchmon_probe::sampler::Collectors;

use fixture::{DESKTOP, copy_tree};

/// Rounds of devices coming and going.
const ROUNDS: u64 = 200;

/// `text` without the lines whose name, the field before the counters, is
/// `name`.
fn without(text: &str, name: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| {
            let fields = line.replace(':', " ");
            !fields.split_whitespace().any(|field| field == name)
        })
        .collect()
}

/// `text` as it is when `name` is present, and without it when not.
fn listed(text: &str, name: &str, present: bool) -> String {
    if present {
        text.to_owned()
    } else {
        without(text, name)
    }
}

/// The first whole disk and the first physical interface of `collectors`'
/// next sample that have a key, each by its key and its kernel name.
fn devices(collectors: &mut Collectors) -> ((SensorName, String), (SensorName, String)) {
    let sample = collectors.take(Instant::now(), false);
    let disk = sample
        .disks
        .unwrap_or_else(|error| panic!("the disks are listed: {error}"))
        .items()
        .iter()
        .find(|disk| {
            let present = Present::disk(disk);
            present.kind == Kind::WholeDisk && present.key().is_some()
        })
        .unwrap_or_else(|| panic!("a whole disk with a key"));
    let interface = sample
        .interfaces
        .unwrap_or_else(|error| panic!("the interfaces are listed: {error}"))
        .items()
        .iter()
        .find(|interface| {
            let present = Present::interface(interface);
            present.kind == Kind::PhysicalInterface && present.key().is_some()
        })
        .unwrap_or_else(|| panic!("a physical interface with a key"));
    let named = |present: Present<'_>, quantity| {
        SensorName::new(
            Device::One(
                present
                    .key()
                    .unwrap_or_else(|| panic!("a device with a key")),
            ),
            quantity,
        )
        .unwrap_or_else(|| panic!("a device's name"))
    };
    (
        (
            named(Present::disk(disk), Quantity::DiskReadRate),
            disk.stat.name.clone(),
        ),
        (
            named(Present::interface(interface), Quantity::NetRxRate),
            interface.stat.name.clone(),
        ),
    )
}

/// The one sensor of `want`'s state, owned enough to compare.
fn state_of(readings: &Readings, want: WantId) -> (bool, Option<String>) {
    let sensors: Vec<_> = readings.of(want).collect();
    assert_eq!(sensors.len(), 1, "a name is one sensor");
    match sensors[0].state() {
        State::Present => (true, sensors[0].seen().map(|seen| seen.name.clone())),
        State::NotPresent { last_seen } => (false, last_seen.map(|seen| seen.name.clone())),
        other => panic!("a name of a listed class is present or not: {other:?}"),
    }
}

/// A copy of the desktop fixture, with a key for its first whole disk and
/// its wired interface.
///
/// The fixture was captured without `nvme0n1`'s `wwid` or its wired
/// interface's address, so neither has a key: the copy gives them what a
/// real one reports.
fn desktop_with_keys() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("a temporary directory: {error}"));
    copy_tree(Path::new(DESKTOP), dir.path())
        .unwrap_or_else(|error| panic!("the fixture copied: {error}"));
    let sys = dir.path().join("sys/class");
    for (file, value) in [
        ("block/nvme0n1/wwid", "eui.0025385b71b0a1c2"),
        ("net/eno1/address", "3c:7c:3f:1a:2b:3c"),
        ("net/eno1/addr_assign_type", "0"),
    ] {
        std::fs::write(sys.join(file), format!("{value}\n"))
            .unwrap_or_else(|error| panic!("{file} written: {error}"));
    }
    dir
}

/// Which of the disk and the interface are present in `round`.
fn here(round: u64) -> (bool, bool) {
    ((round / 3).is_multiple_of(2), (round / 5).is_multiple_of(2))
}

#[test]
fn devices_that_come_and_go_resolve_again_and_show_while_gone() {
    let dir = desktop_with_keys();
    let source = Source::at(dir.path());
    let mut collectors = Collectors::new(&source);
    let ((disk, disk_name), (interface, interface_name)) = devices(&mut collectors);
    let selector = |text: &str, filter| {
        let name: SensorName = text.parse().expect("a selector's name");
        Want::selector(
            Selector::new(&name, filter, Vec::new()).expect("a selector"),
            Keep::History,
        )
    };
    let mut wanted = Wanted::new();
    let by_disk = wanted.push(Want::name(disk, Keep::History));
    let whole = wanted.push(selector("disk:*/busy", Filter::WholeDisks));
    let by_interface = wanted.push(Want::name(interface, Keep::History));
    let physical = wanted.push(selector("net:*/rx-rate", Filter::Physical));

    let handoff = Handoff::new(60, 60);
    handoff.wanted().set(wanted);
    let mut reader = Reader::default();
    let mut latest = Frame::default();
    let mut store = Store::new(60);
    let diskstats = dir.path().join("proc/diskstats");
    let net_dev = dir.path().join("proc/net/dev");
    let disks = std::fs::read_to_string(&diskstats).expect("diskstats");
    let net = std::fs::read_to_string(&net_dev).expect("net/dev");
    let start = Instant::now();
    let mut counts = None;
    let mut last = (true, true);
    let mut generation = 0;
    let mut resolutions = 0;
    for round in 0..ROUNDS {
        let here = here(round);
        let disk_text = listed(&disks, &disk_name, here.0);
        let net_text = listed(&net, &interface_name, here.1);
        std::fs::write(&diskstats, disk_text).expect("diskstats written");
        std::fs::write(&net_dev, net_text).expect("net/dev written");
        let sample = collectors.take(start + Duration::from_secs(round + 1), false);
        handoff.post(&sample, SystemTime::now(), |_| {});
        let mailbox = reader.take(&handoff).expect("a new sample");
        latest.clone_from(mailbox.frame());
        store.catch_up(mailbox.store());
        drop(mailbox);

        let readings = &latest.custom;
        if readings.generation() != generation {
            generation = readings.generation();
            resolutions += 1;
        }
        let (whole_disks, physicals) =
            *counts.get_or_insert((readings.of(whole).len(), readings.of(physical).len()));
        assert_eq!(
            readings.of(whole).len(),
            whole_disks - usize::from(!here.0),
            "round {round}: the selector follows the disks"
        );
        assert_eq!(
            readings.of(physical).len(),
            physicals - usize::from(!here.1),
            "round {round}: and the interfaces"
        );
        assert_eq!(
            state_of(readings, by_disk),
            (here.0, Some(disk_name.clone())),
            "round {round}: the disk is present, or shown as last seen"
        );
        assert_eq!(
            state_of(readings, by_interface),
            (here.1, Some(interface_name.clone())),
            "round {round}: the interface is present, or shown as last seen"
        );
        let sensor = readings.of(by_disk).next().expect("the disk's sensor");
        let Series::Kept(ring) = store.custom.series(sensor) else {
            panic!("round {round}: the disk's ring is kept while it is gone");
        };
        assert_eq!(
            ring.pushed(),
            round + 1,
            "round {round}: its history goes on through the gaps"
        );
        if !here.0 {
            assert!(ring.latest().is_some_and(f64::is_nan), "a gap while gone");
        }
        if round > 0 && here != last {
            assert_eq!(
                resolutions,
                1 + changes_so_far(round),
                "round {round}: resolved again when a device came or went"
            );
        }
        last = here;
    }
    assert_eq!(
        resolutions,
        1 + changes_so_far(ROUNDS - 1),
        "resolved on the first sample and on each change, and on no other"
    );
}

/// How many rounds up to `round` changed which devices are present.
fn changes_so_far(round: u64) -> usize {
    (1..=round).filter(|&at| here(at) != here(at - 1)).count()
}
