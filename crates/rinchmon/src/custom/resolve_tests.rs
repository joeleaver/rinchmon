//! Resolution on every fixture machine: each name finds the device its key
//! means, each selector the devices its filter takes, a total is what the
//! Disks and Network cards total, and a key no device has is not present.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::names::{
    Class, Device, DeviceKey, Filter, Kind, Present, Quantity, Selector, SensorName,
};
use rinchmon_probe::sampler::{Collectors, Sample};

use super::{Keep, Readings, SeenAs, Sensor, State, Want, WantId, Wanted};
use crate::frame::Frame;

/// The probe's fixture machines.
pub(super) fn machines() -> Vec<PathBuf> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rinchmon-probe/tests/fixtures");
    let mut machines: Vec<PathBuf> = std::fs::read_dir(fixtures)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    machines.sort();
    machines
}

/// The probe's fixture `name`.
pub(super) fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures")
            .join(name),
    )
}

/// The name `text` writes.
pub(super) fn name(text: &str) -> SensorName {
    text.parse().unwrap()
}

/// `text`, a selector's name, narrowed by `filter`.
fn selector(text: &str, filter: Filter) -> Want {
    Want::selector(
        Selector::new(&name(text), filter, Vec::new()).unwrap(),
        Keep::History,
    )
}

/// The devices of `class` in `sample`, with the kernel's name of each.
fn devices<'a>(sample: &Sample<'a>, class: Class) -> Option<Vec<(Present<'a>, &'a str)>> {
    match class {
        Class::Disk => sample.disks.ok().map(|disks| {
            disks
                .items()
                .iter()
                .map(|disk| (Present::disk(disk), disk.stat.name.as_str()))
                .collect()
        }),
        Class::Net => sample.interfaces.ok().map(|interfaces| {
            interfaces
                .items()
                .iter()
                .map(|interface| (Present::interface(interface), interface.stat.name.as_str()))
                .collect()
        }),
        Class::Gpu => sample.gpus.ok().map(|gpus| {
            gpus.iter()
                .map(|gpu| (Present::gpu(gpu), gpu.card()))
                .collect()
        }),
    }
}

/// The key of each device of `class` in `sample` that `filter` admits, in
/// order: `None` for a keyless one.
fn keys_of(sample: &Sample<'_>, class: Class, filter: Filter) -> Vec<Option<DeviceKey>> {
    devices(sample, class)
        .unwrap_or_default()
        .iter()
        .filter(|(device, _)| filter.admits(device.kind))
        .map(|(device, _)| device.key())
        .collect()
}

/// A quantity each device of `class` reports.
fn quantity_of(class: Class) -> Quantity {
    match class {
        Class::Disk => Quantity::DiskBusy,
        Class::Net => Quantity::NetRxRate,
        Class::Gpu => Quantity::GpuBusy,
    }
}

/// The names of the sensors of `want`, as seen now.
fn seen_names(frame: &Frame, want: WantId) -> Vec<String> {
    frame
        .custom
        .of(want)
        .map(|sensor| {
            sensor
                .seen()
                .map(|seen| seen.name.clone())
                .unwrap_or_default()
        })
        .collect()
}

/// Whether `value` is `expected`, or both are missing.
fn same(value: f64, expected: Option<f64>) -> bool {
    expected.map_or(value.is_nan(), |expected| {
        (value - expected).abs() <= 1e-9 * expected.abs().max(1.0)
    })
}

#[test]
fn every_machine_resolves_its_names_and_selectors() {
    let machines = machines();
    assert!(
        machines.len() > 5,
        "only {} fixture machines",
        machines.len()
    );
    let mut most_gpus = 0;
    for machine in machines {
        let label = machine.display().to_string();
        let gpus = resolve_on(&Source::at(&machine), &label);
        most_gpus = most_gpus.max(gpus);
    }
    assert!(
        most_gpus >= 2,
        "some machine's GPU selector takes several devices"
    );
}

