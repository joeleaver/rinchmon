//! Devices with no key: a sort or PCI slot that could not be read, and a
//! disk or GPU backed by hardware that nothing of its own tells apart.

use std::fmt::Write as _;
use std::time::Instant;

use super::*;
use crate::disk::{Disk, DiskKind, DiskReader};
use crate::gpu::GpuReader;
use crate::net::NetReader;
use crate::test_support::{copy_fixture, scratch, write};

fn text(s: &str) -> String {
    s.to_owned()
}

fn find<'a>(disks: &'a [Disk], name: &str) -> &'a Disk {
    disks.iter().find(|disk| disk.stat.name == name).unwrap()
}

fn key(disks: &[Disk], name: &str) -> Option<DeviceKey> {
    Present::disk(find(disks, name)).key()
}

/// Lists `names` in `/proc/diskstats`, each a `/sys/class/block` entry.
fn diskstats(root: &tempfile::TempDir, names: &[&str]) {
    let mut stats = String::new();
    for (minor, name) in names.iter().enumerate() {
        writeln!(stats, " 8 {minor} {name} 1 2 3 4 5 6 7 8 9 10 11").unwrap();
        std::fs::create_dir_all(root.path().join(format!("sys/class/block/{name}"))).unwrap();
    }
    write(root, "proc/diskstats", &stats);
}

#[test]
fn a_disk_whose_sort_cannot_be_read_has_no_key_never_its_name() {
    let (root, source) = scratch();
    diskstats(&root, &["sda", "sda1", "zram0"]);
    let block = root.path().join("sys/class/block");
    // `partition` loops (`ELOOP`), so whether it is there is not known.
    std::os::unix::fs::symlink("partition", block.join("sda1/partition")).unwrap();
    // `hidden` cannot be read (a directory: `EISDIR`).
    std::fs::create_dir(block.join("sda/hidden")).unwrap();
    let mut reader = DiskReader::new(&source);
    let disks = reader.sample().unwrap();
    for name in ["sda", "sda1"] {
        assert!(find(disks, name).kind.is_err(), "{name}");
        assert_eq!(Present::disk(find(disks, name)).kind, Kind::Unknown);
        assert_eq!(key(disks, name), None, "{name}");
        let saved = DeviceKey::Name(text(name));
        assert_eq!(saved.find(disks.iter().map(Present::disk)), None, "{name}");
    }
    // A disk no device backs is still saved by its name.
    assert_eq!(key(disks, "zram0"), Some(DeviceKey::Name(text("zram0"))));
}

#[test]
fn a_disk_whose_device_link_dangles_has_no_key() {
    let (root, source) = scratch();
    diskstats(&root, &["sdz"]);
    std::fs::create_dir_all(root.path().join("sys/devices")).unwrap();
    std::os::unix::fs::symlink(
        "../../../devices/pci0000:00/0000:00:17.0/gone",
        root.path().join("sys/class/block/sdz/device"),
    )
    .unwrap();
    let mut reader = DiskReader::new(&source);
    let disks = reader.sample().unwrap();
    // The link is there, so a device backs it, but where is not known.
    assert_eq!(find(disks, "sdz").kind, Ok(DiskKind::Disk));
    assert!(matches!(find(disks, "sdz").identity.place, Some(Err(_))));
    assert_eq!(key(disks, "sdz"), None);
}

#[test]
fn hardware_disks_at_one_place_with_no_id_have_no_key() {
    // Two disks behind one SCSI device, neither carrying an id: they
    // share the place, and a name would follow the order they are found.
    let (root, source) = scratch();
    diskstats(&root, &["sda", "sdb", "loop0"]);
    let device = "pci0000:00/0000:00:17.0/ata2/host1/target1:0:0/1:0:0:0";
    write(
        &root,
        "sys/devices/pci0000:00/0000:00:17.0/ata2/ata_port/ata2/port_no",
        "2\n",
    );
    std::fs::create_dir_all(root.path().join("sys/devices").join(device)).unwrap();
    for disk in ["sda", "sdb"] {
        std::os::unix::fs::symlink(
            format!("../../../devices/{device}"),
            root.path().join(format!("sys/class/block/{disk}/device")),
        )
        .unwrap();
    }
    let mut reader = DiskReader::new(&source);
    let disks = reader.sample().unwrap();
    for disk in ["sda", "sdb"] {
        let identity = &find(disks, disk).identity;
        assert!(matches!(identity.place, Some(Ok(_))), "{disk}");
        assert!(identity.shared.place, "{disk}");
        assert_eq!(key(disks, disk), None, "{disk}");
    }
    assert_eq!(key(disks, "loop0"), Some(DeviceKey::Name(text("loop0"))));
}

