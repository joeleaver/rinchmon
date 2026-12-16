//! Partitions' keys, keyless devices, devices sharing an id, and a MAC's
//! case.

use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use super::*;
use crate::disk::{Disk, DiskKind, DiskReader};
use crate::test_support::{scratch, write};

fn text(s: &str) -> String {
    s.to_owned()
}

/// Two `NVMe` drives, `first` and `second` as the kernel names them, each
/// with partitions 1 and 2: `first` is the drive with the wwid `eui.a`.
/// `loop0` and its partition, and `sda`, a drive made from hardware with
/// neither an id nor a place, and its partition, are there too.
fn drives(first: &str, second: &str) -> (tempfile::TempDir, DiskReader) {
    let (root, source) = scratch();
    let mut stats = String::new();
    let mut minor = 0;
    let mut line = |name: &str| {
        writeln!(stats, " 259 {minor} {name} 1 2 3 4 5 6 7 8 9 10 11").unwrap();
        minor += 1;
    };
    for (drive, wwid) in [(first, "eui.a"), (second, "eui.b")] {
        line(drive);
        write(
            &root,
            &format!("sys/class/block/{drive}/wwid"),
            &format!("{wwid}\n"),
        );
        write(
            &root,
            &format!("sys/class/block/{drive}/device/model"),
            "NVMe\n",
        );
        for number in [1, 2] {
            let part = format!("{drive}p{number}");
            line(&part);
            write(
                &root,
                &format!("sys/class/block/{part}/partition"),
                &format!("{number}\n"),
            );
            std::fs::create_dir_all(root.path().join(format!("sys/class/block/{drive}/{part}")))
                .unwrap();
        }
    }
    for (disk, part, device) in [("loop0", "loop0p1", false), ("sda", "sda1", true)] {
        line(disk);
        line(part);
        write(&root, &format!("sys/class/block/{disk}/size"), "8\n");
        if device {
            // On a bus no place is built for (Xen's block devices).
            std::fs::create_dir_all(root.path().join("sys/devices/vbd-51712")).unwrap();
            std::os::unix::fs::symlink(
                "../../../devices/vbd-51712",
                root.path().join(format!("sys/class/block/{disk}/device")),
            )
            .unwrap();
        }
        write(&root, &format!("sys/class/block/{part}/partition"), "1\n");
        std::fs::create_dir_all(root.path().join(format!("sys/class/block/{disk}/{part}")))
            .unwrap();
    }
    write(&root, "proc/diskstats", &stats);
    (root, DiskReader::new(&source))
}

fn find<'a>(disks: &'a [Disk], name: &str) -> &'a Disk {
    disks.iter().find(|disk| disk.stat.name == name).unwrap()
}

fn key(disks: &[Disk], name: &str) -> Option<DeviceKey> {
    Present::disk(find(disks, name)).key()
}

#[test]
fn a_partition_is_named_by_its_disks_key_and_its_number() {
    let (_root, mut reader) = drives("nvme0n1", "nvme1n1");
    let disks = reader.sample().unwrap();
    let wwid = DeviceKey::Wwid(text("eui.a"));
    assert_eq!(
        key(disks, "nvme0n1p2"),
        Some(DeviceKey::Partition {
            disk: Box::new(wwid),
            number: 2,
        })
    );
    // A software disk's partition goes by the disk's name.
    assert_eq!(
        key(disks, "loop0p1"),
        Some(DeviceKey::Partition {
            disk: Box::new(DeviceKey::Name(text("loop0"))),
            number: 1,
        })
    );
    // A hardware disk with only its name: that name follows the order
    // disks are found in, so nothing names it or its partition.
    assert_eq!(key(disks, "sda"), None);
    assert_eq!(key(disks, "sda1"), None);
    for saved in ["name=sda", "name=sda,part=1"] {
        let saved = DeviceKey::parse(saved).unwrap();
        assert_eq!(saved.find(disks.iter().map(Present::disk)), None);
    }
}

#[test]
fn partitions_stay_with_their_drive_when_the_controllers_swap() {
    let (_root, mut reader) = drives("nvme0n1", "nvme1n1");
    let saved = key(reader.sample().unwrap(), "nvme0n1p1").unwrap();
    // The next boot finds the drives the other way round: the one with
    // `eui.a` is nvme1n1 now.
    let (_root, mut reader) = drives("nvme1n1", "nvme0n1");
    let disks = reader.sample().unwrap();
    let found = saved.find(disks.iter().map(Present::disk)).unwrap();
    assert_eq!(disks[found].stat.name, "nvme1n1p1");
}

#[test]
fn a_partition_never_matches_its_disk_or_another_disks_partition() {
    let (_root, mut reader) = drives("nvme0n1", "nvme1n1");
    let disks = reader.sample().unwrap();
    let partition = key(disks, "nvme0n1p1").unwrap();
    let disk = key(disks, "nvme0n1").unwrap();
    let present = |name| Present::disk(find(disks, name));
    assert!(partition.matches(&present("nvme0n1p1")));
    assert!(!partition.matches(&present("nvme0n1")), "its disk");
    assert!(
        !partition.matches(&present("nvme1n1p1")),
        "the other drive's"
    );
    assert!(!partition.matches(&present("nvme0n1p2")), "another number");
    assert!(!disk.matches(&present("nvme0n1p1")), "the disk's key");
    assert_eq!(disk.find(disks.iter().map(Present::disk)), Some(0));
}

