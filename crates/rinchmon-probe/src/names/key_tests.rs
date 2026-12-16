use std::time::Instant;

use super::*;
use crate::disk::{Disk, DiskReader};
use crate::gpu::GpuReader;
use crate::identity::Carried;
use crate::net::{Interface, NetReader};
use crate::test_support::{copy_fixture, fixture, vm};

fn disk_keys(source: &crate::Source) -> Vec<(String, DeviceKey)> {
    DiskReader::new(source)
        .sample()
        .unwrap()
        .iter()
        .map(|disk: &Disk| (disk.stat.name.clone(), Present::disk(disk).key()))
        .collect()
}

fn interface_keys(source: &crate::Source) -> Vec<(String, DeviceKey)> {
    NetReader::new(source)
        .sample()
        .unwrap()
        .iter()
        .map(|i: &Interface| (i.stat.name.clone(), Present::interface(i).key()))
        .collect()
}

fn key_of<'a>(keys: &'a [(String, DeviceKey)], name: &str) -> &'a DeviceKey {
    &keys.iter().find(|(n, _)| n == name).unwrap().1
}

fn text(s: &str) -> String {
    s.to_owned()
}

#[test]
fn each_disk_is_saved_by_the_strongest_id_it_has() {
    let keys = disk_keys(&fixture("doc-device-ids"));
    assert_eq!(
        key_of(&keys, "nvme0n1"),
        &DeviceKey::Wwid(text("eui.0025385b71b0a1c2"))
    );
    assert_eq!(
        key_of(&keys, "sda"),
        &DeviceKey::Wwid(text("naa.5002538f4123abcd"))
    );
    assert_eq!(
        key_of(&keys, "mmcblk0"),
        &DeviceKey::Serial {
            serial: text("0x1a2b3c4d"),
            model: Some(text("SC32G")),
        }
    );
    assert_eq!(
        key_of(&keys, "sdb"),
        &DeviceKey::Dev(text(
            "pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0"
        ))
    );
    assert_eq!(
        key_of(&keys, "vdb"),
        &DeviceKey::Dev(text("pci0000:00/0000:00:05.0/virtio2"))
    );
    assert_eq!(key_of(&keys, "loop0"), &DeviceKey::Name(text("loop0")));
    assert_eq!(
        key_of(&keys, "nvme0n1p1"),
        &DeviceKey::Name(text("nvme0n1p1"))
    );
}

#[test]
fn each_interface_is_saved_by_the_strongest_id_it_has() {
    let keys = interface_keys(&fixture("doc-device-ids"));
    assert_eq!(
        key_of(&keys, "eno1"),
        &DeviceKey::Mac(text("a0:36:9f:12:34:56"))
    );
    assert_eq!(
        key_of(&keys, "wlp2s0"),
        &DeviceKey::Dev(text("pci0000:00/0000:00:1c.0/0000:02:00.0"))
    );
    assert_eq!(key_of(&keys, "wg0"), &DeviceKey::Name(text("wg0")));
    // A VM's virtio NIC, captured without a link into the device tree.
    let vm = interface_keys(&vm());
    assert_eq!(key_of(&vm, "ens3"), &DeviceKey::Name(text("ens3")));
}

#[test]
fn each_gpu_is_saved_by_its_pci_slot() {
    for (machine, slots) in [
        ("doc-intel-laptop", &["0000:00:02.0", "0000:01:00.0"][..]),
        ("doc-nvidia-desktop", &["0000:01:00.0"][..]),
    ] {
        let mut reader = GpuReader::new(&fixture(machine));
        let keys: Vec<DeviceKey> = reader
            .sample(Instant::now())
            .unwrap()
            .iter()
            .map(|gpu| Present::gpu(gpu).key())
            .collect();
        let expected: Vec<DeviceKey> = slots
            .iter()
            .map(|slot| DeviceKey::Pci(text(slot)))
            .collect();
        assert_eq!(keys, expected, "{machine}");
    }
}

