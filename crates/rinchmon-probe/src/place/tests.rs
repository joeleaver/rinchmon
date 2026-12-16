use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::test_support::{copy_fixture, scratch};

/// The root of the fixture built from kernel documentation.
fn built() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/doc-device-ids")
}

/// The place of the disk `name` in the source rooted at `root`.
pub(super) fn disk(root: &Path, name: &str) -> Option<Result<String, Unavailable>> {
    DeviceTree::new(root.join("sys/devices")).disk_place(&root.join("sys/class/block").join(name))
}

/// The place of the interface `name` in the source rooted at `root`.
pub(super) fn interface(root: &Path, name: &str) -> Option<Result<String, Unavailable>> {
    DeviceTree::new(root.join("sys/devices"))
        .interface_place(&root.join("sys/class/net").join(name), &mut String::new())
}

/// Makes the device `device` under `sys/devices`, and links `class`'s
/// entry `name` to it, as the kernel does.
pub(super) fn link(root: &Path, class: &str, name: &str, device: &str) {
    std::fs::create_dir_all(root.join("sys/devices").join(device)).unwrap();
    let entry = root.join("sys/class").join(class).join(name);
    std::fs::create_dir_all(&entry).unwrap();
    std::os::unix::fs::symlink(format!("../../../devices/{device}"), entry.join("device")).unwrap();
}

/// Puts the device `device` under `sys/devices` on the bus `bus`: links
/// its `subsystem` to `sys/bus/<bus>`, as `device_add` does.
pub(super) fn on_bus(root: &Path, device: &str, bus: &str) {
    let dir = root.join("sys/devices").join(device);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(root.join("sys/bus").join(bus)).unwrap();
    let up = "../".repeat(device.split('/').count() + 1);
    std::os::unix::fs::symlink(format!("{up}bus/{bus}"), dir.join("subsystem")).unwrap();
}

/// Puts the device `device` under `sys/devices` on the platform bus.
pub(super) fn on_platform_bus(root: &Path, device: &str) {
    on_bus(root, device, "platform");
}

/// Writes `contents` to the file `relative` under `root`.
pub(super) fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

const DISKS: [&str; 12] = [
    "sda",
    "sdb",
    "sdc",
    "nvme0n1",
    "nvme0n2",
    "mmcblk0",
    "mmcblk1",
    "mmcblk1boot0",
    "mmcblk1boot1",
    "vda",
    "vdb",
    "loop0",
];

#[test]
fn each_disk_is_placed_by_its_positions_on_its_buses() {
    let root = built();
    let sata = "pci-0000:00:17.0";
    assert_eq!(
        disk(&root, "sda"),
        Some(Ok(format!("{sata}/ata-1/scsi-0:0:0")))
    );
    assert_eq!(
        disk(&root, "sdc"),
        Some(Ok(format!("{sata}/ata-2/scsi-0:0:0")))
    );
    // Behind a hub on port 2: the port path holds the hub.
    assert_eq!(
        disk(&root, "sdb"),
        Some(Ok("pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0".to_owned()))
    );
    assert_eq!(
        disk(&root, "nvme0n1"),
        Some(Ok("pci-0000:3d:00.0/nsid-1".to_owned()))
    );
    assert_eq!(
        disk(&root, "nvme0n2"),
        Some(Ok("pci-0000:3d:00.0/nsid-2".to_owned()))
    );
    assert_eq!(
        disk(&root, "mmcblk0"),
        Some(Ok("platform-fe320000.mmc".to_owned()))
    );
    assert_eq!(
        disk(&root, "mmcblk1"),
        Some(Ok("platform-fe330000.mmc".to_owned()))
    );
    assert_eq!(
        disk(&root, "mmcblk1boot0"),
        Some(Ok("platform-fe330000.mmc/area-boot0".to_owned()))
    );
    assert_eq!(
        disk(&root, "mmcblk1boot1"),
        Some(Ok("platform-fe330000.mmc/area-boot1".to_owned()))
    );
    assert_eq!(disk(&root, "vda"), Some(Ok("pci-0000:00:04.0".to_owned())));
    assert_eq!(disk(&root, "vdb"), Some(Ok("pci-0000:00:05.0".to_owned())));
    assert_eq!(disk(&root, "loop0"), None);
}

