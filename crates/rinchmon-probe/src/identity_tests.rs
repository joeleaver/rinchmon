use std::io::ErrorKind;

use super::*;
use crate::disk::DiskReader;
use crate::net::NetReader;
use crate::test_support::{copy_fixture, desktop, fixture};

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

fn of<'a>(identities: &'a [(String, Identity)], name: &str) -> &'a Identity {
    &identities.iter().find(|(n, _)| n == name).unwrap().1
}

#[test]
fn a_disk_is_known_by_its_wwid_from_the_namespace_or_its_scsi_device() {
    let disks = disks(&fixture("doc-device-ids"));
    assert_eq!(
        of(&disks, "nvme0n1"),
        &Identity {
            carried: Some(Ok(Carried::Wwid("eui.0025385b71b0a1c2".to_owned()))),
            place: Some(Ok("pci-0000:3d:00.0/nsid-1".to_owned())),
            shared: false,
        }
    );
    assert_eq!(
        of(&disks, "sda"),
        &Identity {
            carried: Some(Ok(Carried::Wwid("naa.5002538f4123abcd".to_owned()))),
            place: Some(Ok("pci-0000:00:17.0/ata-1/scsi-0:0:0".to_owned())),
            shared: false,
        }
    );
}

#[test]
fn a_disk_with_no_wwid_is_known_by_its_serial_and_model() {
    let disks = disks(&fixture("doc-device-ids"));
    let sd = of(&disks, "mmcblk0");
    assert_eq!(
        sd.carried,
        Some(Ok(Carried::Serial {
            model: Some("SC32G".to_owned()),
            serial: "0x1a2b3c4d".to_owned(),
        }))
    );
    assert_eq!(sd.place, Some(Ok("platform-fe320000.mmc".to_owned())));
    let virtio = of(&disks, "vda");
    assert_eq!(
        virtio.carried,
        Some(Ok(Carried::Serial {
            model: None,
            serial: "build-cache".to_owned(),
        }))
    );
}

#[test]
fn an_emmcs_boot_areas_do_not_carry_its_cards_serial() {
    let disks = disks(&fixture("doc-device-ids"));
    let card = Carried::Serial {
        model: Some("8GTF4R".to_owned()),
        serial: "0x7e3c1f02".to_owned(),
    };
    assert_eq!(of(&disks, "mmcblk1").carried, Some(Ok(card)));
    for area in ["boot0", "boot1"] {
        let disk = of(&disks, &format!("mmcblk1{area}"));
        assert_eq!(disk.carried, None, "{area}");
        assert_eq!(
            disk.place,
            Some(Ok(format!("platform-fe330000.mmc/area-{area}")))
        );
    }
}

#[test]
fn a_disk_that_carries_no_id_is_known_by_its_place_alone() {
    let disks = disks(&fixture("doc-device-ids"));
    assert_eq!(
        of(&disks, "sdb"),
        &Identity {
            carried: None,
            place: Some(Ok("pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0".to_owned())),
            shared: false,
        }
    );
    assert_eq!(
        of(&disks, "vdb").place,
        Some(Ok("pci-0000:00:05.0".to_owned()))
    );
    assert_eq!(of(&disks, "vdb").carried, None);
}

#[test]
fn partitions_and_devices_made_in_software_have_no_identity() {
    let disks = disks(&fixture("doc-device-ids"));
    assert_eq!(of(&disks, "nvme0n1p1"), &Identity::default());
    assert_eq!(of(&disks, "loop0"), &Identity::default());
    let server = self::disks(&fixture("server-lvm-raid-luks"));
    for name in ["dm-0", "md0", "sda1"] {
        assert_eq!(of(&server, name), &Identity::default(), "{name}");
    }
}

#[test]
fn a_device_entry_that_is_not_a_link_into_the_tree_says_so() {
    // The captured fixtures copied each `device` link as a directory,
    // which the kernel never makes.
    let disks = disks(&desktop());
    assert_eq!(
        of(&disks, "nvme1n1").place,
        Some(Err(Unavailable::OutsideDeviceTree))
    );
}

