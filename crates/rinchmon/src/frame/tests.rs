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