/// Resolves a set naming every class on `source`, checks it, and says how
/// many GPUs the GPU selector took.
fn resolve_on(source: &Source, machine: &str) -> usize {
    let mut collectors = Collectors::new(source);
    let start = Instant::now();
    let mut frame = Frame::default();
    frame.fill(&collectors.take(start, false));
    let sample = collectors.take(start + Duration::from_secs(1), false);

    let mut wanted = Wanted::new();
    let each_disk = wanted.push(Want::name(name("disk:*/busy"), Keep::History));
    let whole = wanted.push(selector("disk:*/read-rate", Filter::WholeDisks));
    let physical = wanted.push(selector("net:*/rx-rate", Filter::Physical));
    let each_net = wanted.push(Want::name(name("net:*/tx-rate"), Keep::Latest));
    let each_gpu = wanted.push(Want::name(name("gpu:*/busy"), Keep::History));
    let disk_total = wanted.push(Want::name(name("disk:total/read-rate"), Keep::History));
    let net_total = wanted.push(Want::name(name("net:total/rx-rate"), Keep::Latest));
    let absent = wanted.push(Want::name(
        name("disk:wwid=eui.ffffffffffffffff/busy"),
        Keep::History,
    ));
    let hint = SeenAs {
        name: "eth9".to_owned(),
        label: String::new(),
    };
    let hinted = wanted.push(
        Want::name(name("net:mac=02:00:5e:00:53:01/rx-rate"), Keep::Latest)
            .last_seen_as(hint.clone()),
    );
    // One name for each device present that has a key, by the key a name
    // made now saves.
    let mut by_key = Vec::new();
    for class in Class::ALL {
        let Some(present) = devices(&sample, class) else {
            continue;
        };
        for (device, _) in &present {
            let Some(key) = device.key() else {
                continue;
            };
            let first = key.find(present.iter().map(|(device, _)| *device)).unwrap();
            let named = SensorName::new(Device::One(key), quantity_of(class)).unwrap();
            by_key.push((
                wanted.push(Want::name(named, Keep::Latest)),
                present[first].1,
            ));
        }
    }
    frame.custom.want(&wanted, 7);
    frame.fill(&sample);
    let readings = &frame.custom;
    assert_eq!(readings.version(), 7, "{machine}");
    assert_eq!(readings.wanted(), &wanted, "{machine}");

    for (want, class, filter) in [
        (each_disk, Class::Disk, Filter::All),
        (whole, Class::Disk, Filter::WholeDisks),
        (physical, Class::Net, Filter::Physical),
        (each_net, Class::Net, Filter::All),
        (each_gpu, Class::Gpu, Filter::All),
    ] {
        check_each(machine, &sample, &frame, want, (class, filter));
    }

    for (want, expected) in [
        (disk_total, frame.disk_rates().map(|(read, _)| read)),
        (net_total, frame.net_rates().map(|(rx, _)| rx)),
    ] {
        let sensors: Vec<_> = readings.of(want).collect();
        assert_eq!(sensors.len(), 1, "{machine}");
        assert_eq!(sensors[0].state(), State::Total);
        assert!(
            same(sensors[0].value(), expected),
            "{machine}: a total is the cards' total: {} against {expected:?}",
            sensors[0].value()
        );
    }

    check_gone(machine, &sample, readings, absent, (hinted, &hint));

    for (want, expected) in by_key {
        let sensors: Vec<_> = readings.of(want).collect();
        assert_eq!(sensors.len(), 1);
        assert_eq!(
            sensors[0].state(),
            State::Present,
            "{machine}: {expected} by its key"
        );
        assert_eq!(
            sensors[0].seen().map(|seen| seen.name.as_str()),
            Some(expected),
            "{machine}"
        );
    }
    readings.of(each_gpu).len()
}

/// Checks the sensors of `want`, which takes each device of `class` that
/// `filter` admits: each present, seen by its name and with its key, or
/// one sensor that is unlisted when the class could not be listed.
fn check_each(
    machine: &str,
    sample: &Sample<'_>,
    frame: &Frame,
    want: WantId,
    (class, filter): (Class, Filter),
) {
    let readings = &frame.custom;
    if let Some(present) = devices(sample, class) {
        let expected: Vec<String> = present
            .iter()
            .filter(|(device, _)| filter.admits(device.kind))
            .map(|(_, name)| (*name).to_owned())
            .collect();
        assert_eq!(
            seen_names(frame, want),
            expected,
            "{machine}: {class:?} {filter:?}"
        );
        assert!(
            readings
                .of(want)
                .all(|sensor| sensor.state() == State::Present)
        );
        let keys: Vec<_> = readings
            .of(want)
            .map(|sensor| sensor.key().cloned())
            .collect();
        assert_eq!(
            keys,
            keys_of(sample, class, filter),
            "{machine}: {class:?} {filter:?}: each its device's key, none for a keyless one"
        );
    } else {
        let states: Vec<State<'_>> = readings.of(want).map(Sensor::state).collect();
        assert_eq!(
            states,
            [State::Unlisted],
            "{machine}: {class:?} could not be listed"
        );
    }
}