#[test]
fn each_interface_is_placed_by_its_device_and_a_usb_nic_by_its_port() {
    let root = built();
    assert_eq!(
        interface(&root, "eno1"),
        Some(Ok("pci-0000:00:1f.6".to_owned()))
    );
    assert_eq!(
        interface(&root, "wlp2s0"),
        Some(Ok("pci-0000:02:00.0".to_owned()))
    );
    assert_eq!(
        interface(&root, "enp0s20f0u1"),
        Some(Ok("pci-0000:00:14.0/usbv2-1:1.0".to_owned()))
    );
    assert_eq!(interface(&root, "wg0"), None);
}

#[test]
fn a_second_port_on_one_function_is_told_apart_by_dev_port() {
    let (dir, _) = copy_fixture("doc-device-ids");
    write(dir.path(), "sys/class/net/eno1/dev_port", "0\n");
    assert_eq!(
        interface(dir.path(), "eno1"),
        Some(Ok("pci-0000:00:1f.6".to_owned()))
    );
    write(dir.path(), "sys/class/net/eno1/dev_port", "1\n");
    assert_eq!(
        interface(dir.path(), "eno1"),
        Some(Ok("pci-0000:00:1f.6/port-1".to_owned()))
    );
    write(dir.path(), "sys/class/net/eno1/dev_port", "one\n");
    assert_eq!(
        interface(dir.path(), "eno1"),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
}

/// Renames every directory under `sys/devices` named a key of `names` to
/// its value, and makes the `device` links follow, as another boot that
/// found the same devices in another order would. Names may be swapped:
/// each is renamed aside first, then to its new name.
fn renumber(root: &Path, names: &HashMap<&str, &str>) {
    const ASIDE: &str = ".renumbered";
    fn walk(dir: &Path, rename: &dyn Fn(&str) -> Option<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if !entry.file_type().unwrap().is_dir() {
                continue;
            }
            walk(&entry.path(), rename);
            if let Some(new) = rename(entry.file_name().to_str().unwrap()) {
                std::fs::rename(entry.path(), dir.join(new)).unwrap();
            }
        }
    }
    let devices = root.join("sys/devices");
    walk(&devices, &|name| {
        names.get(name).map(|new| format!("{new}{ASIDE}"))
    });
    walk(&devices, &|name| {
        name.strip_suffix(ASIDE).map(str::to_owned)
    });
    for class in ["block", "net"] {
        for entry in std::fs::read_dir(root.join("sys/class").join(class)).unwrap() {
            let link = entry.unwrap().path().join("device");
            let Ok(target) = std::fs::read_link(&link) else {
                continue;
            };
            let target: Vec<String> = target
                .to_str()
                .unwrap()
                .split('/')
                .map(|step| names.get(step).copied().unwrap_or(step).to_owned())
                .collect();
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(target.join("/"), &link).unwrap();
        }
    }
}

#[test]
fn the_same_devices_numbered_in_another_order_have_the_same_places() {
    let before = built();
    let (dir, _) = copy_fixture("doc-device-ids");
    let names = HashMap::from([
        // The two SATA ports found the other way round.
        ("ata1", "ata6"),
        ("ata2", "ata5"),
        ("host0", "host3"),
        ("target0:0:0", "target3:0:0"),
        ("0:0:0:0", "3:0:0:0"),
        ("host1", "host2"),
        ("target1:0:0", "target2:0:0"),
        ("1:0:0:0", "2:0:0:0"),
        // The USB stick's host found first.
        ("host6", "host0"),
        ("target6:0:0", "target0:0:0"),
        ("6:0:0:0", "0:0:0:0"),
        // Another NVMe controller found first.
        ("nvme0", "nvme1"),
        // Another USB controller registered first: this one's root hubs
        // are buses 3 and 4.
        ("usb1", "usb3"),
        ("usb2", "usb4"),
        ("1-1", "3-1"),
        ("1-1:1.0", "3-1:1.0"),
        ("1-2", "3-2"),
        ("1-2.3", "3-2.3"),
        ("1-2.3:1.0", "3-2.3:1.0"),
        ("virtio1", "virtio0"),
        ("virtio2", "virtio1"),
        ("mmc0", "mmc2"),
        ("mmc0:0001", "mmc2:0001"),
    ]);
    renumber(dir.path(), &names);
    let resolved = std::fs::canonicalize(dir.path().join("sys/class/block/sda/device")).unwrap();
    assert!(
        resolved.ends_with("ata6/host3/target3:0:0/3:0:0:0"),
        "{resolved:?}"
    );
    let stick = std::fs::canonicalize(dir.path().join("sys/class/block/sdb/device")).unwrap();
    assert!(
        stick.ends_with("usb3/3-2/3-2.3/3-2.3:1.0/host0/target0:0:0/0:0:0:0"),
        "{stick:?}"
    );
    for name in DISKS {
        assert_eq!(disk(dir.path(), name), disk(&before, name), "{name}");
        assert!(
            name == "loop0" || disk(dir.path(), name).is_some(),
            "{name}"
        );
    }
    for name in ["eno1", "wlp2s0", "enp0s20f0u1"] {
        assert_eq!(
            interface(dir.path(), name),
            interface(&before, name),
            "{name}"
        );
    }
}

