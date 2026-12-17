//! When the readings resolve their set again, and what a sensor whose
//! device goes, or whose class cannot be listed, shows.

use std::path::Path;
use std::time::{Duration, Instant};

use rinchmon_probe::names::{Device, Kind, Present, Quantity, SensorName};
use rinchmon_probe::sampler::Collectors;

use super::resolve_tests::{copy_fixture, fixture, give_wwid, name};
use super::{Keep, SeenAs, Sensor, State, Want, WantId, Wanted};
use crate::frame::Frame;

/// A frame sampled from `collectors` a second after the last, from
/// `start`.
struct Sampled {
    collectors: Collectors,
    frame: Frame,
    start: Instant,
    seconds: u64,
}

impl Sampled {
    fn new(collectors: Collectors) -> Self {
        let mut sampled = Self {
            collectors,
            frame: Frame::default(),
            start: Instant::now(),
            seconds: 0,
        };
        sampled.step();
        sampled
    }

    fn step(&mut self) {
        self.seconds += 1;
        let at = self.start + Duration::from_secs(self.seconds);
        self.frame.fill(&self.collectors.take(at, false));
    }

    fn want(&mut self, wanted: &Wanted, version: u64) {
        self.frame.custom.want(wanted, version);
        self.step();
    }

    fn states(&self, want: WantId) -> Vec<State<'_>> {
        self.frame.custom.of(want).map(Sensor::state).collect()
    }

    /// Whether every sensor of `want` is a gap not known to be present,
    /// as while its class cannot be listed.
    fn unlisted_gaps(&self, want: WantId) -> bool {
        self.frame
            .custom
            .of(want)
            .all(|sensor| sensor.state() == State::Unlisted && sensor.value().is_nan())
    }
}

/// Rewrites the file `relative` under `root` without the lines holding
/// ` name `.
fn without(root: &Path, relative: &str, name: &str) -> String {
    let path = root.join(relative);
    let text = std::fs::read_to_string(&path).unwrap();
    let kept: String = text
        .split_inclusive('\n')
        .filter(|line| {
            !format!(" {} ", line.trim().replace(':', " ")).contains(&format!(" {name} "))
        })
        .collect();
    std::fs::write(path, kept).unwrap();
    text
}

/// The first whole disk of the frame's sample, by its key and name: one
/// given a wwid ([`give_wwid`]).
fn whole_disk(collectors: &mut Collectors) -> (rinchmon_probe::names::DeviceKey, String) {
    let sample = collectors.take(Instant::now(), false);
    let disks = sample.disks.unwrap();
    let disk = disks
        .items()
        .iter()
        .find(|disk| Present::disk(disk).kind == Kind::WholeDisk)
        .unwrap();
    let key = Present::disk(disk).key().expect("a whole disk has a key");
    (key, disk.stat.name.clone())
}

#[test]
fn nothing_is_resolved_until_a_set_is_asked_for_and_then_on_the_next_sample() {
    let mut sampled = Sampled::new(Collectors::new(&fixture("desktop-32-threads")));
    assert_eq!(sampled.frame.custom.generation(), 0);
    assert_eq!(sampled.frame.custom.sensors().len(), 0);
    let mut wanted = Wanted::new();
    let busy = wanted.push(Want::name(name("gpu:*/busy"), Keep::History));
    sampled.frame.custom.want(&wanted, 3);
    assert_eq!(
        sampled.frame.custom.version(),
        0,
        "not before the next sample"
    );
    sampled.step();
    assert_eq!(sampled.frame.custom.version(), 3);
    assert_ne!(sampled.frame.custom.generation(), 0);
    assert_eq!(sampled.states(busy), [State::Present, State::Present]);
}

