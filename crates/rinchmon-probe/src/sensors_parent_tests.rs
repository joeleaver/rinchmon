//! Which device each hwmon chip is on: its parent's bus, and what the bus
//! says the device is.

use std::io::ErrorKind;

use super::super::*;
use super::hwmon_tree;
use crate::test_support::desktop;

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