#[test]
fn a_step_of_a_kind_not_known_gives_no_place_never_the_raw_path() {
    let (dir, _) = scratch();
    let root = dir.path();
    // A bus this doesn't know, between the PCI device and the disk.
    link(
        root,
        "block",
        "vdc",
        "pci0000:00/0000:00:06.0/frob0/virtio3",
    );
    // Xen's block devices, and Hyper-V's bus: roots other than PCI or the
    // platform bus.
    link(root, "block", "xvda", "vbd-51712");
    link(
        root,
        "block",
        "sdd",
        "LNXSYSTM:00/LNXSYBUS:00/VMBUS:00/f8b3781b/host0/target0:0:0/0:0:0:0",
    );
    // SAS: its port and end device are numbered by host.
    link(
        root,
        "block",
        "sde",
        "pci0000:00/0000:00:10.0/host1/port-1:0/end_device-1:0/target1:0:0/1:0:0:0",
    );
    // A disk whose device is a PCI function, which may hold several.
    link(root, "block", "rssda", "pci0000:00/0000:00:11.0");
    // An SD card on an SPI controller (`mmc_spi`), and an SPI NIC
    // (enc28j60) on another chip select: the SPI bus is numbered as it
    // is found (`spi32766`), and its devices by bus and chip select.
    let spi = "platform/soc/fe204000.spi";
    let master = format!("{spi}/spi_master/spi32766");
    link(
        root,
        "block",
        "mmcblk0",
        &format!("{master}/spi32766.0/mmc_host/mmc0/mmc0:0000"),
    );
    link(root, "net", "eth0", &format!("{master}/spi32766.1"));
    // A device on an I2C adapter, `i2c-1`, numbered as it is found.
    let i2c = "platform/soc/fe804000.i2c";
    link(root, "net", "mctpi2c1", &format!("{i2c}/i2c-1/1-0010"));
    for platform in ["platform/soc", spi, i2c] {
        on_platform_bus(root, platform);
    }
    for (device, bus) in [
        (format!("{master}/spi32766.0"), "spi"),
        (format!("{master}/spi32766.1"), "spi"),
        (format!("{i2c}/i2c-1"), "i2c"),
        (format!("{i2c}/i2c-1/1-0010"), "i2c"),
    ] {
        on_bus(root, &device, bus);
    }
    for name in ["vdc", "xvda", "sdd", "sde", "rssda", "mmcblk0"] {
        assert_eq!(disk(root, name), None, "{name}");
    }
    for name in ["eth0", "mctpi2c1"] {
        assert_eq!(interface(root, name), None, "{name}");
    }
}

#[test]
fn an_instance_beside_others_of_its_kind_gives_no_place() {
    let (dir, _) = scratch();
    let root = dir.path();
    // A SCSI controller with two hosts: only their numbers tell them apart.
    link(
        root,
        "block",
        "sdf",
        "pci0000:00/0000:00:10.0/host2/target2:0:0/2:0:0:0",
    );
    link(
        root,
        "block",
        "sdg",
        "pci0000:00/0000:00:10.0/host3/target3:0:0/3:0:0:0",
    );
    // A card reader with two slots, each an MMC host.
    let reader = "pci0000:00/0000:00:12.0/mmc_host";
    link(
        root,
        "block",
        "mmcblk2",
        &format!("{reader}/mmc3/mmc3:0001"),
    );
    link(
        root,
        "block",
        "mmcblk3",
        &format!("{reader}/mmc4/mmc4:aaaa"),
    );
    for name in ["sdf", "sdg", "mmcblk2", "mmcblk3"] {
        assert_eq!(disk(root, name), None, "{name}");
    }
}

