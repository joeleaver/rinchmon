//! Tests of which cards a rescan takes for the ones found before, and so
//! which keep their handles.

use std::time::Instant;

use super::*;
use crate::test_support::{copy_fixture, scratch, write};

/// Each card's name and handle at the next sample.
fn handles(reader: &mut GpuReader) -> Vec<(String, Handle)> {
    let gpus = reader.sample(Instant::now()).unwrap();
    gpus.iter()
        .map(|gpu| (gpu.card().to_owned(), gpu.handle()))
        .collect()
}

/// Makes `sys/class/drm/<card>` a card whose `device` link leads to
/// `sys/devices/<device>`, replacing any card of that name.
fn link_card(root: &tempfile::TempDir, card: &str, device: &str) {
    let dir = root.path().join("sys/class/drm").join(card);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    let target = root.path().join("sys/devices").join(device);
    std::os::unix::fs::symlink(target, dir.join("device")).unwrap();
}

/// Writes a platform device at `sys/devices/platform/<name>`, bound to
/// `driver`, with no PCI slot: a system on a chip's GPU.
fn platform_device(root: &tempfile::TempDir, name: &str, driver: &str) -> String {
    let device = format!("platform/{name}");
    write(
        root,
        &format!("sys/devices/{device}/uevent"),
        &format!("DRIVER={driver}\nOF_NAME={driver}\n"),
    );
    device
}

/// A Raspberry Pi 4's two DRM drivers, which can load in either order.
fn two_platform_cards() -> (tempfile::TempDir, GpuReader, String, String) {
    let (root, source) = scratch();
    let v3d = platform_device(&root, "fec00000.v3d", "v3d");
    let vc4 = platform_device(&root, "gpu", "vc4-drm");
    link_card(&root, "card0", &v3d);
    link_card(&root, "card1", &vc4);
    (root, GpuReader::new(&source), v3d, vc4)
}

#[test]
fn slotless_cards_that_swap_numbers_keep_their_own_handles() {
    let (root, mut reader, v3d, vc4) = two_platform_cards();
    let first = handles(&mut reader);
    let gpus = reader.gpus();
    assert_eq!(gpus[0].pci_slot(), Ok(None), "on the platform bus");
    assert_eq!(gpus[0].driver(), Ok(Some("v3d")));
    assert_ne!(first[0].1, first[1].1);

    // The drivers load in the other order: v3d is card1, vc4 card0.
    link_card(&root, "card0", &vc4);
    link_card(&root, "card1", &v3d);
    reader.rescan().unwrap();
    let swapped = handles(&mut reader);
    assert_eq!(reader.gpus()[1].driver(), Ok(Some("v3d")));
    assert_eq!(
        swapped,
        [
            ("card0".to_owned(), first[1].1),
            ("card1".to_owned(), first[0].1),
        ],
        "each device keeps its handle under its new number"
    );
}

#[test]
fn another_device_under_a_reused_number_gets_a_new_handle() {
    let (root, mut reader, _, _) = two_platform_cards();
    let first = handles(&mut reader);

    // v3d goes, and another device's card comes as card0.
    let adapter = platform_device(&root, "fe400000.hvs", "vc4-hvs");
    link_card(&root, "card0", &adapter);
    reader.rescan().unwrap();
    let after = handles(&mut reader);
    assert_eq!(after[0].0, "card0");
    assert_ne!(after[0].1, first[0].1, "another device: a new handle");
    assert_eq!(after[1], ("card1".to_owned(), first[1].1));
}

#[test]
fn a_card_with_no_device_is_matched_by_its_name() {
    let (root, source) = scratch();
    // vkms makes its card in software: no `device` link.
    write(&root, "sys/class/drm/card0/dev", "226:0\n");
    let mut reader = GpuReader::new(&source);
    let first = handles(&mut reader);
    assert_eq!(reader.gpus()[0].has_device(), Ok(false));
    reader.rescan().unwrap();
    assert_eq!(handles(&mut reader), first, "the same name: the same card");
}

#[test]
fn a_card_whose_device_cannot_be_followed_gets_a_new_handle() {
    let (root, mut reader, v3d, _) = two_platform_cards();
    let first = handles(&mut reader);

    // card0's link leads nowhere: where its device is cannot be told.
    std::fs::remove_dir_all(root.path().join("sys/devices").join(&v3d)).unwrap();
    reader.rescan().unwrap();
    let broken = handles(&mut reader);
    assert_eq!(reader.gpus()[0].has_device(), Ok(true));
    assert_ne!(broken[0].1, first[0].1, "not told apart: a new handle");
    assert_eq!(broken[1], ("card1".to_owned(), first[1].1));

    // Nor is it matched on the scan after.
    reader.rescan().unwrap();
    let again = handles(&mut reader);
    assert_ne!(again[0].1, broken[0].1);
    assert_eq!(again[1], broken[1]);
}

#[test]
fn another_chip_in_the_same_slot_gets_a_new_handle() {
    let (root, source) = copy_fixture("desktop-32-threads");
    let mut reader = GpuReader::new(&source);
    let first = handles(&mut reader);
    assert_eq!(reader.gpus()[1].pci_slot(), Ok(Some("0000:03:00.0")));

    // card1 is swapped for another chip in its slot.
    write(
        &root,
        "sys/class/drm/card1/device/uevent",
        "DRIVER=amdgpu\nPCI_ID=1002:744C\nPCI_SUBSYS_ID=1043:0633\n\
         PCI_SLOT_NAME=0000:03:00.0\n",
    );
    reader.rescan().unwrap();
    let after = handles(&mut reader);
    assert_eq!(after[0], first[0], "card0 is untouched");
    assert_eq!(after[1].0, "card1");
    assert_ne!(after[1].1, first[1].1, "another chip: a new handle");
}

#[test]
fn a_failed_listing_keeps_the_cards_found_before() {
    let (root, mut reader, _, _) = two_platform_cards();
    let first = handles(&mut reader);
    let drm = root.path().join("sys/class/drm");
    std::fs::rename(&drm, root.path().join("drm-away")).unwrap();
    std::fs::write(&drm, "").unwrap();
    assert!(reader.rescan().is_err(), "not a directory");
    assert_eq!(reader.gpus().len(), 2);
    let kept: Vec<_> = reader.gpus().iter().map(Gpu::handle).collect();
    assert_eq!(kept, [first[0].1, first[1].1]);
}