#[test]
fn an_interface_is_known_by_its_address_only_when_the_hardware_gave_it() {
    let interfaces = interfaces(&fixture("doc-device-ids"));
    assert_eq!(
        of(&interfaces, "eno1"),
        &Identity {
            carried: Some(Ok(Carried::Mac("a0:36:9f:12:34:56".to_owned()))),
            place: Some(Ok("pci-0000:00:1f.6".to_owned())),
            shared: false,
        }
    );
    // Set by user space, and made up by the driver: neither is the device's.
    assert_eq!(
        of(&interfaces, "wlp2s0"),
        &Identity {
            carried: None,
            place: Some(Ok("pci-0000:02:00.0".to_owned())),
            shared: false,
        }
    );
    assert_eq!(of(&interfaces, "enp0s20f0u1").carried, None);
}

#[test]
fn virtual_interfaces_and_loopback_have_no_identity() {
    let interfaces = interfaces(&fixture("doc-device-ids"));
    assert_eq!(of(&interfaces, "wg0"), &Identity::default());
    assert_eq!(of(&interfaces, "lo"), &Identity::default());
}

#[test]
fn an_address_of_zeros_or_of_unknown_assignment_is_none() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let eno1 = dir.path().join("sys/class/net/eno1");
    std::fs::write(eno1.join("address"), "00:00:00:00:00:00\n").unwrap();
    assert_eq!(of(&interfaces(&source), "eno1").carried, None);
    std::fs::write(eno1.join("address"), "a0:36:9f:12:34:56\n").unwrap();
    std::fs::remove_file(eno1.join("addr_assign_type")).unwrap();
    assert_eq!(of(&interfaces(&source), "eno1").carried, None);
}

#[test]
fn an_assignment_that_cannot_be_read_says_why() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let eno1 = dir.path().join("sys/class/net/eno1");
    std::fs::write(eno1.join("addr_assign_type"), "permanent\n").unwrap();
    assert_eq!(
        of(&interfaces(&source), "eno1").carried,
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
    std::fs::remove_file(eno1.join("addr_assign_type")).unwrap();
    std::fs::create_dir(eno1.join("addr_assign_type")).unwrap();
    assert_eq!(
        of(&interfaces(&source), "eno1").carried,
        Some(Err(Unavailable::Unreadable(ErrorKind::IsADirectory)))
    );
}

#[test]
fn a_link_that_leads_nowhere_is_no_device() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let link = dir.path().join("sys/class/block/vdb/device");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("../../../devices/gone", &link).unwrap();
    // A dangling link is a device that went away while it was read.
    assert_eq!(of(&disks(&source), "vdb").place, None);
}

#[test]
fn a_scsi_wwid_that_fails_with_enxio_is_none_and_other_failures_say_why() {
    let enxio = std::io::Error::from_raw_os_error(rustix::io::Errno::NXIO.raw_os_error());
    assert_eq!(scsi_wwid(Err(enxio)), None);
    let missing = std::io::Error::from(ErrorKind::NotFound);
    assert_eq!(scsi_wwid(Err(missing)), None);
    let denied = std::io::Error::from(ErrorKind::PermissionDenied);
    assert_eq!(
        scsi_wwid(Err(denied)),
        Some(Err(Unavailable::Unreadable(ErrorKind::PermissionDenied)))
    );
    assert_eq!(
        scsi_wwid(Ok("naa.5000c500a1b2c3d4\n".into())),
        Some(Ok("naa.5000c500a1b2c3d4".into()))
    );
    assert_eq!(scsi_wwid(Ok("\n".into())), None);
}

