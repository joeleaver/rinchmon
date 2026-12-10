use std::path::Path;
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::sampler::Collectors;

use super::Frame;

/// The desktop the probe's fixtures were captured on.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// Writes `contents` to `relative` under `root`, making its directories.
fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("a file has a directory")).expect("mkdir");
    std::fs::write(path, contents).expect("write");
}

/// Two samples of `source`, a second apart, the second filled into a frame
/// that already holds the first.
fn frames(source: &Source) -> (Frame, Frame) {
    let mut collectors = Collectors::new(source);
    let start = Instant::now();
    let first = Frame::of(&collectors.take(start, true));
    let mut second = first.clone();
    second.fill(&collectors.take(start + Duration::from_secs(1), true));
    (first, second)
}

#[test]
fn the_desktop_fills_every_part() {
    let (_, frame) = frames(&Source::at(DESKTOP));
    let cpu = frame.cpu.expect("cpu");
    assert_eq!(cpu.cores, 32);
    assert!(cpu.busy.is_some(), "a second sample has a rate");
    let memory = frame.memory.expect("memory");
    assert!(memory.total > memory.available && memory.available > memory.free);
    assert!(memory.cache > 0);
    let names: Vec<&str> = frame
        .interfaces
        .list
        .iter()
        .map(|item| item.head.key.as_str())
        .collect();
    assert_eq!(
        names,
        ["eno1", "wlp10s0"],
        "the physical interfaces, no bridge, veth or loopback"
    );
    assert!(
        frame.swaps.list.iter().any(|swap| swap.values.zram),
        "zram0 is a zram swap"
    );
    assert!(frame.pressure.iter().all(Result::is_ok));
    assert!(frame.chips_read);
}

#[test]
fn the_sensor_chips_leave_out_the_gpus_own() {
    let (_, frame) = frames(&Source::at(DESKTOP));
    assert_ne!(frame.chips.list.len(), 0);
    for chip in &frame.chips.list {
        assert_ne!(
            chip.head.label, "amdgpu",
            "a GPU's temperatures are on its GPU"
        );
        assert!(
            !chip.values.temperatures.is_empty(),
            "{} has temperatures",
            chip.head.key
        );
    }
}

#[test]
fn a_steady_fill_changes_no_list() {
    let source = Source::at(DESKTOP);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    let mut frame = Frame::of(&collectors.take(start, true));
    frame.fill(&collectors.take(start + Duration::from_secs(1), true));
    let generations = |frame: &Frame| {
        [
            frame.swaps.generation,
            frame.disks.generation,
            frame.interfaces.generation,
            frame.gpus.generation,
            frame.chips.generation,
        ]
    };
    let before = generations(&frame);
    frame.fill(&collectors.take(start + Duration::from_secs(2), true));
    assert_eq!(generations(&frame), before);
}

#[test]
fn a_copy_is_equal_to_its_source() {
    let (first, second) = frames(&Source::at(DESKTOP));
    let mut copy = first.clone();
    assert_eq!(copy, first);
    copy.clone_from(&second);
    assert_eq!(copy, second);
}

#[test]
fn a_disk_and_an_interface_of_unknown_type_are_shown_with_why() {
    let root = tempfile::tempdir().expect("tempdir");
    let root = root.path();
    write(
        root,
        "proc/diskstats",
        "259 0 nvme0n1 1 2 3 4 5 6 7 8 9 10 11\n259 1 nvme1n1 1 2 3 4 5 6 7 8 9 10 11\n",
    );
    // nvme0n1 is a disk; nvme1n1's entry is not a directory, so what it is
    // cannot be read.
    write(root, "sys/class/block/nvme0n1/device/model", "Fast drive\n");
    write(root, "sys/class/block/nvme1n1", "not a directory\n");
    write(
        root,
        "proc/net/dev",
        "Inter-|   Receive\n face |bytes\n  eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n  eth1: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n",
    );
    write(root, "sys/class/net/eth0/type", "1\n");
    write(root, "sys/class/net/eth0/device/vendor", "0x8086\n");
    write(root, "sys/class/net/eth1/type", "not a number\n");

    let (_, frame) = frames(&Source::at(root));
    let disks: Vec<(&str, bool)> = frame
        .disks
        .list
        .iter()
        .map(|disk| (disk.head.key.as_str(), disk.head.unknown.is_some()))
        .collect();
    assert_eq!(disks, [("nvme0n1", false), ("nvme1n1", true)]);
    assert_eq!(frame.disks.list[0].head.label, "Fast drive");
    let interfaces: Vec<(&str, bool)> = frame
        .interfaces
        .list
        .iter()
        .map(|interface| {
            (
                interface.head.key.as_str(),
                interface.head.unknown.is_some(),
            )
        })
        .collect();
    assert_eq!(interfaces, [("eth0", false), ("eth1", true)]);
}

