use std::io::ErrorKind;

use super::*;
use crate::sensors::{ChipParent, SensorsReader};
use crate::test_support::{scratch, write};

/// Writes a zone's `type`, `temp` and trip points under `dir`.
fn zone(dir: &tempfile::TempDir, id: &str, kind: &str, temp: &str, trips: &[(&str, &str)]) {
    let at = format!("sys/class/thermal/{id}");
    write(dir, &format!("{at}/type"), &format!("{kind}\n"));
    write(dir, &format!("{at}/temp"), &format!("{temp}\n"));
    for (number, (kind, temp)) in trips.iter().enumerate() {
        write(
            dir,
            &format!("{at}/trip_point_{number}_type"),
            &format!("{kind}\n"),
        );
        write(
            dir,
            &format!("{at}/trip_point_{number}_temp"),
            &format!("{temp}\n"),
        );
    }
}

#[test]
fn zones_are_read_with_their_type_temperature_and_critical_trip() {
    let (dir, source) = scratch();
    zone(
        &dir,
        "thermal_zone0",
        "cpu-thermal",
        "48312",
        &[("passive", "75000"), ("critical", "90000")],
    );
    zone(
        &dir,
        "thermal_zone1",
        "gpu-thermal",
        "41000",
        &[("hot", "80000")],
    );
    write(
        &dir,
        "sys/class/thermal/cooling_device0/type",
        "cpufreq-cpu0\n",
    );
    let mut reader = ThermalReader::new(&source);
    let zones = reader.sample().unwrap();

    assert_eq!(zones.len(), 2, "cooling devices are not zones");
    assert_eq!(zones[0].id(), "thermal_zone0");
    assert_eq!(zones[0].kind(), Ok("cpu-thermal"));
    assert!(!zones[0].in_hwmon());
    let sensor = zones[0].sensor();
    assert_eq!(sensor.kind, SensorKind::Temperature);
    assert_eq!(sensor.label, Some(Ok("cpu-thermal".to_owned())));
    assert_eq!(sensor.value(), Some(Ok(48.312)));
    assert_eq!(
        sensor.limit,
        Some(SensorLimit {
            kind: LimitKind::Critical,
            raw: Some(Ok(90_000)),
        })
    );
    assert_eq!(sensor.limit_value(), Some(Ok(90.0)));
    assert_eq!(
        zones[1].sensor().limit,
        None,
        "only a critical trip is a limit"
    );
}

#[test]
fn an_unset_critical_trip_is_no_limit() {
    let (dir, source) = scratch();
    zone(
        &dir,
        "thermal_zone0",
        "soc-thermal",
        "50000",
        &[("critical", "-274000")],
    );
    let mut reader = ThermalReader::new(&source);
    assert_eq!(reader.sample().unwrap()[0].sensor().limit, None);
}

#[test]
fn every_zone_of_a_type_with_a_hwmon_device_is_in_hwmon() {
    // The thermal core makes one hwmon device for both `cpu-thermal`
    // zones, a child of the first; `x86_pkg_temp` asks for none.
    let (dir, source) = scratch();
    zone(&dir, "thermal_zone0", "cpu-thermal", "40000", &[]);
    zone(&dir, "thermal_zone1", "cpu-thermal", "41000", &[]);
    zone(&dir, "thermal_zone2", "x86_pkg_temp", "42000", &[]);
    write(
        &dir,
        "sys/class/thermal/thermal_zone0/hwmon3/name",
        "cpu_thermal\n",
    );
    let mut reader = ThermalReader::new(&source);
    let in_hwmon: Vec<_> = reader
        .sample()
        .unwrap()
        .iter()
        .map(ThermalZone::in_hwmon)
        .collect();
    assert_eq!(in_hwmon, [true, true, false]);
    let raws: Vec<_> = reader
        .sample()
        .unwrap()
        .iter()
        .map(|zone| zone.sensor().raw.is_some())
        .collect();
    assert_eq!(raws, [false, false, true], "its chip reads a zone in hwmon");
}

