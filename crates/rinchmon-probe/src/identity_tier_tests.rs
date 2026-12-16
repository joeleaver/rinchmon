//! Which key tells each device apart when present devices share some.

use std::fmt::Write as _;

use super::*;
use crate::disk::DiskReader;
use crate::net::NetReader;
use crate::test_support::copy_fixture;

fn disks(source: &crate::Source) -> Vec<(String, Identity)> {
    DiskReader::new(source)
        .sample()
        .unwrap()
        .iter()
        .map(|disk| (disk.stat.name.clone(), disk.identity.clone()))
        .collect()
}

fn interfaces(source: &crate::Source) -> Vec<(String, Identity)> {
    NetReader::new(source)
        .sample()
        .unwrap()
        .iter()
        .map(|interface| (interface.stat.name.clone(), interface.identity.clone()))
        .collect()
}

fn tier(identities: &[(String, Identity)], name: &str) -> Tier {
    identities.iter().find(|(n, _)| n == name).unwrap().1.tier()
}

/// Adds the interface `name` to the copied fixture at `root`, linked to
/// the device `device` with the address `address`, assigned as `assign`.
fn add_interface(root: &Path, name: &str, device: &str, address: &str, assign: u8) {
    let dir = root.join("sys/class/net").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(format!("../../../devices/{device}"), dir.join("device")).unwrap();
    for (file, value) in [
        ("type", "1"),
        ("addr_assign_type", &assign.to_string()),
        ("address", address),
        ("ifindex", "9"),
        ("operstate", "up"),
    ] {
        std::fs::write(dir.join(file), format!("{value}\n")).unwrap();
    }
    let dev = root.join("proc/net/dev");
    let mut text = std::fs::read_to_string(&dev).unwrap();
    text.push_str(name);
    text.push_str(": 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n");
    std::fs::write(dev, text).unwrap();
}

/// Adds the disk `name`, numbered `minor`, to the copied fixture at
/// `root`, linked to the SCSI device `device` under `sys/devices`, which
/// is made with the `wwid` `wwid` when it is not there.
fn add_scsi_disk(root: &Path, name: &str, minor: u32, device: &str, wwid: &str) {
    let lun = root.join("sys/devices").join(device);
    std::fs::create_dir_all(&lun).unwrap();
    std::fs::write(lun.join("wwid"), format!("{wwid}\n")).unwrap();
    let block = root.join("sys/class/block").join(name);
    std::fs::create_dir_all(&block).unwrap();
    std::os::unix::fs::symlink(format!("../../../devices/{device}"), block.join("device")).unwrap();
    std::fs::write(block.join("size"), "2048\n").unwrap();
    let stats = root.join("proc/diskstats");
    let mut text = std::fs::read_to_string(&stats).unwrap();
    writeln!(
        text,
        "    8      {minor} {name} 1 0 2 0 1 0 2 0 0 0 0 0 0 0 0 0 0"
    )
    .unwrap();
    std::fs::write(stats, text).unwrap();
}

/// The fixture's USB stick, on port 3 of the hub on port 2.
const STICK: &str = "pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/1-2.3:1.0/host6/target6:0:0/6:0:0:0";

#[test]
fn a_monitor_interface_on_the_same_phy_leaves_both_told_apart_by_name() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // `iw dev wlp2s0 interface add mon0 type monitor`: the new interface
    // has wlp2s0's `device` and its address.
    add_interface(
        dir.path(),
        "mon0",
        "pci0000:00/0000:00:1c.0/0000:02:00.0",
        "3a:1f:c0:de:00:01",
        3,
    );
    let mut reader = NetReader::new(&source);
    let tier = |reader: &mut NetReader, name: &str| {
        let interfaces = reader.sample().unwrap();
        let found = interfaces.iter().find(|i| i.stat.name == name);
        found.map(|interface| interface.identity.tier())
    };
    assert_eq!(tier(&mut reader, "wlp2s0"), Some(Tier::Name));
    assert_eq!(tier(&mut reader, "mon0"), Some(Tier::Name));
    // The rest are untouched.
    assert_eq!(tier(&mut reader, "eno1"), Some(Tier::Carried));
    // With mon0 gone, wlp2s0's place names it alone again.
    let dev = dir.path().join("proc/net/dev");
    let text = std::fs::read_to_string(&dev).unwrap();
    let text: String = text
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("mon0:"))
        .collect();
    std::fs::write(dev, text).unwrap();
    assert_eq!(tier(&mut reader, "wlp2s0"), Some(Tier::Place));
    assert_eq!(tier(&mut reader, "mon0"), None);
}