fn present<'a>(carried: Option<&'a Carried>, place: Option<&'a str>, name: &'a str) -> Present<'a> {
    Present {
        carried,
        place,
        pci_slot: None,
        name,
        kind: Kind::WholeDisk,
    }
}

#[test]
fn a_key_finds_its_device_only_by_the_same_kind_of_id() {
    let ours = Carried::Wwid(text("eui.1"));
    let theirs = Carried::Wwid(text("eui.2"));
    let serial = Carried::Serial {
        serial: text("1"),
        model: None,
    };
    let wwid = DeviceKey::Wwid(text("eui.1"));
    assert!(wwid.matches(&present(Some(&ours), None, "nvme0n1")));
    // Another drive under the old name, or one with no wwid, is not it.
    assert!(!wwid.matches(&present(Some(&theirs), None, "nvme0n1")));
    assert!(!wwid.matches(&present(Some(&serial), Some("pci0000:00/x"), "nvme0n1")));
    assert!(!wwid.matches(&present(None, None, "nvme0n1")));

    let place = DeviceKey::Dev(text("pci0000:00/x"));
    assert!(place.matches(&present(Some(&ours), Some("pci0000:00/x"), "sdc")));
    assert!(!place.matches(&present(None, Some("pci0000:00/y"), "sdb")));

    let name = DeviceKey::Name(text("loop0"));
    assert!(name.matches(&present(None, None, "loop0")));
    assert!(!name.matches(&present(None, Some("pci0000:00/x"), "loop0")));
    assert!(!name.matches(&present(Some(&serial), None, "loop0")));
    assert!(!name.matches(&present(None, None, "loop1")));
}

#[test]
fn a_serial_matches_with_its_model_and_a_mac_in_either_case() {
    let key = DeviceKey::Serial {
        serial: text("1"),
        model: Some(text("SC32G")),
    };
    let same = Carried::Serial {
        serial: text("1"),
        model: Some(text("SC32G")),
    };
    let other_model = Carried::Serial {
        serial: text("1"),
        model: Some(text("SC64G")),
    };
    assert!(key.matches(&present(Some(&same), None, "mmcblk0")));
    assert!(!key.matches(&present(Some(&other_model), None, "mmcblk0")));
    let mac = DeviceKey::Mac(text("A0:36:9F:12:34:56"));
    let carried = Carried::Mac(text("a0:36:9f:12:34:56"));
    assert!(mac.matches(&present(Some(&carried), None, "eno1")));
}

#[test]
fn any_value_at_all_reads_back_as_it_was() {
    for key in [
        DeviceKey::Serial {
            serial: text("50%,off"),
            model: Some(text("A,model=B")),
        },
        DeviceKey::Wwid(text("t10.ATA  two  spaces\ttab")),
        DeviceKey::Name(text("cciss/c0d0")),
    ] {
        let written = key.to_string();
        assert_eq!(DeviceKey::parse(&written), Some(key), "{written}");
    }
    assert_eq!(DeviceKey::parse("name=a,b"), None, "a , is always escaped");
}

#[test]
fn a_device_taken_out_is_not_found_and_is_found_again_when_it_is_back() {
    let (dir, source) = copy_fixture("doc-device-ids");
    let mut reader = DiskReader::new(&source);
    let stick = DeviceKey::Dev(text(
        "pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0",
    ));
    let find = |disks: &[Disk]| stick.find(disks.iter().map(Present::disk));
    let at_first = find(reader.sample().unwrap());
    assert!(at_first.is_some());

    let diskstats = dir.path().join("proc/diskstats");
    let all = std::fs::read_to_string(&diskstats).unwrap();
    let without: String = all
        .split_inclusive('\n')
        .filter(|line| !line.contains(" sdb "))
        .collect();
    std::fs::write(&diskstats, without).unwrap();
    assert_eq!(find(reader.sample().unwrap()), None);

    std::fs::write(&diskstats, all).unwrap();
    assert_eq!(find(reader.sample().unwrap()), at_first);
}