#[test]
fn a_new_diskseq_under_the_same_name_is_a_new_drive_described_again() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let vda = dir.path().join("sys/class/block/vda");
    std::fs::write(vda.join("diskseq"), "7\n").unwrap();
    let mut reader = DiskReader::new(&source);
    let serial = |reader: &mut DiskReader| {
        let disk = reader
            .sample()
            .unwrap()
            .iter()
            .find(|disk| disk.stat.name == "vda");
        disk.unwrap().identity.carried.clone()
    };
    let first = serial(&mut reader);
    // The same drive: what was found when it appeared is kept.
    std::fs::write(vda.join("serial"), "another\n").unwrap();
    assert_eq!(serial(&mut reader), first);
    // Another drive in its place.
    std::fs::write(vda.join("diskseq"), "8\n").unwrap();
    assert_eq!(
        serial(&mut reader),
        Some(Ok(Carried::Serial {
            model: None,
            serial: "another".to_owned(),
        }))
    );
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
    let shared = |reader: &mut NetReader, name: &str| {
        let interfaces = reader.sample().unwrap();
        let found = interfaces.iter().find(|i| i.stat.name == name);
        found.map(|interface| interface.identity.shared)
    };
    assert_eq!(shared(&mut reader, "wlp2s0"), Some(true));
    assert_eq!(shared(&mut reader, "mon0"), Some(true));
    // The rest are untouched.
    assert_eq!(shared(&mut reader, "eno1"), Some(false));
    // With mon0 gone, wlp2s0's place names it alone again.
    let dev = dir.path().join("proc/net/dev");
    let text = std::fs::read_to_string(&dev).unwrap();
    let text: String = text
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("mon0:"))
        .collect();
    std::fs::write(dev, text).unwrap();
    assert_eq!(shared(&mut reader, "wlp2s0"), Some(false));
    assert_eq!(shared(&mut reader, "mon0"), None);
}

#[test]
fn a_permanent_address_on_two_interfaces_names_neither() {
    let (dir, source) = copy_fixture("doc-device-ids");
    // An IPoIB child, or a driver giving its ports one address: the same
    // permanent address at another place.
    add_interface(
        dir.path(),
        "eno2",
        "pci0000:00/0000:00:1f.7",
        "a0:36:9f:12:34:56",
        0,
    );
    std::fs::create_dir_all(dir.path().join("sys/devices/pci0000:00/0000:00:1f.7")).unwrap();
    let interfaces = interfaces(&source);
    assert!(of(&interfaces, "eno1").shared);
    assert!(of(&interfaces, "eno2").shared);
    assert!(!of(&interfaces, "wlp2s0").shared);
}

#[test]
fn two_luns_of_a_card_reader_sharing_a_wwid_are_told_apart_by_name() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let root = dir.path();
    let target = "sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/1-2.3:1.0/host6/target6:0:0";
    // The stick becomes a two-slot reader: LUN 1 beside LUN 0, both
    // reporting the reader's one identification page.
    let lun1 = root.join(target).join("6:0:0:1");
    std::fs::create_dir_all(&lun1).unwrap();
    let wwid = "t10.Generic STORAGE DEVICE 0815\n";
    std::fs::write(root.join(target).join("6:0:0:0/wwid"), wwid).unwrap();
    std::fs::write(lun1.join("wwid"), wwid).unwrap();
    let sdd = root.join("sys/class/block/sdd");
    std::fs::create_dir_all(&sdd).unwrap();
    std::os::unix::fs::symlink(
        "../../../devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/1-2.3:1.0/host6/target6:0:0/6:0:0:1",
        sdd.join("device"),
    )
    .unwrap();
    std::fs::write(sdd.join("size"), "2048\n").unwrap();
    let stats = root.join("proc/diskstats");
    let mut text = std::fs::read_to_string(&stats).unwrap();
    text.push_str("    8      48 sdd 1 0 2 0 1 0 2 0 0 0 0 0 0 0 0 0 0\n");
    std::fs::write(stats, text).unwrap();
    let disks = disks(&source);
    // Their places differ, but the wwid each carries names both.
    assert_ne!(of(&disks, "sdb").place, of(&disks, "sdd").place);
    assert!(of(&disks, "sdb").shared);
    assert!(of(&disks, "sdd").shared);
    assert!(!of(&disks, "sda").shared);
}