#[test]
fn a_permanent_address_on_two_interfaces_leaves_each_its_place() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // A driver giving its ports one address: the same permanent address
    // at another place.
    add_interface(
        dir.path(),
        "eno2",
        "pci0000:00/0000:00:1f.7",
        "a0:36:9f:12:34:56",
        0,
    );
    std::fs::create_dir_all(dir.path().join("sys/devices/pci0000:00/0000:00:1f.7")).unwrap();
    let interfaces = interfaces(&source);
    let eno1 = &interfaces.iter().find(|(n, _)| n == "eno1").unwrap().1;
    assert_eq!(
        eno1.shared,
        Shared {
            carried: true,
            place: false
        }
    );
    assert_eq!(tier(&interfaces, "eno1"), Tier::Place);
    assert_eq!(tier(&interfaces, "eno2"), Tier::Place);
    assert_eq!(tier(&interfaces, "wlp2s0"), Tier::Place);
}

#[test]
fn two_luns_of_a_card_reader_sharing_a_wwid_are_told_apart_by_place() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // The stick becomes a two-slot reader: LUN 1 beside LUN 0, both
    // reporting the reader's one identification page.
    let wwid = "t10.Generic STORAGE DEVICE 0815";
    std::fs::write(
        dir.path().join("sys/devices").join(STICK).join("wwid"),
        format!("{wwid}\n"),
    )
    .unwrap();
    let lun1 = STICK.replace("6:0:0:0", "6:0:0:1");
    add_scsi_disk(dir.path(), "sdd", 48, &lun1, wwid);
    let disks = disks(&source);
    assert_eq!(tier(&disks, "sdb"), Tier::Place);
    assert_eq!(tier(&disks, "sdd"), Tier::Place);
    assert_eq!(tier(&disks, "sda"), Tier::Carried);
}

#[test]
fn identical_usb_sticks_in_two_ports_are_told_apart_by_place() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // Two sticks of one make whose identification page holds the same
    // vendor, model and serial, on ports 3 and 4 of the hub.
    let wwid = "t10.SanDisk Cruzer Blade 4C530001";
    std::fs::write(
        dir.path().join("sys/devices").join(STICK).join("wwid"),
        format!("{wwid}\n"),
    )
    .unwrap();
    let other = STICK
        .replace("1-2.3", "1-2.4")
        .replace("host6/target6:0:0/6:", "host7/target7:0:0/7:");
    add_scsi_disk(dir.path(), "sdd", 48, &other, wwid);
    let disks = disks(&source);
    let place = |name: &str| {
        let identity = &disks.iter().find(|(n, _)| n == name).unwrap().1;
        identity.unique_place().map(str::to_owned)
    };
    assert_eq!(tier(&disks, "sdb"), Tier::Place);
    assert_eq!(tier(&disks, "sdd"), Tier::Place);
    assert_eq!(
        place("sdb").as_deref(),
        Some("pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0")
    );
    assert_eq!(
        place("sdd").as_deref(),
        Some("pci-0000:00:14.0/usbv2-2.4:1.0/scsi-0:0:0")
    );
}

#[test]
fn three_disks_sharing_an_id_fall_each_to_its_strongest_unique_key() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // A reader whose two slots report its one page, and a second block
    // device on the second slot's own SCSI device: sdb's place is its
    // own, sdd and sde share theirs.
    let wwid = "t10.Generic STORAGE DEVICE 0815";
    std::fs::write(
        dir.path().join("sys/devices").join(STICK).join("wwid"),
        format!("{wwid}\n"),
    )
    .unwrap();
    let lun1 = STICK.replace("6:0:0:0", "6:0:0:1");
    add_scsi_disk(dir.path(), "sdd", 48, &lun1, wwid);
    add_scsi_disk(dir.path(), "sde", 64, &lun1, wwid);
    let disks = disks(&source);
    assert_eq!(tier(&disks, "sdb"), Tier::Place);
    assert_eq!(tier(&disks, "sdd"), Tier::Name);
    assert_eq!(tier(&disks, "sde"), Tier::Name);
    // The others are untouched.
    assert_eq!(tier(&disks, "sda"), Tier::Carried);
    assert_eq!(tier(&disks, "vdb"), Tier::Place);
}
