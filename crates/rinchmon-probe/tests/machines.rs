//! Every reader, through the sampler's collectors and the process reader,
//! on every whole fixture machine: each has what its README says, and what
//! it lacks is unavailable or absent, never a panic or a made-up zero.

mod support;

use std::time::{Duration, Instant};

use rinchmon_probe::Unavailable;
use rinchmon_probe::apps::{App, AppTracker, CgroupReads};
use rinchmon_probe::disk::DiskKind;
use rinchmon_probe::mounts::MountDevice;
use rinchmon_probe::net::NetKind;
use rinchmon_probe::process::{ProcessReader, Reads};
use rinchmon_probe::sampler::{Collectors, Sample};
use support::{MACHINES, machine};

/// What a machine has, as its fixture's README describes it.
struct Expected {
    name: &'static str,
    threads: u32,
    host: &'static str,
    /// The disks backed by hardware.
    disks: &'static [&'static str],
    /// The physical interfaces.
    interfaces: &'static [&'static str],
    /// The mount points listed, in order.
    mounts: &'static [&'static str],
    swaps: usize,
    gpus: usize,
    /// The hwmon chips, by driver name.
    chips: &'static [&'static str],
    /// The thermal zones' types, and whether each is a hwmon chip too.
    zones: &'static [(&'static str, bool)],
    /// Whether the kernel has pressure stall information.
    pressure: bool,
    /// Whether the kernel has scheduler statistics.
    schedstat: bool,
    /// The apps its processes make, by name; empty for a machine without
    /// processes.
    apps: &'static [&'static str],
}

const EXPECTED: [Expected; 4] = [
    Expected {
        name: "desktop-32-threads",
        threads: 32,
        host: "desktop",
        disks: &["nvme0n1", "nvme1n1"],
        interfaces: &["eno1", "wlp10s0"],
        mounts: &[],
        swaps: 2,
        gpus: 2,
        chips: &[
            "nvme", "nvme", "k10temp", "spd5118", "spd5118", "asus", "amdgpu", "amdgpu",
        ],
        zones: &[],
        pressure: true,
        schedstat: true,
        apps: &[],
    },
    Expected {
        name: "vm-2-threads",
        threads: 2,
        host: "vm",
        disks: &["vda"],
        interfaces: &["enp1s0"],
        mounts: &["/"],
        swaps: 0,
        gpus: 0,
        chips: &[],
        zones: &[],
        pressure: true,
        schedstat: true,
        apps: &[],
    },
    Expected {
        name: "arm-board-openrc",
        threads: 4,
        host: "board",
        disks: &["mmcblk0"],
        interfaces: &["eth0", "wlan0"],
        mounts: &["/", "/boot"],
        swaps: 0,
        gpus: 0,
        chips: &["soc_thermal"],
        zones: &[
            ("cpu-thermal", false),
            ("gpu-thermal", false),
            ("soc-thermal", true),
        ],
        pressure: false,
        schedstat: false,
        apps: &["init", "Kernel", "sshd", "crond"],
    },
    Expected {
        name: "server-lvm-raid-luks",
        threads: 8,
        host: "server",
        disks: &["sda", "sdb"],
        interfaces: &["eno1", "eno2"],
        mounts: &["/", "/boot", "/home"],
        swaps: 1,
        gpus: 0,
        chips: &["acpitz", "coretemp"],
        zones: &[("acpitz", true), ("x86_pkg_temp", false)],
        pressure: true,
        schedstat: true,
        apps: &["init", "Kernel", "ssh", "postgresql", "session-3"],
    },
];

#[test]
fn every_machine_has_an_expectation() {
    let named: Vec<_> = EXPECTED.iter().map(|expected| expected.name).collect();
    assert_eq!(named, MACHINES);
}

/// The third of three samples a second apart, with everything read.
fn third_sample(collectors: &mut Collectors) -> Sample<'_> {
    let at = Instant::now();
    collectors.take(at, true);
    collectors.take(at + Duration::from_secs(1), true);
    collectors.take(at + Duration::from_secs(2), true)
}

