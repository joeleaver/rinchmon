//! USB places: a root hub's bus number left out, and the two root hubs of
//! an xHCI controller told apart by the USB revision their `speed` says.

use std::path::Path;

use super::tests::{disk, interface, link, write};
use crate::test_support::scratch;

/// Two xHCI controllers, each with a USB 2 and a USB 3 root hub, as on a
/// machine with an add-in USB card: the chipset's at `0000:00:14.0` and the
/// card's at `0000:05:00.0`, with the buses numbered `first` (chipset) and
/// `second` (card) as their controllers registered. A NIC and a stick are
/// on each controller's port 1, one on each root hub.
fn two_controllers(root: &Path, first: [u32; 2], second: [u32; 2]) {
    let controllers = [
        ("pci0000:00/0000:00:14.0", first, ["enx1", "sdb"]),
        (
            "pci0000:00/0000:00:1c.4/0000:05:00.0",
            second,
            ["enx2", "sdc"],
        ),
    ];
    for (controller, [usb2, usb3], [nic, stick]) in controllers {
        write(
            root,
            &format!("sys/devices/{controller}/usb{usb2}/speed"),
            "480\n",
        );
        write(
            root,
            &format!("sys/devices/{controller}/usb{usb3}/speed"),
            "5000\n",
        );
        let port = |bus: u32| format!("{controller}/usb{bus}/{bus}-1/{bus}-1:1.0");
        link(root, "net", nic, &port(usb2));
        link(
            root,
            "block",
            stick,
            &format!("{}/host0/target0:0:0/0:0:0:0", port(usb3)),
        );
    }
}

#[test]
fn usb_controllers_registered_in_the_other_order_have_the_same_places() {
    let (before, _) = scratch();
    two_controllers(before.path(), [1, 2], [3, 4]);
    let (after, _) = scratch();
    two_controllers(after.path(), [3, 4], [1, 2]);
    let chipset = "pci-0000:00:14.0";
    let card = "pci-0000:05:00.0";
    for (root, label) in [(before.path(), "before"), (after.path(), "after")] {
        assert_eq!(
            interface(root, "enx1"),
            Some(Ok(format!("{chipset}/usbv2-1:1.0"))),
            "{label}"
        );
        assert_eq!(
            disk(root, "sdb"),
            Some(Ok(format!("{chipset}/usbv3-1:1.0/scsi-0:0:0"))),
            "{label}"
        );
        assert_eq!(
            interface(root, "enx2"),
            Some(Ok(format!("{card}/usbv2-1:1.0"))),
            "{label}"
        );
        assert_eq!(
            disk(root, "sdc"),
            Some(Ok(format!("{card}/usbv3-1:1.0/scsi-0:0:0"))),
            "{label}"
        );
    }
}

#[test]
fn an_xhci_controllers_two_root_hubs_give_distinct_places_at_the_same_port() {
    let (dir, _) = scratch();
    let root = dir.path();
    let xhci = "pci0000:00/0000:00:14.0";
    write(root, &format!("sys/devices/{xhci}/usb1/speed"), "480\n");
    write(root, &format!("sys/devices/{xhci}/usb2/speed"), "10000\n");
    link(root, "net", "enx1", &format!("{xhci}/usb1/1-1/1-1:1.0"));
    link(root, "net", "enx2", &format!("{xhci}/usb2/2-1/2-1:1.0"));
    assert_eq!(
        interface(root, "enx1"),
        Some(Ok("pci-0000:00:14.0/usbv2-1:1.0".to_owned()))
    );
    assert_eq!(
        interface(root, "enx2"),
        Some(Ok("pci-0000:00:14.0/usbv3-1:1.0".to_owned()))
    );
}

#[test]
fn root_hubs_no_documented_speed_tells_apart_give_no_place() {
    let (dir, _) = scratch();
    let root = dir.path();
    let controller = "pci0000:00/0000:00:14.0";
    link(
        root,
        "net",
        "enx1",
        &format!("{controller}/usb1/1-1/1-1:1.0"),
    );
    link(
        root,
        "net",
        "enx2",
        &format!("{controller}/usb2/2-1/2-1:1.0"),
    );
    let speed = |bus: u32| format!("sys/devices/{controller}/usb{bus}/speed");
    // Neither root hub says its speed.
    assert_eq!(interface(root, "enx1"), None);
    assert_eq!(interface(root, "enx2"), None);
    // One does, but the other could still be running the same revision.
    write(root, &speed(1), "480\n");
    assert_eq!(interface(root, "enx1"), None);
    // Both run USB 2: only their bus numbers tell them apart.
    write(root, &speed(2), "480\n");
    assert_eq!(interface(root, "enx1"), None);
    assert_eq!(interface(root, "enx2"), None);
    // A speed the kernel's documentation doesn't list.
    write(root, &speed(2), "Unknown\n");
    assert_eq!(interface(root, "enx1"), None);
    assert_eq!(interface(root, "enx2"), None);
    // Told apart.
    write(root, &speed(2), "5000\n");
    assert_eq!(
        interface(root, "enx2"),
        Some(Ok("pci-0000:00:14.0/usbv3-1:1.0".to_owned()))
    );
    // A lone root hub must still say its speed: its devices are written
    // with its revision.
    std::fs::remove_dir_all(root.join("sys/devices").join(controller).join("usb2")).unwrap();
    std::fs::remove_file(root.join(speed(1))).unwrap();
    assert_eq!(interface(root, "enx1"), None);
}
