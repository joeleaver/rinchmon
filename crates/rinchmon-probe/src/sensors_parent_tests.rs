//! Which device each hwmon chip is on: its parent's bus, and what the bus
//! says the device is.

use std::io::ErrorKind;

use super::super::*;
use super::hwmon_tree;
use crate::test_support::{desktop, intel_desktop};

#[test]
fn each_chip_says_what_device_it_is_on() {
    let mut reader = SensorsReader::new(&desktop());
    let parents: Vec<_> = reader
        .sample()
        .unwrap()
        .iter()
        .map(|chip| chip.parent().clone())
        .collect();
    let pci = |class| ChipParent::Pci { class: Some(class) };
    let other = |name: &str| ChipParent::Other(name.to_owned());
    assert_eq!(
        parents,
        [
            ChipParent::Nvme,
            ChipParent::Nvme,
            pci(0x06_00_00),
            other("i2c"),
            other("i2c"),
            other("platform"),
            pci(0x03_00_00),
            pci(0x03_00_00),
        ]
    );
}

/// Links `hwmon0`'s device into `subsystem`, under `root`.
fn link_subsystem(root: &tempfile::TempDir, subsystem: &str) {
    std::os::unix::fs::symlink(
        format!("../../../../../{subsystem}"),
        root.path().join("sys/class/hwmon/hwmon0/device/subsystem"),
    )
    .unwrap();
}

#[test]
fn a_scsi_chip_says_its_device_type() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/type", "0\n"),
    ]);
    link_subsystem(&root, "bus/scsi");
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].parent(), &ChipParent::Scsi { kind: Some(0) });
}

#[test]
fn an_unreadable_class_or_type_is_left_out_and_the_bus_kept() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/class", "display\n"),
    ]);
    link_subsystem(&root, "bus/pci");
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].parent(), &ChipParent::Pci { class: None });
}

#[test]
fn a_chip_on_no_device_says_so() {
    let (_root, mut reader) = hwmon_tree(&[("hwmon0/temp1_input", "30000\n")]);
    assert_eq!(reader.sample().unwrap()[0].parent(), &ChipParent::None);
}

#[test]
fn a_device_without_a_subsystem_is_unavailable() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/power/runtime_status", "active\n"),
    ]);
    assert_eq!(
        reader.sample().unwrap()[0].parent(),
        &ChipParent::Unavailable(Unavailable::Unreadable(ErrorKind::NotFound))
    );
}

/// Each chip's disks, by chip id.
fn disks(chips: &[HwmonChip]) -> Vec<(&str, Vec<&str>)> {
    chips
        .iter()
        .map(|chip| {
            let disks = chip.disks().unwrap().iter().map(String::as_str).collect();
            (chip.id(), disks)
        })
        .collect()
}

#[test]
fn a_drive_names_its_disks() {
    let mut reader = SensorsReader::new(&desktop());
    let chips = reader.sample().unwrap();
    // The NVMe controllers' namespaces, but not their character devices
    // (`ng0n1`); no other chip is on a drive.
    assert_eq!(
        disks(chips),
        [
            ("hwmon0", vec!["nvme0n1"]),
            ("hwmon1", vec!["nvme1n1"]),
            ("hwmon2", vec![]),
            ("hwmon3", vec![]),
            ("hwmon4", vec![]),
            ("hwmon5", vec![]),
            ("hwmon6", vec![]),
            ("hwmon7", vec![]),
        ]
    );

    // A SATA disk's `drivetemp`, through its SCSI device's `block`.
    let mut reader = SensorsReader::new(&intel_desktop());
    let chips = reader.sample().unwrap();
    let drive = chips.iter().find(|chip| chip.id() == "hwmon3").unwrap();
    assert_eq!(drive.parent(), &ChipParent::Scsi { kind: Some(0) });
    assert_eq!(drive.disks(), Ok(&["sda".to_owned()][..]));
}

#[test]
fn a_multipath_drive_names_its_disks_not_their_paths() {
    // Namespaces shared across controllers: the controller holds only the
    // hidden per-path disk; the disk itself is in the subsystem, which
    // lists the controller.
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        (
            "hwmon0/device/uevent",
            "MAJOR=239\nMINOR=0\nDEVNAME=nvme0\n",
        ),
        ("hwmon0/device/nvme0c0n1/queue/rotational", "0\n"),
        ("hwmon0/device/nvme0c0n1/hidden", "1\n"),
        ("hwmon0/device/ng0n1/dev", "238:0\n"),
    ]);
    link_subsystem(&root, "class/nvme");
    for (path, contents) in [
        ("nvme-subsys1/nvme1/dev", "239:1\n"),
        ("nvme-subsys1/nvme1n1/queue/rotational", "0\n"),
        ("nvme-subsys0/nvme0/dev", "239:0\n"),
        ("nvme-subsys0/nvme0n1/queue/rotational", "0\n"),
        ("nvme-subsys0/nvme0n1/hidden", "0\n"),
        ("nvme-subsys0/nvme0n2/queue/rotational", "0\n"),
    ] {
        crate::test_support::write(&root, &format!("sys/class/nvme-subsystem/{path}"), contents);
    }
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].parent(), &ChipParent::Nvme);
    assert_eq!(
        chips[0].disks(),
        Ok(&["nvme0n1".to_owned(), "nvme0n2".to_owned()][..])
    );
}

#[test]
fn a_controller_with_only_hidden_disks_and_no_subsystem_lists_none() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/uevent", "DEVNAME=nvme0\n"),
        ("hwmon0/device/nvme0c0n1/queue/rotational", "0\n"),
        ("hwmon0/device/nvme0c0n1/hidden", "1\n"),
    ]);
    link_subsystem(&root, "class/nvme");
    assert_eq!(reader.sample().unwrap()[0].disks(), Ok(&[][..]));
}

#[test]
fn only_a_scsi_disk_holds_disks() {
    // A SCSI device of another type (5, a CD-ROM drive) is not a drive,
    // even with a block device under it.
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/type", "5\n"),
        ("hwmon0/device/block/sr0/queue/rotational", "1\n"),
    ]);
    link_subsystem(&root, "bus/scsi");
    assert_eq!(reader.sample().unwrap()[0].disks(), Ok(&[][..]));
}

#[test]
fn a_drive_whose_disks_cannot_be_listed_is_unavailable() {
    // `block` is a file, so the disk's directory cannot be listed.
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "30000\n"),
        ("hwmon0/device/type", "0\n"),
        ("hwmon0/device/block", "\n"),
    ]);
    link_subsystem(&root, "bus/scsi");
    assert_eq!(
        reader.sample().unwrap()[0].disks(),
        Err(Unavailable::Unreadable(ErrorKind::NotADirectory))
    );
}