#[test]
fn a_platform_device_the_kernel_numbered_adds_nothing_when_alone() {
    let (dir, _) = scratch();
    let root = dir.path();
    let xhci = "platform/fe800000.usb/xhci-hcd.0.auto";
    let usb = format!("{xhci}/usb3/3-1/3-1:1.0");
    link(
        root,
        "block",
        "sdh",
        &format!("{usb}/host0/target0:0:0/0:0:0:0"),
    );
    on_platform_bus(root, "platform/fe800000.usb");
    on_platform_bus(root, xhci);
    write(root, &format!("sys/devices/{xhci}/usb3/speed"), "5000\n");
    assert_eq!(
        disk(root, "sdh"),
        Some(Ok("platform-fe800000.usb/usbv3-1:1.0/scsi-0:0:0".to_owned()))
    );
    on_platform_bus(root, "platform/fe800000.usb/xhci-hcd.4.auto");
    assert_eq!(disk(root, "sdh"), None);
}

#[test]
fn virtio_scsi_sdio_and_vmd_are_placed_by_their_positions() {
    let (dir, _) = scratch();
    let root = dir.path();
    link(
        root,
        "block",
        "sda",
        "pci0000:00/0000:00:06.0/virtio3/host0/target0:0:1/0:0:1:2",
    );
    assert_eq!(
        disk(root, "sda"),
        Some(Ok("pci-0000:00:06.0/scsi-0:1:2".to_owned()))
    );
    // An NVMe drive behind Intel VMD, in a PCI domain of its own.
    link(
        root,
        "block",
        "nvme0n1",
        "pci0000:00/0000:00:0e.0/pci10000:e0/10000:e0:06.0/10000:e1:00.0/nvme/nvme0",
    );
    write(root, "sys/class/block/nvme0n1/nsid", "1\n");
    assert_eq!(
        disk(root, "nvme0n1"),
        Some(Ok("pci-10000:e1:00.0/nsid-1".to_owned()))
    );
    // Wi-Fi on SDIO.
    link(
        root,
        "net",
        "wlan0",
        "platform/fe310000.mmc/mmc_host/mmc2/mmc2:0001/mmc2:0001:1",
    );
    on_platform_bus(root, "platform/fe310000.mmc");
    assert_eq!(
        interface(root, "wlan0"),
        Some(Ok("platform-fe310000.mmc/sdio-1".to_owned()))
    );
}

#[test]
fn an_area_or_namespace_this_cannot_read_gives_no_place() {
    let (dir, _) = scratch();
    let root = dir.path();
    let card = "platform/fe330000.mmc/mmc_host/mmc0/mmc0:0001";
    link(root, "block", "mmcblk0", card);
    on_platform_bus(root, "platform/fe330000.mmc");
    assert_eq!(
        disk(root, "mmcblk0"),
        Some(Ok("platform-fe330000.mmc".to_owned()))
    );
    // General purpose areas are not in the kernel's documentation.
    link(root, "block", "mmcblk0gp1", card);
    assert_eq!(disk(root, "mmcblk0gp1"), None);
    link(
        root,
        "block",
        "nvme0n1",
        "pci0000:00/0000:01:00.0/nvme/nvme0",
    );
    assert_eq!(disk(root, "nvme0n1"), None);
    write(root, "sys/class/block/nvme0n1/nsid", "first\n");
    assert_eq!(
        disk(root, "nvme0n1"),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
}

#[test]
fn a_link_out_of_the_device_tree_says_so() {
    let (dir, _) = scratch();
    let root = dir.path();
    std::fs::create_dir_all(root.join("sys/devices")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere/disk")).unwrap();
    let entry = root.join("sys/class/block/sdz");
    std::fs::create_dir_all(&entry).unwrap();
    std::os::unix::fs::symlink("../../../../elsewhere/disk", entry.join("device")).unwrap();
    assert_eq!(disk(root, "sdz"), Some(Err(Unavailable::OutsideDeviceTree)));
    std::fs::remove_file(entry.join("device")).unwrap();
    std::os::unix::fs::symlink("../../../devices", entry.join("device")).unwrap();
    assert_eq!(disk(root, "sdz"), Some(Err(Unavailable::OutsideDeviceTree)));
}

#[test]
fn a_multipath_nvme_disk_under_its_subsystem_has_no_place() {
    // With native multipath, the disk's `device` is its subsystem, which
    // the kernel makes in software (`nvme_mpath_alloc_disk`).
    let (dir, _) = scratch();
    let root = dir.path();
    link(
        root,
        "block",
        "nvme0n1",
        "virtual/nvme-subsystem/nvme-subsys0",
    );
    write(root, "sys/class/block/nvme0n1/nsid", "1\n");
    assert_eq!(disk(root, "nvme0n1"), None);
}