/// Copies the tree at `from` to `to`, keeping symbolic links as links.
fn copy_tree(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).expect("read_dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("file type");
        if kind.is_dir() {
            std::fs::create_dir_all(&target).expect("mkdir");
            copy_tree(&entry.path(), &target);
        } else if kind.is_symlink() {
            let link = std::fs::read_link(entry.path()).expect("read_link");
            std::os::unix::fs::symlink(link, target).expect("symlink");
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

#[test]
fn what_stops_being_readable_is_not_shown_as_current() {
    let root = tempfile::tempdir().expect("tempdir");
    let root = root.path();
    copy_tree(Path::new(DESKTOP), root);
    let mut collectors = Collectors::new(&Source::at(root));
    let start = Instant::now();
    let mut frame = Frame::of(&collectors.take(start, true));
    frame.fill(&collectors.take(start + Duration::from_secs(1), true));
    assert!(frame.disk_rates().is_some() && frame.net_rates().is_some());
    assert!(frame.hottest()[super::Device::Gpu.index()].is_some());
    let disks = frame.disks.generation;

    // The disk and network lists, and every GPU's sensors, stop reading.
    std::fs::remove_file(root.join("proc/diskstats")).expect("rm");
    std::fs::remove_file(root.join("proc/net/dev")).expect("rm");
    for card in ["card0", "card1"] {
        let hwmon = root.join("sys/class/drm").join(card).join("device/hwmon");
        std::fs::remove_dir_all(&hwmon).expect("rm");
        std::fs::write(&hwmon, "not a directory\n").expect("write");
    }
    // The same chips, as the hwmon class lists them.
    for chip in ["hwmon6", "hwmon7"] {
        std::fs::remove_dir_all(root.join("sys/class/hwmon").join(chip)).expect("rm");
    }
    frame.fill(&collectors.take(start + Duration::from_secs(2), true));
    // The probe lists a card's sensors when it finds the card: new
    // collectors find the cards again, as a rescan would.
    let mut rescanned = Collectors::new(&Source::at(root));
    frame.fill(&rescanned.take(start + Duration::from_secs(3), true));

    assert!(frame.disks.why.is_some() && frame.interfaces.why.is_some());
    assert!(
        !frame.disks.list.is_empty(),
        "the disks stay, to show the gap"
    );
    assert_ne!(frame.disks.generation, disks);
    assert!(
        frame
            .disks
            .list
            .iter()
            .all(|disk| disk.values.rates.is_none())
    );
    assert_eq!(frame.disk_rates(), None);
    assert_eq!(frame.busiest_disk(), None);
    assert_eq!(frame.net_rates(), None);
    assert!(
        frame
            .gpus
            .list
            .iter()
            .all(|gpu| { gpu.values.sensors_why.is_some() && gpu.values.temperatures.is_empty() })
    );
    assert_eq!(frame.hottest()[super::Device::Gpu.index()], None);
}

#[path = "facts_tests.rs"]
mod facts;

/// A machine built from documents, among the probe's fixtures.
fn doc_machine(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures")
            .join(name),
    )
}

#[test]
fn an_intel_gpus_busy_share_is_marked_as_its_clients_and_its_clock_is_kept() {
    let (_, frame) = frames(&doc_machine("doc-intel-laptop"));
    let gpus: Vec<_> = frame.gpus.list.iter().map(|gpu| &gpu.values).collect();
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].busy, Ok(0.0));
    assert!(gpus[0].busy_of_clients);
    assert_eq!(gpus[0].clock, Ok(650e6));
    assert!(gpus[1].asleep);
    assert!(!gpus[1].busy_of_clients);
    assert_eq!(gpus[1].clock, Err(None), "nouveau reports no clock");
}

#[test]
fn a_gpu_without_its_library_says_why_for_each_value() {
    let (_, frame) = frames(&doc_machine("doc-nvidia-desktop"));
    let gpu = &frame.gpus.list[0].values;
    let why = gpu
        .busy
        .expect_err("no NVML in a fixture")
        .expect("a reason");
    assert_eq!(
        why.to_string(),
        "needs the NVIDIA NVML (libnvidia-ml.so.1) library"
    );
    assert_eq!(gpu.clock, Err(Some(why)));
    assert_eq!(gpu.power, Err(Some(why)));
    assert!(!gpu.busy_of_clients);
}