#[test]
fn partition_keys_read_back_and_only_as_written() {
    for key in [
        "wwid=eui.0025385b71b0a1c2,part=1",
        "serial=0x1a2b,model=SC32G,part=12",
        "serial=50%2Coff,part=3",
        "dev=pci-0000:00:17.0/ata-2/scsi-0:0:0,part=2",
        "name=loop0,part=1",
    ] {
        let parsed = DeviceKey::parse(key).unwrap();
        assert!(matches!(parsed, DeviceKey::Partition { .. }), "{key}");
        assert_eq!(parsed.to_string(), key);
    }
    for bad in [
        "wwid=eui.1,part=0",
        "wwid=eui.1,part=01",
        "wwid=eui.1,part=+1",
        "wwid=eui.1,part=",
        "wwid=eui.1,part=1,part=2",
        "part=1",
        "wwid=eui.1,part=x",
    ] {
        assert_eq!(DeviceKey::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_device_whose_id_could_not_be_read_has_no_key() {
    let (root, mut reader) = drives("nvme0n1", "nvme1n1");
    std::fs::remove_file(root.path().join("sys/class/block/nvme0n1/wwid")).unwrap();
    std::fs::create_dir(root.path().join("sys/class/block/nvme0n1/wwid")).unwrap();
    let disks = reader.sample().unwrap();
    assert!(matches!(
        find(disks, "nvme0n1").identity.carried,
        Some(Err(_))
    ));
    assert_eq!(key(disks, "nvme0n1"), None);
    // Nor do its partitions, and nothing saved finds them.
    assert_eq!(key(disks, "nvme0n1p1"), None);
    let by_name = DeviceKey::Name(text("nvme0n1"));
    assert!(!by_name.matches(&Present::disk(find(disks, "nvme0n1"))));
}

#[test]
fn a_partition_whose_number_cannot_be_read_has_no_key() {
    let (root, mut reader) = drives("nvme0n1", "nvme1n1");
    std::fs::write(
        root.path().join("sys/class/block/nvme0n1p1/partition"),
        "one\n",
    )
    .unwrap();
    assert_eq!(key(reader.sample().unwrap(), "nvme0n1p1"), None);
}

/// Two identical sticks, `sdb` and `sdc`, reporting one serial and model,
/// in USB 2 ports 1 and 2 of one xHCI controller when `linked`, or with
/// a `device` the kernel never makes (a plain directory) otherwise.
fn two_sticks(linked: bool) -> (tempfile::TempDir, DiskReader) {
    let (root, source) = scratch();
    let usb = "sys/devices/pci0000:00/0000:00:14.0/usb1";
    write(&root, &format!("{usb}/speed"), "480\n");
    let mut stats = String::new();
    for (port, stick) in [(1, "sdb"), (2, "sdc")] {
        writeln!(stats, " 8 {} {stick} 1 2 3 4 5 6 7 8 9 10 11", port * 16).unwrap();
        write(
            &root,
            &format!("sys/class/block/{stick}/serial"),
            "0000001\n",
        );
        let host = port - 1;
        let device =
            format!("{usb}/1-{port}/1-{port}:1.0/host{host}/target{host}:0:0/{host}:0:0:0");
        if linked {
            write(&root, &format!("{device}/model"), "Flash\n");
            std::os::unix::fs::symlink(
                format!("../../../../{device}"),
                root.path().join(format!("sys/class/block/{stick}/device")),
            )
            .unwrap();
        } else {
            write(
                &root,
                &format!("sys/class/block/{stick}/device/model"),
                "Flash\n",
            );
        }
    }
    write(&root, "proc/diskstats", &stats);
    let reader = DiskReader::new(&source);
    (root, reader)
}

#[test]
fn two_sticks_with_one_serial_are_saved_by_place_and_a_saved_serial_finds_neither() {
    let (_root, mut reader) = two_sticks(true);
    let disks = reader.sample().unwrap();
    assert!(disks.iter().all(|disk| disk.identity.shared.carried));
    assert_eq!(
        key(disks, "sdb"),
        Some(DeviceKey::Dev(text(
            "pci-0000:00:14.0/usbv2-1:1.0/scsi-0:0:0"
        )))
    );
    assert_eq!(
        key(disks, "sdc"),
        Some(DeviceKey::Dev(text(
            "pci-0000:00:14.0/usbv2-2:1.0/scsi-0:0:0"
        )))
    );
    let saved = DeviceKey::Serial {
        serial: text("0000001"),
        model: Some(text("Flash")),
    };
    assert_eq!(saved.find(disks.iter().map(Present::disk)), None);
    let at_port_2 = key(disks, "sdc").unwrap();
    assert_eq!(at_port_2.find(disks.iter().map(Present::disk)), Some(1));
}

#[test]
fn two_sticks_with_one_serial_and_no_readable_place_have_no_key() {
    // Each falls to its place, which cannot be read: a name would not be
    // the key it is saved by once the place can be.
    let (_root, mut reader) = two_sticks(false);
    let disks = reader.sample().unwrap();
    assert!(
        disks
            .iter()
            .all(|disk| matches!(disk.identity.place, Some(Err(_))))
    );
    assert_eq!(key(disks, "sdb"), None);
    assert_eq!(key(disks, "sdc"), None);
}

#[test]
fn a_key_that_two_devices_match_finds_neither() {
    let serial = crate::identity::Carried::Serial {
        serial: text("1"),
        model: None,
    };
    let stick = |name| Present {
        carried: Some(&serial),
        place: None,
        shared_carried: None,
        shared_place: None,
        pci_slot: None,
        name,
        partition: None,
        keyless: false,
        kind: Kind::WholeDisk,
    };
    let key = DeviceKey::Serial {
        serial: text("1"),
        model: None,
    };
    assert_eq!(key.find([stick("sdb")]), Some(0));
    assert_eq!(key.find([stick("sdb"), stick("sdc")]), None);
}

#[test]
fn a_mac_is_kept_in_lowercase_so_equal_keys_hash_alike() {
    let hash = |key: &DeviceKey| {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    };
    let upper = DeviceKey::Mac(MacAddress::new("A0:36:9F:12:34:56"));
    let lower = DeviceKey::parse("mac=a0:36:9f:12:34:56").unwrap();
    assert_eq!(upper, lower);
    assert_eq!(hash(&upper), hash(&lower));
    assert_eq!(DeviceKey::parse("mac=A0:36:9F:12:34:56"), Some(lower));
    assert_eq!(upper.to_string(), "mac=a0:36:9f:12:34:56");
}

#[test]
fn an_emmcs_boot_areas_are_whole_disks_as_the_disks_card_shows_them() {
    let (_root, mut reader) = drives("nvme0n1", "nvme1n1");
    let disks = reader.sample().unwrap();
    assert_eq!(Present::disk(find(disks, "nvme0n1")).kind, Kind::WholeDisk);
    let source = crate::test_support::fixture("doc-device-ids");
    let mut reader = DiskReader::new(&source);
    let disks = reader.sample().unwrap();
    for name in ["mmcblk1", "mmcblk1boot0", "mmcblk1boot1"] {
        assert_eq!(
            Present::disk(find(disks, name)).kind,
            Kind::WholeDisk,
            "{name}"
        );
        assert_eq!(find(disks, name).kind, Ok(DiskKind::Disk), "{name}");
    }
    assert_eq!(
        Present::disk(find(disks, "nvme0n1p1")).kind,
        Kind::OtherDisk
    );
}

#[test]
fn a_key_two_devices_share_says_which_share_it() {
    let serial = crate::identity::Carried::Serial {
        serial: text("1"),
        model: None,
    };
    let place = "pci-0000:00:14.0/usb-0:1:1.0/scsi-0:0:0:0";
    let shared = |name, partition| Present {
        carried: None,
        place: None,
        shared_carried: Some(&serial),
        shared_place: Some(place),
        pci_slot: None,
        name,
        partition,
        keyless: false,
        kind: Kind::WholeDisk,
    };
    let sticks = [shared("sdb", None), shared("sdc", None)];
    let by_serial = DeviceKey::Serial {
        serial: text("1"),
        model: None,
    };
    let by_place = DeviceKey::Dev(text(place));
    for key in [&by_serial, &by_place] {
        assert_eq!(key.find(sticks), None, "{key}: finds neither");
        assert!(
            sticks.iter().all(|stick| key.shares(stick)),
            "{key}: both share it"
        );
    }
    let other = DeviceKey::Serial {
        serial: text("2"),
        model: None,
    };
    assert!(!other.shares(&sticks[0]), "another serial is not shared");
    assert!(
        !DeviceKey::Name(text("sdb")).shares(&sticks[0]),
        "a name never is"
    );

    let part = DeviceKey::Partition {
        disk: Box::new(by_serial.clone()),
        number: 1,
    };
    assert!(
        part.shares(&shared("sdb", Some(1))),
        "a partition's disk shares it"
    );
    assert!(
        !part.shares(&shared("sdb", Some(2))),
        "of its own number only"
    );
    assert!(!part.shares(&sticks[0]), "never the disk itself");
    assert!(
        !by_serial.shares(&shared("sdb", Some(1))),
        "nor a disk's key a partition"
    );

    let alone = Present {
        shared_carried: None,
        shared_place: None,
        carried: Some(&serial),
        place: Some(place),
        ..sticks[0]
    };
    assert!(
        !by_serial.shares(&alone) && !by_place.shares(&alone),
        "alone, it shares nothing"
    );
}