/// Checks that `absent`, a disk's name no device has, and `hinted`, an
/// interface's, with how the layout last saw it, are not present when
/// their class was listed, and unlisted when it was not.
fn check_gone(
    machine: &str,
    sample: &Sample<'_>,
    readings: &Readings,
    absent: WantId,
    (hinted, hint): (WantId, &SeenAs),
) {
    let gone: Vec<_> = readings.of(absent).collect();
    assert_eq!(gone.len(), 1);
    let expected = if sample.disks.is_ok() {
        State::NotPresent {
            last_seen: None,
            collision: None,
        }
    } else {
        State::Unlisted
    };
    assert_eq!(gone[0].state(), expected, "{machine}");
    assert!(gone[0].value().is_nan());
    let gone: Vec<_> = readings.of(hinted).collect();
    let expected = if sample.interfaces.is_ok() {
        State::NotPresent {
            last_seen: Some(hint),
            collision: None,
        }
    } else {
        State::Unlisted
    };
    assert_eq!(
        gone[0].state(),
        expected,
        "{machine}: the layout's last seen"
    );
}

/// A copy of the fixture `name` to change files in, links kept as links.
pub(super) fn copy_fixture(name: &str) -> (tempfile::TempDir, Source) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                std::os::unix::fs::symlink(std::fs::read_link(entry.path()).unwrap(), target)
                    .unwrap();
            } else if kind.is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures")
            .join(name),
        dir.path(),
    );
    let source = Source::at(dir.path());
    (dir, source)
}

/// Gives the desktop fixture's first disk, `nvme0n1`, under `root`, the
/// `wwid` a real one reports. The fixture was captured without it, so its
/// whole disks have nothing of their own and no key.
pub(super) fn give_wwid(root: &Path) {
    std::fs::write(
        root.join("sys/class/block/nvme0n1/wwid"),
        "eui.0025385b71b0a1c2\n",
    )
    .unwrap();
}

/// Adds `reads` reads of `sectors` sectors to the disk `disk` in the
/// `/proc/diskstats` under `root`.
fn read_more(root: &Path, disk: &str, reads: u64, sectors: u64) {
    let path = root.join("proc/diskstats");
    let stats = std::fs::read_to_string(&path).unwrap();
    let mut out = String::new();
    for line in stats.lines() {
        let mut fields: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        if fields.get(2).map(String::as_str) == Some(disk) {
            fields[3] = (fields[3].parse::<u64>().unwrap() + reads).to_string();
            fields[5] = (fields[5].parse::<u64>().unwrap() + sectors).to_string();
        }
        out.push_str(&fields.join(" "));
        out.push('\n');
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn a_disk_by_its_key_reads_its_own_rates() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    give_wwid(dir.path());
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    let mut frame = Frame::default();
    let (key, disk_name) = {
        let first = collectors.take(start, false);
        frame.fill(&first);
        let disks = first.disks.unwrap();
        let disk = disks
            .items()
            .iter()
            .find(|disk| Present::disk(disk).kind == Kind::WholeDisk)
            .expect("a whole disk");
        let key = Present::disk(disk).key().expect("a whole disk has a key");
        (key, disk.stat.name.clone())
    };
    // 1,000 reads of 2,048 sectors in the second: 1 MiB a second.
    read_more(dir.path(), &disk_name, 1_000, 2_048);
    let mut wanted = Wanted::new();
    let mut want = |quantity| {
        let named = SensorName::new(Device::One(key.clone()), quantity).unwrap();
        wanted.push(Want::name(named, Keep::Latest))
    };
    let read = want(Quantity::DiskReadRate);
    let reads = want(Quantity::DiskReads);
    let busy = want(Quantity::DiskBusy);
    frame.custom.want(&wanted, 1);
    frame.fill(&collectors.take(start + Duration::from_secs(1), false));
    let value = |id| frame.custom.of(id).next().unwrap().value();
    assert!(same(value(read), Some(1_048_576.0)), "read {}", value(read));
    assert!(same(value(reads), Some(1_000.0)), "reads {}", value(reads));
    assert!(
        same(value(busy), Some(0.0)),
        "busy in percent, and it was not"
    );
    let sensor = frame.custom.of(read).next().unwrap();
    assert_eq!(
        sensor.seen().map(|seen| seen.name.as_str()),
        Some(disk_name.as_str())
    );
    assert_eq!(sensor.key(), Some(&key));
}