#[test]
fn an_interface_whose_sort_cannot_be_read_has_no_key_never_its_name() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let kind = dir.path().join("sys/class/net/eno1/type");
    std::fs::remove_file(&kind).unwrap();
    std::fs::create_dir(&kind).unwrap();
    let mut reader = NetReader::new(&source);
    let interfaces = reader.sample().unwrap();
    let eno1 = interfaces.iter().find(|i| i.stat.name == "eno1").unwrap();
    assert!(eno1.kind.is_err());
    let present = Present::interface(eno1);
    assert_eq!(present.kind, Kind::Unknown);
    assert_eq!(present.key(), None);
    assert!(!DeviceKey::Name(text("eno1")).matches(&present));
    // Others are as they were.
    let wg0 = interfaces.iter().find(|i| i.stat.name == "wg0").unwrap();
    assert_eq!(
        Present::interface(wg0).key(),
        Some(DeviceKey::Name(text("wg0")))
    );
}

/// `uevent` without its `PCI_SLOT_NAME` line, as a GPU on another bus
/// writes it.
fn without_slot(uevent: &std::path::Path) {
    let without: String = std::fs::read_to_string(uevent)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("PCI_SLOT_NAME="))
        .flat_map(|line| [line, "\n"])
        .collect();
    std::fs::write(uevent, without).unwrap();
}

#[test]
fn a_gpu_whose_slot_cannot_be_read_or_a_device_off_pci_backs_has_no_key() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let drm = dir.path().join("sys/class/drm");
    // card0's `device/uevent` cannot be read (a directory: `EISDIR`).
    let unread = drm.join("card0/device/uevent");
    std::fs::remove_file(&unread).unwrap();
    std::fs::create_dir(&unread).unwrap();
    // card1's says no PCI slot, as a GPU on another bus's does (a
    // Raspberry Pi's v3d and vc4, whose card numbers can swap).
    without_slot(&drm.join("card1/device/uevent"));
    let mut reader = GpuReader::new(&source);
    let gpus = reader.sample(Instant::now()).unwrap();
    let card = |name| gpus.iter().find(|gpu| gpu.card() == name).unwrap();
    assert!(card("card0").pci_slot().is_err());
    let card0 = Present::gpu(card("card0"));
    assert_eq!(card0.key(), None);
    assert!(!DeviceKey::Name(text("card0")).matches(&card0));
    assert_eq!(card("card1").pci_slot(), Ok(None));
    assert_eq!(card("card1").has_device(), Ok(true));
    let card1 = Present::gpu(card("card1"));
    assert_eq!(card1.key(), None);
    assert!(!DeviceKey::Name(text("card1")).matches(&card1));
}

#[test]
fn a_gpu_no_device_backs_is_saved_by_its_cards_name_and_one_whose_link_dangles_by_none() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    let drm = dir.path().join("sys/class/drm");
    // card0's `device` link is there but leads nowhere: a device backs
    // it, but which is not known.
    std::fs::remove_dir_all(drm.join("card0/device")).unwrap();
    std::os::unix::fs::symlink("../../../devices/gone", drm.join("card0/device")).unwrap();
    // card1 has no `device` link, as a card vkms makes in software.
    std::fs::remove_dir_all(drm.join("card1/device")).unwrap();
    let mut reader = GpuReader::new(&source);
    let gpus = reader.sample(Instant::now()).unwrap();
    let card = |name| gpus.iter().find(|gpu| gpu.card() == name).unwrap();
    assert_eq!(card("card0").has_device(), Ok(true));
    assert_eq!(Present::gpu(card("card0")).key(), None);
    assert_eq!(card("card1").has_device(), Ok(false));
    let card1 = Present::gpu(card("card1"));
    assert_eq!(card1.key(), Some(DeviceKey::Name(text("card1"))));
    assert_eq!(
        DeviceKey::Name(text("card1")).find(gpus.iter().map(Present::gpu)),
        Some(gpus.iter().position(|gpu| gpu.card() == "card1").unwrap())
    );
}