/// Writes the bytes of a device-tree property file under `dir`.
fn property(dir: &tempfile::TempDir, path: &str, cells: &[u32]) {
    let path = dir.path().join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes: Vec<u8> = cells.iter().flat_map(|cell| cell.to_be_bytes()).collect();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_zone_of_a_hwmon_chip_s_own_sensor_is_in_hwmon() {
    // An lm75 asks the hwmon core for a zone of its input: the device
    // tree's `board-thermal` names the lm75's node (phandle 7) as its
    // sensor, and the hwmon chip's `of_node` is that node. `cpu-thermal`'s
    // sensor (phandle 9, with one specifier cell) is no hwmon chip's.
    let (dir, source) = scratch();
    zone(&dir, "thermal_zone0", "cpu-thermal", "50000", &[]);
    zone(&dir, "thermal_zone1", "board-thermal", "35000", &[]);
    let tree = "sys/firmware/devicetree/base";
    property(&dir, &format!("{tree}/i2c@1000/temp@48/phandle"), &[7]);
    property(&dir, &format!("{tree}/tsadc@2000/phandle"), &[9]);
    property(
        &dir,
        &format!("{tree}/thermal-zones/board-thermal/thermal-sensors"),
        &[7],
    );
    property(
        &dir,
        &format!("{tree}/thermal-zones/cpu-thermal/thermal-sensors"),
        &[9, 0],
    );
    write(&dir, "sys/class/hwmon/hwmon2/name", "lm75\n");
    std::os::unix::fs::symlink(
        dir.path().join(format!("{tree}/i2c@1000/temp@48")),
        dir.path().join("sys/class/hwmon/hwmon2/of_node"),
    )
    .unwrap();
    // A chip with no node of its own, as on a system without a device tree.
    write(&dir, "sys/class/hwmon/hwmon0/name", "k10temp\n");
    let mut reader = ThermalReader::new(&source);
    let in_hwmon: Vec<_> = reader
        .sample()
        .unwrap()
        .iter()
        .map(ThermalZone::in_hwmon)
        .collect();
    assert_eq!(in_hwmon, [false, true]);
}

#[test]
fn a_short_device_tree_property_names_no_node() {
    let (dir, source) = scratch();
    zone(&dir, "thermal_zone0", "board-thermal", "35000", &[]);
    let tree = "sys/firmware/devicetree/base";
    write(
        &dir,
        &format!("{tree}/thermal-zones/board-thermal/thermal-sensors"),
        "",
    );
    write(&dir, "sys/class/hwmon/hwmon2/of_node/phandle", "");
    let mut reader = ThermalReader::new(&source);
    assert!(!reader.sample().unwrap()[0].in_hwmon());
}

#[test]
fn a_zone_that_cannot_be_read_is_unavailable() {
    let (dir, source) = scratch();
    zone(&dir, "thermal_zone0", "acpitz", "hot", &[]);
    std::fs::create_dir_all(dir.path().join("sys/class/thermal/thermal_zone1")).unwrap();
    let mut reader = ThermalReader::new(&source);
    let zones = reader.sample().unwrap();
    assert_eq!(
        zones[0].sensor().raw,
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
    assert_eq!(
        zones[1].sensor().raw,
        Some(Err(Unavailable::Unreadable(ErrorKind::NotFound)))
    );
    assert!(zones[1].kind().is_err(), "a zone must have a type");
    assert!(!zones[1].in_hwmon());
}

#[test]
fn without_the_thermal_framework_there_are_no_zones() {
    let (_dir, source) = scratch();
    let mut reader = ThermalReader::new(&source);
    assert!(reader.sample().unwrap().is_empty());
}

#[test]
fn a_rescan_finds_zones_that_came() {
    let (dir, source) = scratch();
    let mut reader = ThermalReader::new(&source);
    assert!(reader.sample().unwrap().is_empty());
    zone(&dir, "thermal_zone0", "cpu-thermal", "40000", &[]);
    assert!(reader.sample().unwrap().is_empty(), "kept until a rescan");
    reader.rescan().unwrap();
    assert_eq!(reader.sample().unwrap().len(), 1);
}

#[test]
fn a_hwmon_chip_of_a_zone_names_the_zone_type() {
    let (dir, source) = scratch();
    zone(&dir, "thermal_zone0", "cpu-thermal", "40000", &[]);
    write(&dir, "sys/class/hwmon/hwmon0/name", "cpu_thermal\n");
    write(&dir, "sys/class/hwmon/hwmon0/temp1_input", "40000\n");
    let class = dir.path().join("sys/class");
    std::os::unix::fs::symlink(
        class.join("thermal/thermal_zone0"),
        class.join("hwmon/hwmon0/device"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        class.join("thermal"),
        class.join("thermal/thermal_zone0/subsystem"),
    )
    .unwrap();
    let mut reader = SensorsReader::new(&source);
    assert_eq!(
        reader.sample().unwrap()[0].parent(),
        &ChipParent::ThermalZone {
            kind: Some("cpu-thermal".to_owned())
        }
    );
}