#[test]
fn every_collector_reads_every_machine() {
    for expected in &EXPECTED {
        let name = expected.name;
        let mut collectors = Collectors::new(&machine(name));
        let sample = third_sample(&mut collectors);

        let cpu = sample.cpu.unwrap_or_else(|why| panic!("{name}: {why}"));
        assert_eq!(cpu.cores.len(), expected.threads as usize, "{name}");
        assert!(cpu.usage.is_some(), "{name}");
        assert_eq!(sample.online_cpus, Ok(expected.threads), "{name}");
        assert!(sample.memory.is_ok(), "{name}");
        assert!(sample.paging.is_ok(), "{name}");
        assert!(sample.load.is_ok(), "{name}");
        assert!(sample.uptime.is_ok(), "{name}");
        assert_eq!(sample.hostname, Ok(Some(expected.host)), "{name}");
        assert_eq!(sample.pressure.cpu.is_ok(), expected.pressure, "{name}");
        assert_eq!(sample.pressure.io.is_ok(), expected.pressure, "{name}");
        if expected.schedstat {
            assert!(matches!(sample.waiting, Ok(Some(_))), "{name}");
        } else {
            assert_eq!(sample.waiting, Err(Unavailable::NotProvided), "{name}");
        }
        assert_eq!(sample.swaps.map(<[_]>::len), Ok(expected.swaps), "{name}");

        let disks = sample.disks.unwrap_or_else(|why| panic!("{name}: {why}"));
        let hardware: Vec<_> = disks
            .iter()
            .filter(|(disk, _)| disk.kind == Ok(DiskKind::Disk))
            .map(|(disk, _)| disk.stat.name.as_str())
            .collect();
        assert_eq!(hardware, expected.disks, "{name}");
        assert!(
            disks.iter().all(|(disk, rates)| disk.kind.is_ok()
                && disk.size_bytes.is_ok()
                && rates.is_some()),
            "{name}"
        );

        let interfaces = sample
            .interfaces
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        let physical: Vec<_> = interfaces
            .iter()
            .filter(|(interface, _)| interface.kind == Ok(NetKind::Physical))
            .map(|(interface, _)| interface.stat.name.as_str())
            .collect();
        assert_eq!(physical, expected.interfaces, "{name}");
        assert!(
            interfaces
                .iter()
                .all(|(interface, _)| interface.state.is_ok() && interface.ifindex.is_ok()),
            "{name}"
        );

        if !expected.mounts.is_empty() {
            let mounts = sample.mounts.unwrap_or_else(|why| panic!("{name}: {why}"));
            let points: Vec<_> = mounts.iter().map(|m| m.mount_point.as_str()).collect();
            assert_eq!(points, expected.mounts, "{name}");
            assert!(mounts.iter().all(|m| m.usage.is_ok()), "{name}");
        }

        assert_eq!(sample.gpus.map(<[_]>::len), Ok(expected.gpus), "{name}");
        let chips = sample
            .sensors
            .expect("read")
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        let drivers: Vec<_> = chips
            .iter()
            .map(|chip| chip.name().and_then(Result::ok).unwrap_or_default())
            .collect();
        assert_eq!(drivers, expected.chips, "{name}");
        let zones = sample
            .thermal_zones
            .expect("read")
            .unwrap_or_else(|why| panic!("{name}: {why}"));
        let kinds: Vec<_> = zones
            .iter()
            .map(|zone| (zone.kind().unwrap_or_default(), zone.in_hwmon()))
            .collect();
        assert_eq!(kinds, expected.zones, "{name}");
        // A zone a hwmon chip reads is left to the chip.
        assert!(
            zones.iter().all(|zone| if zone.in_hwmon() {
                zone.sensor().value().is_none()
            } else {
                matches!(zone.sensor().value(), Some(Ok(celsius)) if celsius > 0.0)
            }),
            "{name}"
        );
    }
}

#[test]
fn every_process_reader_reads_every_machine_with_processes() {
    for expected in EXPECTED.iter().filter(|expected| !expected.apps.is_empty()) {
        let name = expected.name;
        let source = machine(name);
        let mut reader = ProcessReader::new(&source);
        let mut tracker = AppTracker::new(&source, 4).with_desktop_dirs(Vec::new());
        let reads = Reads {
            refresh: true,
            ..Reads::default()
        };
        let at = Instant::now();
        for second in 0..3 {
            let at = at + Duration::from_secs(second);
            let processes = reader
                .sample(at, &reads)
                .unwrap_or_else(|why| panic!("{name}: {why}"));
            tracker.update(processes, at, CgroupReads::All);
        }
        let apps: Vec<_> = tracker.apps().iter().map(App::name).collect();
        assert_eq!(apps, expected.apps, "{name}");
    }
}

#[test]
fn the_server_s_filesystems_are_on_its_stack_of_devices() {
    // Root and home are logical volumes on a LUKS volume on a RAID 1
    // array; /boot is a second array. Each is listed by its own device,
    // and only the SATA disks are hardware.
    let mut collectors = Collectors::new(&machine("server-lvm-raid-luks"));
    let sample = third_sample(&mut collectors);
    let mounts = sample.mounts.expect("listed");
    let devices: Vec<_> = mounts.iter().map(|mount| mount.device.clone()).collect();
    let block = |major, minor| MountDevice::Block { major, minor };
    assert_eq!(devices, [block(253, 1), block(9, 1), block(253, 3)]);
    let disks = sample.disks.expect("listed");
    let virtual_devices: Vec<_> = disks
        .iter()
        .filter(|(disk, _)| disk.kind == Ok(DiskKind::Virtual))
        .map(|(disk, _)| disk.stat.name.as_str())
        .collect();
    assert_eq!(
        virtual_devices,
        ["md0", "md1", "dm-0", "dm-1", "dm-2", "dm-3"]
    );
    let models: Vec<_> = disks
        .iter()
        .filter_map(|(disk, _)| disk.model.clone())
        .collect();
    assert_eq!(
        models,
        [Ok("HDD 2TB SATA".to_owned()), Ok("HDD 2TB SATA".to_owned())]
    );
}

#[test]
fn the_board_s_cpu_temperature_is_its_thermal_zone_s() {
    let mut collectors = Collectors::new(&machine("arm-board-openrc"));
    let sample = third_sample(&mut collectors);
    let zones = sample.thermal_zones.expect("read").expect("listed");
    let cpu = &zones[0];
    assert_eq!(cpu.kind(), Ok("cpu-thermal"));
    assert_eq!(cpu.sensor().value(), Some(Ok(51.54)));
    assert_eq!(cpu.sensor().limit_value(), Some(Ok(90.0)));
}
