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
        }
    );
    assert_eq!(
        of(&disks, "sda"),
        &Identity {
            carried: Some(Ok(Carried::Wwid("naa.5002538f4123abcd".to_owned()))),
            place: Some(Ok("pci-0000:00:17.0/ata-1/scsi-0:0:0".to_owned())),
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
            place: Some(Ok("pci-0000:00:14.0/usb-1-2.3:1.0/scsi-0:0:0".to_owned())),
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
        }
    );
    // Set by user space, and made up by the driver: neither is the device's.
    assert_eq!(
        of(&interfaces, "wlp2s0"),
        &Identity {
            carried: None,
            place: Some(Ok("pci-0000:02:00.0".to_owned())),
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
