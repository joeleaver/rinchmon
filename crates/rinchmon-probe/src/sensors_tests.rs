use std::path::Path;

use super::*;
use crate::hwmon::{ValueFile, parse_input_name};

fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn sensor(chip: &HwmonChip, kind: SensorKind, index: u32) -> &Sensor {
    chip.sensors()
        .iter()
        .find(|s| s.kind == kind && s.index == index)
        .unwrap()
}

#[test]
fn reads_real_hwmon_chips() {
    let mut reader = SensorsReader::new(&fixture("desktop-32-threads"));
    let chips = reader.sample().unwrap();
    let ids: Vec<_> = chips.iter().map(HwmonChip::id).collect();
    assert_eq!(
        ids,
        [
            "hwmon0", "hwmon1", "hwmon2", "hwmon3", "hwmon4", "hwmon5", "hwmon6", "hwmon7"
        ]
    );

    let cpu = &chips[2];
    assert_eq!(cpu.name(), Some("k10temp"));
    let labels: Vec<_> = cpu.sensors().iter().map(|s| s.label.as_deref()).collect();
    assert_eq!(labels, [Some("Tctl"), Some("Tccd1"), Some("Tccd2")]);
    let tctl = sensor(cpu, SensorKind::Temperature, 1);
    assert_eq!(tctl.raw, Some(76_250));
    assert!((tctl.value().unwrap() - 76.25).abs() < 1e-9);

    let memory = &chips[3];
    assert_eq!(memory.name(), Some("spd5118"));
    assert_eq!(memory.sensors().len(), 1);
    assert_eq!(memory.sensors()[0].label, None, "spd5118 gives no label");

    assert_eq!(chips[5].name(), Some("asus"));
    assert!(chips[5].sensors().is_empty(), "a chip with only controls");
}

#[test]
fn a_gpu_chip_has_every_kind_in_order() {
    let mut reader = SensorsReader::new(&fixture("desktop-32-threads"));
    let gpu = &reader.sample().unwrap()[6];
    assert_eq!(gpu.name(), Some("amdgpu"));
    let kinds: Vec<_> = gpu.sensors().iter().map(|s| (s.kind, s.index)).collect();
    assert_eq!(
        kinds,
        [
            (SensorKind::Temperature, 1),
            (SensorKind::Temperature, 2),
            (SensorKind::Temperature, 3),
            (SensorKind::Fan, 1),
            (SensorKind::Voltage, 0),
            (SensorKind::Power, 1),
            (SensorKind::Frequency, 1),
            (SensorKind::Frequency, 2),
        ]
    );
    let power = sensor(gpu, SensorKind::Power, 1);
    assert_eq!(power.label.as_deref(), Some("PPT"));
    assert!(
        (power.value().unwrap() - 17.0).abs() < 1e-9,
        "from power1_average"
    );
    let voltage = sensor(gpu, SensorKind::Voltage, 0);
    assert!((voltage.value().unwrap() - 0.039).abs() < 1e-9);
    let mclk = sensor(gpu, SensorKind::Frequency, 2);
    assert_eq!(mclk.label.as_deref(), Some("mclk"));
    assert!((mclk.value().unwrap() - 96e6).abs() < 1e-3);
}

/// Writes `files` (path, contents) under a fresh `sys/class/hwmon`.
fn hwmon_tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in files {
        let path = root.path().join("sys/class/hwmon").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

#[test]
fn a_suspended_chip_is_not_read() {
    let root = hwmon_tree(&[
        ("hwmon0/name", "amdgpu\n"),
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/device/power/runtime_status", "suspended\n"),
    ]);
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].sensors()[0].raw, None);

    std::fs::write(
        root.path()
            .join("sys/class/hwmon/hwmon0/device/power/runtime_status"),
        "active\n",
    )
    .unwrap();
    assert_eq!(reader.sample().unwrap()[0].sensors()[0].raw, Some(40_000));
}

#[test]
fn an_input_that_vanishes_has_no_value() {
    let root = hwmon_tree(&[("hwmon0/temp1_input", "-5000\n")]);
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    let temp = &reader.sample().unwrap()[0].sensors()[0];
    assert!((temp.value().unwrap() + 5.0).abs() < 1e-9, "below zero");
    std::fs::remove_file(root.path().join("sys/class/hwmon/hwmon0/temp1_input")).unwrap();
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].name(), None);
    assert_eq!(chips[0].sensors()[0].raw, None);
}

#[test]
fn a_garbled_input_is_an_error() {
    let root = hwmon_tree(&[("hwmon0/fan1_input", "fast\n")]);
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    assert!(matches!(reader.sample(), Err(ProbeError::Parse { .. })));
}

#[test]
fn rescan_finds_a_new_chip() {
    let root = hwmon_tree(&[("hwmon0/temp1_input", "1000\n")]);
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap().len(), 1);
    let new = root.path().join("sys/class/hwmon/hwmon1");
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(new.join("in0_input"), "1200\n").unwrap();
    assert_eq!(reader.sample().unwrap().len(), 1, "kept until a rescan");
    reader.rescan().unwrap();
    assert_eq!(reader.sample().unwrap().len(), 2);
}

#[test]
fn no_hwmon_class_means_no_chips() {
    let root = tempfile::tempdir().unwrap();
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    assert!(reader.sample().unwrap().is_empty());
}

#[test]
fn input_names_are_recognised() {
    assert_eq!(
        parse_input_name("temp12_input"),
        Some((SensorKind::Temperature, 12, ValueFile::Input))
    );
    assert_eq!(
        parse_input_name("power1_average"),
        Some((SensorKind::Power, 1, ValueFile::Average))
    );
    assert_eq!(
        parse_input_name("in0_input"),
        Some((SensorKind::Voltage, 0, ValueFile::Input))
    );
    for other in [
        "temp1_label",
        "temp1_crit",
        "pwm1",
        "curr1_input",
        "temp_input",
        "tempx1_input",
        "temp1a_input",
        "name",
        "power1_cap",
    ] {
        assert_eq!(parse_input_name(other), None, "{other}");
    }
}

#[test]
fn a_reading_now_wins_over_an_average() {
    let root = hwmon_tree(&[
        ("hwmon0/power1_average", "2000000\n"),
        ("hwmon0/power1_input", "3000000\n"),
    ]);
    let mut reader = SensorsReader::new(&Source::at(root.path()));
    let sensors = reader.sample().unwrap()[0].sensors();
    assert_eq!(sensors.len(), 1);
    assert_eq!(sensors[0].raw, Some(3_000_000));
}
