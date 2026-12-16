//! The device facts a frame carries: link speeds, GPU names and power
//! limits, sensors' own limits and the disks a drive's sensors are on.

use std::io::ErrorKind;

use rinchmon_probe::{Source, Unavailable};

use super::{DESKTOP, frames};
use crate::frame::{Device, Frame, Item, set_joined};

/// A hand-built Intel desktop, from kernel documentation.
const INTEL_DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/doc-intel-desktop"
);

/// The item `key` of `items`.
fn item<'a, T>(items: &'a [Item<T>], key: &str) -> &'a Item<T> {
    items
        .iter()
        .find(|item| item.head.key == key)
        .unwrap_or_else(|| panic!("{key}"))
}

/// The frame of `machine`'s second sample.
fn sampled(machine: &str) -> Frame {
    frames(&Source::at(machine)).1
}

#[test]
fn an_interface_has_its_link_speed_when_its_driver_reports_one() {
    let frame = sampled(DESKTOP);
    let speed = |key| item(&frame.interfaces.list, key).values.speed;
    assert_eq!(speed("eno1"), Some(Ok(1000)));
    // The fixture has no `speed` for the wireless link, where a real
    // kernel refuses the read (`EINVAL`) and the probe gives `None`: a
    // missing file is a failure to say why about, not a speed.
    assert_eq!(
        speed("wlp10s0"),
        Some(Err(Unavailable::Unreadable(ErrorKind::NotFound)))
    );
    let intel = sampled(INTEL_DESKTOP);
    let speed = |key| item(&intel.interfaces.list, key).values.speed;
    assert_eq!(speed("enp5s0"), Some(Ok(2500)));
    assert_eq!(speed("eno1"), None, "its link is down");
}

#[test]
fn a_gpu_has_its_name_and_its_power_limit_when_known() {
    let frame = sampled(DESKTOP);
    let integrated = item(&frame.gpus.list, "card0");
    assert_eq!(integrated.head.name, "Granite Ridge [Radeon Graphics]");
    assert_eq!(integrated.values.power_limit, Err(None), "no cap reported");
    let discrete = item(&frame.gpus.list, "card1");
    assert_eq!(
        discrete.head.name,
        "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]"
    );
    assert_eq!(discrete.values.power_limit, Ok(317.0));

    let intel = sampled(INTEL_DESKTOP);
    let arc = item(&intel.gpus.list, "card0");
    assert_eq!(arc.head.name, "DG2 [Arc A770]");
    assert_eq!(arc.values.power_limit, Ok(225.0), "i915's sustained limit");
}

#[test]
fn a_gpu_carries_its_pci_slot_for_the_names_of_its_sensors() {
    let frame = sampled(DESKTOP);
    assert_eq!(item(&frame.gpus.list, "card0").head.slot, "0000:0d:00.0");
    assert_eq!(item(&frame.gpus.list, "card1").head.slot, "0000:03:00.0");
    let intel = sampled(INTEL_DESKTOP);
    assert_eq!(item(&intel.gpus.list, "card0").head.slot, "0000:03:00.0");
}

#[test]
fn a_sensor_has_its_own_limit_and_no_other() {
    let frame = sampled(DESKTOP);
    let limits = |key| -> Vec<_> {
        item(&frame.chips.list, key)
            .values
            .temperatures
            .iter()
            .map(|sensor| sensor.limit)
            .collect()
    };
    // k10temp reports no limit: none is made up for it.
    assert_eq!(limits("hwmon2"), [Err(None), Err(None), Err(None)]);
    // The memory's SPD hub reports its critical limit.
    assert!(limits("hwmon3")[0].is_ok(), "{:?}", limits("hwmon3"));
    // A GPU's sensors carry their own limits too.
    let gpu = &item(&frame.gpus.list, "card1").values.temperatures;
    assert!(gpu.iter().all(|sensor| sensor.limit.is_ok()), "{gpu:?}");
}

#[test]
fn a_drive_sensor_chip_is_named_by_its_disks() {
    let frame = sampled(DESKTOP);
    for (chip, disk) in [("hwmon0", "nvme0n1"), ("hwmon1", "nvme1n1")] {
        let chip = item(&frame.chips.list, chip);
        assert_eq!(chip.values.device, Device::Drive);
        assert_eq!(chip.head.name, disk);
    }
    assert_eq!(item(&frame.chips.list, "hwmon2").head.name, "", "a CPU");

    let intel = sampled(INTEL_DESKTOP);
    let drive = item(&intel.chips.list, "hwmon3");
    assert_eq!(
        drive.values.device,
        Device::Drive,
        "drivetemp, on a SCSI disk"
    );
    assert_eq!(drive.head.name, "sda");
    assert_eq!(drive.values.temperatures[0].limit, Ok(70.0));
}