#[test]
fn a_steady_sample_resolves_nothing_again() {
    let mut sampled = Sampled::new(Collectors::new(&fixture("desktop-32-threads")));
    let mut wanted = Wanted::new();
    wanted.push(Want::name(name("disk:*/busy"), Keep::History));
    wanted.push(Want::name(name("net:*/rx-rate"), Keep::Latest));
    wanted.push(Want::name(name("gpu:*/busy"), Keep::History));
    sampled.want(&wanted, 1);
    let generation = sampled.frame.custom.generation();
    for _ in 0..5 {
        sampled.step();
    }
    assert_eq!(sampled.frame.custom.generation(), generation);
}

#[test]
fn a_list_the_set_names_resolves_again_when_it_changes_and_others_do_not() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    give_wwid(dir.path());
    let mut collectors = Collectors::new(&source);
    let (key, disk) = whole_disk(&mut collectors);
    let mut sampled = Sampled::new(collectors);
    let mut gpus_only = Wanted::new();
    gpus_only.push(Want::name(name("gpu:*/busy"), Keep::History));
    sampled.want(&gpus_only, 1);
    let generation = sampled.frame.custom.generation();
    let stats = without(dir.path(), "proc/diskstats", &disk);
    sampled.step();
    assert_eq!(
        sampled.frame.custom.generation(),
        generation,
        "no disk is named"
    );
    std::fs::write(dir.path().join("proc/diskstats"), &stats).unwrap();
    sampled.step();

    let mut wanted = Wanted::new();
    let named = SensorName::new(Device::One(key), Quantity::DiskReadRate).unwrap();
    let by_key = wanted.push(Want::name(named, Keep::History));
    let each = wanted.push(Want::name(name("disk:*/busy"), Keep::Latest));
    sampled.want(&wanted, 2);
    let generation = sampled.frame.custom.generation();
    let disks = sampled.frame.custom.of(each).len();
    let seen = sampled
        .frame
        .custom
        .of(by_key)
        .next()
        .unwrap()
        .seen()
        .cloned();
    assert_eq!(
        seen.as_ref().map(|seen| seen.name.as_str()),
        Some(disk.as_str())
    );

    without(dir.path(), "proc/diskstats", &disk);
    sampled.step();
    assert_ne!(
        sampled.frame.custom.generation(),
        generation,
        "a disk named went"
    );
    assert_eq!(
        sampled.states(by_key),
        [State::NotPresent {
            last_seen: seen.as_ref(),
            collision: None,
        }],
        "shown as it was last seen"
    );
    assert!(
        sampled
            .frame
            .custom
            .of(by_key)
            .all(|sensor| sensor.value().is_nan())
    );
    assert_eq!(
        sampled.frame.custom.of(each).len(),
        disks - 1,
        "the selector follows"
    );

    std::fs::write(dir.path().join("proc/diskstats"), &stats).unwrap();
    sampled.step();
    assert_eq!(
        sampled.states(by_key),
        [State::Present],
        "found again when it comes back"
    );
    assert_eq!(sampled.frame.custom.of(each).len(), disks);
}

