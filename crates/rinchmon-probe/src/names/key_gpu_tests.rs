//! A GPU's PCI slot, and so its key, by the bus its device is on: its own
//! on PCI, its PCI parent's through virtio, and none on any other bus.

use std::time::Instant;

use super::*;
use crate::gpu::{Gpu, GpuReader};
use crate::test_support::{fixture, scratch, vm, write};

/// Makes the device `path` under `sys/devices`, with `uevent`, on the bus
/// `bus`: its `subsystem` links to `sys/bus/<bus>`, as `device_add` does.
fn device(root: &tempfile::TempDir, path: &str, bus: &str, uevent: &str) {
    write(root, &format!("sys/devices/{path}/uevent"), uevent);
    let up = "../".repeat(path.split('/').count() + 1);
    let dir = root.path().join("sys/devices").join(path);
    std::os::unix::fs::symlink(format!("{up}bus/{bus}"), dir.join("subsystem")).unwrap();
}

/// Links the card `card`'s `device` to the device `path`, as
/// `device_add_class_symlinks` does.
fn card(root: &tempfile::TempDir, card: &str, path: &str) {
    let entry = root.path().join("sys/class/drm").join(card);
    std::fs::create_dir_all(&entry).unwrap();
    std::os::unix::fs::symlink(format!("../../../devices/{path}"), entry.join("device")).unwrap();
}

fn sample(source: &crate::Source) -> Vec<Gpu> {
    GpuReader::new(source)
        .sample(Instant::now())
        .unwrap()
        .to_vec()
}

fn find<'a>(gpus: &'a [Gpu], name: &str) -> &'a Gpu {
    gpus.iter().find(|gpu| gpu.card() == name).unwrap()
}

#[test]
fn a_virtio_gpu_is_saved_by_the_slot_of_the_pci_function_that_carries_it() {
    let gpus = sample(&vm());
    let gpu = find(&gpus, "card0");
    assert_eq!(gpu.driver(), Ok(Some("virtio_gpu")));
    assert_eq!(gpu.pci_slot(), Ok(Some("0000:00:02.0")));
    assert_eq!(
        Present::gpu(gpu).key(),
        Some(DeviceKey::Pci("0000:00:02.0".to_owned()))
    );
}

#[test]
fn a_gpu_on_pci_keeps_its_own_slot() {
    let gpus = sample(&fixture("doc-intel-laptop"));
    for (name, slot) in [("card0", "0000:00:02.0"), ("card1", "0000:01:00.0")] {
        assert_eq!(find(&gpus, name).pci_slot(), Ok(Some(slot)), "{name}");
    }
}

#[test]
fn usb_display_adapters_have_no_slot_and_no_key_not_their_controllers() {
    let (root, source) = scratch();
    let xhci = "pci0000:00/0000:00:14.0";
    // Its uevent as `pci_uevent` (`drivers/pci/pci-driver.c`) writes it.
    device(
        &root,
        xhci,
        "pci",
        "DRIVER=xhci_hcd\nPCI_CLASS=C0330\nPCI_ID=8086:A0ED\nPCI_SLOT_NAME=0000:00:14.0\n",
    );
    device(
        &root,
        &format!("{xhci}/usb1"),
        "usb",
        "DEVTYPE=usb_device\n",
    );
    // Two DisplayLink adapters (udl) on one controller; udl's card is its
    // USB interface's (`udl_driver_create` in `drivers/gpu/drm/udl`).
    for (name, port) in [("card0", "1-1"), ("card1", "1-2")] {
        let usb = format!("{xhci}/usb1/{port}");
        device(&root, &usb, "usb", "DEVTYPE=usb_device\n");
        let interface = format!("{usb}/{port}:1.0");
        device(
            &root,
            &interface,
            "usb",
            "DEVTYPE=usb_interface\nDRIVER=udl\nPRODUCT=17e9/19d/0\nINTERFACE=255/0/0\n",
        );
        card(&root, name, &interface);
    }
    let gpus = sample(&source);
    for name in ["card0", "card1"] {
        let gpu = find(&gpus, name);
        assert_eq!(gpu.driver(), Ok(Some("udl")), "{name}");
        assert_eq!(gpu.pci_slot(), Ok(None), "{name}: not its controller's");
        assert_eq!(gpu.has_device(), Ok(true), "{name}");
        assert_eq!(Present::gpu(gpu).key(), None, "{name}");
    }
}

#[test]
fn a_platform_gpu_and_a_virtio_gpu_on_mmio_have_no_key() {
    let (root, source) = scratch();
    // A Raspberry Pi 4's vc4, a platform device from the device tree.
    device(
        &root,
        "platform/gpu",
        "platform",
        "DRIVER=vc4-drm\nOF_NAME=gpu\nOF_COMPATIBLE_0=brcm,bcm2711-vc5\n",
    );
    card(&root, "card0", "platform/gpu");
    // virtio-gpu on virtio-mmio (`drivers/virtio/virtio_mmio.c`), whose
    // parent is a platform device, not a PCI function.
    let mmio = "platform/a003e00.virtio_mmio";
    device(&root, mmio, "platform", "DRIVER=virtio-mmio\n");
    let virtio = format!("{mmio}/virtio0");
    device(
        &root,
        &virtio,
        "virtio",
        "DRIVER=virtio_gpu\nMODALIAS=virtio:d00000010v554D4551\n",
    );
    card(&root, "card1", &virtio);
    let gpus = sample(&source);
    for name in ["card0", "card1"] {
        let gpu = find(&gpus, name);
        assert_eq!(gpu.pci_slot(), Ok(None), "{name}");
        assert_eq!(gpu.has_device(), Ok(true), "{name}");
        assert_eq!(Present::gpu(gpu).key(), None, "{name}");
    }
}

#[test]
fn a_gpu_whose_bus_cannot_be_read_has_no_slot_but_keeps_its_driver() {
    let (root, source) = scratch();
    let virtio = "pci0000:00/0000:00:02.0/virtio1";
    write(
        &root,
        &format!("sys/devices/{virtio}/uevent"),
        "DRIVER=virtio_gpu\n",
    );
    // `subsystem` is a directory, not a link: reading it fails (`EINVAL`).
    std::fs::create_dir(
        root.path()
            .join("sys/devices")
            .join(virtio)
            .join("subsystem"),
    )
    .unwrap();
    card(&root, "card0", virtio);
    let gpus = sample(&source);
    let gpu = find(&gpus, "card0");
    assert_eq!(gpu.driver(), Ok(Some("virtio_gpu")));
    assert!(gpu.pci_slot().is_err());
    assert_eq!(Present::gpu(gpu).key(), None);
}
