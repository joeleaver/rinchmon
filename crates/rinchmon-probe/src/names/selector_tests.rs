use super::*;
use crate::disk::DiskReader;
use crate::net::NetReader;
use crate::test_support::{desktop, fixture};

fn selector(text: &str, filter: Filter, excluded: Vec<DeviceKey>) -> Selector {
    Selector::new(&text.parse().unwrap(), filter, excluded).unwrap()
}

fn selected_disks(machine: &crate::Source, selector: &Selector) -> Vec<String> {
    let mut reader = DiskReader::new(machine);
    let disks = reader.sample().unwrap();
    selector
        .expand(disks.iter().map(Present::disk))
        .map(|index| disks[index].stat.name.clone())
        .collect()
}

#[test]
fn each_whole_disk_leaves_out_partitions_and_software_devices() {
    let busy = selector("disk:*/busy", Filter::WholeDisks, Vec::new());
    assert_eq!(
        selected_disks(&fixture("doc-device-ids"), &busy),
        [
            "nvme0n1",
            "sda",
            "sdb",
            "mmcblk0",
            "vda",
            "vdb",
            "sdc",
            "nvme0n2",
            "mmcblk1",
            "mmcblk1boot0",
            "mmcblk1boot1"
        ]
    );
    assert_eq!(
        selected_disks(&fixture("server-lvm-raid-luks"), &busy),
        ["sda", "sdb"]
    );
    assert_eq!(selected_disks(&fixture("vm-2-threads"), &busy), ["vda"]);
    assert_eq!(
        selected_disks(&fixture("arm-board-openrc"), &busy),
        ["mmcblk0"]
    );
    let every = selector("disk:*/busy", Filter::All, Vec::new());
    assert_eq!(
        selected_disks(&fixture("vm-2-threads"), &every),
        ["vda", "vda1"]
    );
}

#[test]
fn a_captured_desktops_whole_disks_are_its_nvme_drives() {
    let busy = selector("disk:*/read-rate", Filter::WholeDisks, Vec::new());
    let disks = selected_disks(&desktop(), &busy);
    assert_eq!(disks, ["nvme0n1", "nvme1n1"]);
}

#[test]
fn a_disk_the_user_unticked_is_left_out() {
    let stick = DeviceKey::Dev("pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0".to_owned());
    let busy = selector("disk:*/busy", Filter::WholeDisks, vec![stick.clone()]);
    assert_eq!(busy.excluded(), [stick]);
    assert_eq!(
        selected_disks(&fixture("doc-device-ids"), &busy),
        [
            "nvme0n1",
            "sda",
            "mmcblk0",
            "vda",
            "vdb",
            "sdc",
            "nvme0n2",
            "mmcblk1",
            "mmcblk1boot0",
            "mmcblk1boot1"
        ]
    );
}

#[test]
fn each_physical_interface_leaves_out_loopback_and_virtual_ones() {
    let rx = selector("net:*/rx-rate", Filter::Physical, Vec::new());
    let mut reader = NetReader::new(&fixture("doc-device-ids"));
    let interfaces = reader.sample().unwrap();
    let names: Vec<&str> = rx
        .expand(interfaces.iter().map(Present::interface))
        .map(|index| interfaces[index].stat.name.as_str())
        .collect();
    assert_eq!(names, ["eno1", "wlp2s0", "enp0s20f0u1"]);
}

#[test]
fn a_selector_needs_a_star_and_a_filter_of_its_class() {
    let one: SensorName = "disk:name=loop0/busy".parse().unwrap();
    assert_eq!(Selector::new(&one, Filter::All, Vec::new()), None);
    let disks: SensorName = "disk:*/busy".parse().unwrap();
    assert_eq!(Selector::new(&disks, Filter::Physical, Vec::new()), None);
    let gpus: SensorName = "gpu:*/busy".parse().unwrap();
    assert_eq!(Selector::new(&gpus, Filter::WholeDisks, Vec::new()), None);
    assert!(Selector::new(&gpus, Filter::All, Vec::new()).is_some());
}

#[test]
fn a_device_of_unknown_sort_is_taken_only_by_every_device() {
    for filter in Filter::ALL {
        assert_eq!(
            filter.admits(Kind::Unknown),
            filter == Filter::All,
            "{filter:?}"
        );
        assert_eq!(Filter::from_id(filter.id()), Some(filter));
    }
}