#[test]
fn a_class_that_cannot_be_listed_keeps_its_devices_through_a_new_set() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    let mut sampled = Sampled::new(Collectors::new(&source));
    let mut wanted = Wanted::new();
    let each = wanted.push(Want::name(name("disk:*/busy"), Keep::History));
    let named = wanted.push(
        Want::name(name("disk:wwid=eui.ffffffffffffffff/busy"), Keep::Latest).last_seen_as(
            SeenAs {
                name: "sdz".to_owned(),
                label: "Gone".to_owned(),
            },
        ),
    );
    sampled.want(&wanted, 1);
    let generation = sampled.frame.custom.generation();
    let ids =
        |sampled: &Sampled| -> Vec<u64> { sampled.frame.custom.of(each).map(Sensor::id).collect() };
    let devices = ids(&sampled);
    let keys = |sampled: &Sampled| -> Vec<Option<rinchmon_probe::names::DeviceKey>> {
        sampled
            .frame
            .custom
            .of(each)
            .map(|sensor| sensor.key().cloned())
            .collect()
    };
    let device_keys = keys(&sampled);
    assert!(!devices.is_empty(), "the fixture has disks");
    let path = dir.path().join("proc/diskstats");
    let stats = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    sampled.step();
    assert_eq!(
        sampled.frame.custom.generation(),
        generation,
        "nothing to resolve against"
    );
    assert_eq!(ids(&sampled), devices);
    assert!(
        sampled.unlisted_gaps(each),
        "gaps, not known to be present while the disks cannot be listed"
    );

    // A new set while the disks cannot be listed: each want the old set
    // had keeps the devices it had, and their rings, as gaps.
    let mut more = wanted.clone();
    let new = more.push(Want::name(name("disk:*/read-rate"), Keep::History));
    sampled.want(&more, 2);
    assert_ne!(sampled.frame.custom.generation(), generation, "resolved");
    assert_eq!(ids(&sampled), devices, "one failed read erases no history");
    assert!(sampled.unlisted_gaps(each));
    assert_eq!(keys(&sampled), device_keys, "kept with their keys");
    let gone = sampled.frame.custom.of(named).next().unwrap();
    assert_eq!(gone.state(), State::Unlisted);
    assert_eq!(gone.seen().map(|seen| seen.name.as_str()), Some("sdz"));
    assert_eq!(
        sampled.states(new),
        [State::Unlisted],
        "a want with no devices yet waits for the list"
    );

    std::fs::write(&path, stats).unwrap();
    sampled.step();
    assert_eq!(
        ids(&sampled),
        devices,
        "resolved again once listed, by handle"
    );
    assert_eq!(
        sampled.frame.custom.of(new).len(),
        devices.len(),
        "and the new want finds them"
    );
    assert!(
        sampled
            .states(each)
            .iter()
            .all(|state| *state == State::Present),
        "present again once listed"
    );
    assert!(matches!(
        sampled.states(named)[..],
        [State::NotPresent { last_seen: Some(seen), .. }] if seen.name == "sdz"
    ));
}

#[test]
fn a_total_stays_a_total_while_its_class_cannot_be_listed() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    let mut sampled = Sampled::new(Collectors::new(&source));
    let mut wanted = Wanted::new();
    let total = wanted.push(Want::name(name("disk:total/read-rate"), Keep::History));
    sampled.want(&wanted, 1);
    sampled.step();
    assert_eq!(sampled.states(total), [State::Total]);
    assert!(
        sampled
            .frame
            .custom
            .of(total)
            .all(|sensor| sensor.value().is_finite())
    );
    std::fs::remove_file(dir.path().join("proc/diskstats")).unwrap();
    sampled.step();
    assert_eq!(sampled.states(total), [State::Total], "not Unlisted");
    assert!(
        sampled
            .frame
            .custom
            .of(total)
            .all(|sensor| sensor.value().is_nan()),
        "a gap: there is nothing to add up"
    );
}

#[test]
fn a_copy_takes_the_layout_only_when_it_is_another() {
    let mut sampled = Sampled::new(Collectors::new(&fixture("desktop-32-threads")));
    let mut wanted = Wanted::new();
    let each = wanted.push(Want::name(name("disk:*/busy"), Keep::History));
    sampled.want(&wanted, 1);
    let mut copy = sampled.frame.custom.clone();
    assert_eq!(
        (copy.generation(), copy.version()),
        (sampled.frame.custom.generation(), 1)
    );
    sampled.step();
    copy.clone_from(&sampled.frame.custom);
    assert_eq!(copy.generation(), sampled.frame.custom.generation());
    let mut other = Wanted::new();
    other.push(Want::name(name("net:total/rx-rate"), Keep::Latest));
    sampled.want(&other, 2);
    copy.clone_from(&sampled.frame.custom);
    assert_eq!(copy.version(), 2);
    assert_eq!(copy.wanted(), &other);
    assert_eq!(
        copy.of(each).len(),
        1,
        "the second set's first want is the total"
    );
}