#[test]
fn joined_names_are_written_only_when_they_change() {
    let mut names = String::new();
    assert!(!set_joined::<&str>(&mut names, &[]), "empty is empty");
    assert!(set_joined(&mut names, &["nvme0n1"]));
    assert_eq!(names, "nvme0n1");
    assert!(!set_joined(&mut names, &["nvme0n1"]));
    assert!(set_joined(&mut names, &["nvme0n1", "nvme0n2"]));
    assert_eq!(names, "nvme0n1, nvme0n2");
    assert!(!set_joined(&mut names, &["nvme0n1", "nvme0n2"]));
    // A prefix, or the same text split otherwise, is a change.
    assert!(set_joined(&mut names, &["nvme0n1"]));
    assert_eq!(names, "nvme0n1");
    assert!(set_joined(&mut names, &["nvme0n1, nvme0n2"]));
    assert!(
        !set_joined(&mut names, &["nvme0n1", "nvme0n2"]),
        "same text"
    );
    assert!(set_joined::<&str>(&mut names, &[]));
    assert_eq!(names, "");
}

#[test]
fn a_device_is_as_near_its_limit_as_its_nearest_sensor() {
    let near = |frame: &Frame, device: Device| frame.nearest_limit()[device.index()];
    let desktop = sampled(DESKTOP);
    // k10temp reports no limit, so the CPU has no level at all.
    assert_eq!(near(&desktop, Device::Cpu), None);
    // The discrete GPU's memory sensor, 30 of its 108 °C, is the nearest.
    assert_eq!(near(&desktop, Device::Gpu), Some(30.0 / 108.0));
    // coretemp's package, 45 of its critical 100 °C.
    assert_eq!(near(&sampled(INTEL_DESKTOP), Device::Cpu), Some(0.45));

    // The hottest reading is not what counts: 90 of 120 °C is further from
    // its limit than 85 of 90, and a sensor with no limit counts for none.
    let mut frame = sampled(DESKTOP);
    let card = frame
        .gpus
        .list
        .iter_mut()
        .find(|gpu| gpu.head.key == "card1")
        .expect("card1");
    let sensors = &mut card.values.temperatures;
    (sensors[0].value, sensors[0].limit) = (Ok(90.0), Ok(120.0));
    (sensors[1].value, sensors[1].limit) = (Ok(85.0), Ok(90.0));
    (sensors[2].value, sensors[2].limit) = (Ok(100.0), Err(None));
    assert_eq!(near(&frame, Device::Gpu), Some(85.0 / 90.0));
    assert_eq!(frame.hottest()[Device::Gpu.index()], Some(100.0));
}

#[test]
fn each_gpu_reads_its_own_temperature_and_vram() {
    let mut frame = sampled(DESKTOP);
    let [igpu, dgpu] = &mut frame.gpus.list[..] else {
        panic!("the desktop's two GPUs");
    };
    // Each GPU has its own, and the whole of the GPUs' is the higher.
    for (gpu, celsius, limit) in [(&mut *igpu, 50.0, 100.0), (&mut *dgpu, 80.0, 200.0)] {
        let sensors = &mut gpu.values.temperatures;
        sensors.truncate(1);
        (sensors[0].value, sensors[0].limit) = (Ok(celsius), Ok(limit));
    }
    (igpu.values.vram, dgpu.values.vram) = (Ok((1, 4)), Err(None));
    assert_eq!(igpu.values.hottest(), Some(50.0));
    assert_eq!(dgpu.values.hottest(), Some(80.0));
    assert_eq!(igpu.values.nearest_limit(), Some(0.5));
    assert_eq!(dgpu.values.nearest_limit(), Some(0.4));
    assert_eq!(igpu.values.vram_percent(), Some(25.0));
    assert_eq!(dgpu.values.vram_percent(), None, "none reported");
    assert_eq!(frame.hottest()[Device::Gpu.index()], Some(80.0));
    assert_eq!(frame.nearest_limit()[Device::Gpu.index()], Some(0.5));

    // A size of nothing has no share, and a GPU with no sensor no
    // temperature.
    let gpu = &mut frame.gpus.list[0].values;
    gpu.vram = Ok((0, 0));
    gpu.temperatures.clear();
    assert_eq!(gpu.vram_percent(), None);
    assert_eq!((gpu.hottest(), gpu.nearest_limit()), (None, None));
}
