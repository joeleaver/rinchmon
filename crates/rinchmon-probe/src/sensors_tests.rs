use std::io::ErrorKind;
use std::time::Instant;

use super::*;
use crate::gpu::GpuReader;
use crate::hwmon::{ValueFile, parse_input_name};
use crate::test_support::{desktop, intel_desktop, scratch, write};

const A_DIRECTORY: Unavailable = Unavailable::Unreadable(ErrorKind::IsADirectory);

fn sensor(chip: &HwmonChip, kind: SensorKind, index: u32) -> &Sensor {
    find(chip.sensors().unwrap(), kind, index)
}

fn find(sensors: &[Sensor], kind: SensorKind, index: u32) -> &Sensor {
    sensors
        .iter()
        .find(|s| s.kind == kind && s.index == index)
        .unwrap()
}

/// The sensors of the desktop's GPU whose hwmon chip is `chip`, as the GPU
/// reader reads them: a GPU's chip is left to it.
fn gpu_sensors(reader: &mut GpuReader, chip: &str) -> Vec<Sensor> {
    let gpus = reader.sample(Instant::now()).unwrap();
    let gpu = gpus.iter().find(|gpu| gpu.hwmon_chip() == Some(chip));
    gpu.unwrap().sensors().unwrap().to_vec()
}

fn value(sensor: &Sensor) -> f64 {
    sensor.value().unwrap().unwrap()
}

#[test]
fn reads_real_hwmon_chips() {
    let mut reader = SensorsReader::new(&desktop());
    let chips = reader.sample().unwrap();
    let ids: Vec<_> = chips.iter().map(HwmonChip::id).collect();
    assert_eq!(
        ids,
        [
            "hwmon0", "hwmon1", "hwmon2", "hwmon3", "hwmon4", "hwmon5", "hwmon6", "hwmon7"
        ]
    );

    for chip in chips {
        assert_eq!(chip.is_suspended(), Ok(false), "{}", chip.id());
        assert!(matches!(chip.name(), Some(Ok(_))), "{}", chip.id());
        // The amdgpu chips are on display controllers: left to the GPU
        // reader, unread here.
        let read = !chip.parent().is_display();
        assert_eq!(read, !["hwmon6", "hwmon7"].contains(&chip.id()));
        for sensor in chip.sensors().unwrap() {
            assert_eq!(matches!(sensor.raw, Some(Ok(_))), read, "{sensor:?}");
            assert!(!matches!(sensor.label, Some(Err(_))), "{sensor:?}");
        }
    }

    let cpu = &chips[2];
    assert_eq!(cpu.name(), Some(Ok("k10temp")));
    let labels: Vec<_> = cpu
        .sensors()
        .unwrap()
        .iter()
        .map(|s| s.label.clone())
        .collect();
    assert_eq!(
        labels,
        [
            Some(Ok("Tctl".to_owned())),
            Some(Ok("Tccd1".to_owned())),
            Some(Ok("Tccd2".to_owned()))
        ]
    );
    let tctl = sensor(cpu, SensorKind::Temperature, 1);
    assert_eq!(tctl.raw, Some(Ok(76_250)));
    assert!((value(tctl) - 76.25).abs() < 1e-9);

    let memory = &chips[3];
    assert_eq!(memory.name(), Some(Ok("spd5118")));
    assert_eq!(memory.sensors().unwrap().len(), 1);
    assert_eq!(
        memory.sensors().unwrap()[0].label,
        None,
        "spd5118 gives no label"
    );

    assert_eq!(chips[5].name(), Some(Ok("asus")));
    assert_eq!(chips[5].sensors(), Ok(&[][..]), "a chip with only controls");
}

#[test]
fn a_gpu_chip_has_every_kind_in_order() {
    let mut reader = SensorsReader::new(&desktop());
    let gpu = &reader.sample().unwrap()[6];
    assert_eq!(gpu.name(), Some(Ok("amdgpu")));
    let kinds: Vec<_> = gpu
        .sensors()
        .unwrap()
        .iter()
        .map(|s| (s.kind, s.index))
        .collect();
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
    // Its values, as the GPU reader reads them.
    let sensors = gpu_sensors(&mut GpuReader::new(&desktop()), "hwmon6");
    let power = find(&sensors, SensorKind::Power, 1);
    assert_eq!(power.label, Some(Ok("PPT".to_owned())));
    // The drm copy of the chip was captured a moment after the class
    // copy, at 11 W.
    assert!((value(power) - 11.0).abs() < 1e-9, "from power1_average");
    let voltage = find(&sensors, SensorKind::Voltage, 0);
    assert!((value(voltage) - 0.039).abs() < 1e-9);
    let mclk = find(&sensors, SensorKind::Frequency, 2);
    assert_eq!(mclk.label, Some(Ok("mclk".to_owned())));
    assert!((value(mclk) - 96e6).abs() < 1e-3);
}

/// Writes `files` (path, contents) under a fresh `sys/class/hwmon`, and a
/// reader of it.
pub(super) fn hwmon_tree(files: &[(&str, &str)]) -> (tempfile::TempDir, SensorsReader) {
    let (root, source) = scratch();
    for (path, contents) in files {
        write(&root, &format!("sys/class/hwmon/{path}"), contents);
    }
    (root, SensorsReader::new(&source))
}

#[test]
fn a_suspended_chip_is_not_read() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/name", "amdgpu\n"),
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/device/power/runtime_status", "suspended\n"),
    ]);
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].is_suspended(), Ok(true));
    assert_eq!(chips[0].sensors().unwrap()[0].raw, None, "not read");

    write(
        &root,
        "sys/class/hwmon/hwmon0/device/power/runtime_status",
        "active\n",
    );
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].is_suspended(), Ok(false));
    assert_eq!(chips[0].sensors().unwrap()[0].raw, Some(Ok(40_000)));
}

#[test]
fn a_chip_that_cannot_say_whether_it_sleeps_is_left_alone() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/device/power/runtime_status/x", ""),
    ]);
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].is_suspended(), Err(A_DIRECTORY));
    assert_eq!(chips[0].sensors().unwrap()[0].raw, None, "not read");
}

#[test]
fn an_input_that_vanishes_is_unavailable() {
    let (root, mut reader) = hwmon_tree(&[("hwmon0/temp1_input", "-5000\n")]);
    let temp = &reader.sample().unwrap()[0].sensors().unwrap()[0];
    assert!((value(temp) + 5.0).abs() < 1e-9, "below zero");
    std::fs::remove_file(root.path().join("sys/class/hwmon/hwmon0/temp1_input")).unwrap();
    let chips = reader.sample().unwrap();
    assert_eq!(chips[0].name(), None);
    assert_eq!(
        chips[0].sensors().unwrap()[0].raw,
        Some(Err(Unavailable::Unreadable(ErrorKind::NotFound))),
        "an input found when the chip was described must be there"
    );
}

#[test]
fn a_garbled_input_is_unavailable_and_the_rest_are_read() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/fan1_input", "fast\n"),
        ("hwmon0/fan2_input", "1200\n"),
        ("hwmon1/temp1_input", "40000\n"),
    ]);
    let chips = reader.sample().unwrap();
    let fans = chips[0].sensors().unwrap();
    assert_eq!(fans[0].raw, Some(Err(Unavailable::Malformed { line: 1 })));
    assert_eq!(
        fans[0].value(),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
    assert_eq!(fans[1].raw, Some(Ok(1_200)));
    assert_eq!(chips[1].sensors().unwrap()[0].raw, Some(Ok(40_000)));

    write(&root, "sys/class/hwmon/hwmon0/fan1_input", "900\n");
    let fans = reader.sample().unwrap()[0].sensors().unwrap();
    assert_eq!(fans[0].raw, Some(Ok(900)), "mended, it reads again");
}

#[test]
fn a_chip_that_cannot_be_listed_is_unavailable_and_the_rest_are_read() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0", "not a directory\n"),
        ("hwmon1/temp1_input", "40000\n"),
    ]);
    let chips = reader.sample().unwrap();
    assert_eq!(
        chips[0].sensors(),
        Err(Unavailable::Unreadable(ErrorKind::NotADirectory))
    );
    assert_eq!(chips[1].sensors().unwrap()[0].raw, Some(Ok(40_000)));
}

#[test]
fn an_unreadable_label_or_name_is_unavailable_and_the_input_still_read() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/temp1_label/x", ""),
        ("hwmon0/name/x", ""),
    ]);
    let chip = &reader.sample().unwrap()[0];
    assert_eq!(chip.name(), Some(Err(A_DIRECTORY)));
    let temp = &chip.sensors().unwrap()[0];
    assert_eq!(temp.label, Some(Err(A_DIRECTORY)));
    assert_eq!(temp.raw, Some(Ok(40_000)), "still read");
}

#[test]
fn rescan_finds_a_new_chip() {
    let (root, mut reader) = hwmon_tree(&[("hwmon0/temp1_input", "1000\n")]);
    assert_eq!(reader.sample().unwrap().len(), 1);
    write(&root, "sys/class/hwmon/hwmon1/in0_input", "1200\n");
    assert_eq!(reader.sample().unwrap().len(), 1, "kept until a rescan");
    reader.rescan().unwrap();
    assert_eq!(reader.sample().unwrap().len(), 2);
}

#[test]
fn no_hwmon_class_means_no_chips() {
    let (_root, mut reader) = hwmon_tree(&[]);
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
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/power1_average", "2000000\n"),
        ("hwmon0/power1_input", "3000000\n"),
    ]);
    let sensors = reader.sample().unwrap()[0].sensors().unwrap();
    assert_eq!(sensors.len(), 1);
    assert_eq!(sensors[0].raw, Some(Ok(3_000_000)));
}

/// Each temperature's limit on chip `index` of the capture machine.
fn temperature_limits(chips: &[HwmonChip], index: usize) -> Vec<Option<(LimitKind, f64)>> {
    limits_of(chips[index].sensors().unwrap())
}

fn limits_of(sensors: &[Sensor]) -> Vec<Option<(LimitKind, f64)>> {
    sensors
        .iter()
        .filter(|s| s.kind == SensorKind::Temperature)
        .map(|s| Some((s.limit?.kind, s.limit_value()?.unwrap())))
        .collect()
}

#[test]
fn real_chips_report_their_own_limits() {
    let mut reader = SensorsReader::new(&desktop());
    let chips = reader.sample().unwrap();
    let critical = |degrees| Some((LimitKind::Critical, degrees));
    assert_eq!(
        temperature_limits(chips, 0),
        [critical(92.85), None, None],
        "NVMe: the composite's critical limit; the other sensors' maximum is \
         the drive's 'unset', 65 261.85 °C"
    );
    assert_eq!(temperature_limits(chips, 1), [critical(81.85), None]);
    assert_eq!(
        temperature_limits(chips, 2),
        [None, None, None],
        "k10temp reports no limit"
    );
    assert_eq!(
        temperature_limits(chips, 3),
        [critical(85.0)],
        "spd5118: its critical limit, not its 55 °C maximum"
    );
    assert_eq!(temperature_limits(chips, 4), [critical(85.0)]);
    // The GPUs' chips, as the GPU reader reads them.
    let mut gpus = GpuReader::new(&desktop());
    let discrete = gpu_sensors(&mut gpus, "hwmon6");
    assert_eq!(
        limits_of(&discrete),
        [critical(110.0), critical(110.0), critical(108.0)],
        "amdgpu: edge, junction, mem"
    );
    assert_eq!(
        limits_of(&gpu_sensors(&mut gpus, "hwmon7")),
        [None],
        "the integrated GPU"
    );

    let fan = find(&discrete, SensorKind::Fan, 1);
    assert_eq!(
        fan.limit,
        Some(SensorLimit {
            kind: LimitKind::Max,
            raw: Some(Ok(6_000))
        }),
        "a fan's top speed"
    );
    assert_eq!(fan.limit_value(), Some(Ok(6_000.0)));
    assert_eq!(find(&discrete, SensorKind::Power, 1).limit, None);
}

#[test]
fn a_maximum_stands_in_for_a_missing_critical_limit() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/temp1_max", "70000\n"),
        ("hwmon0/temp2_input", "40000\n"),
        ("hwmon0/temp2_crit_hyst", "95000\n"),
        ("hwmon0/temp2_emergency", "105000\n"),
    ]);
    let chip = &reader.sample().unwrap()[0];
    let one = sensor(chip, SensorKind::Temperature, 1);
    assert_eq!(one.limit.unwrap().kind, LimitKind::Max);
    assert_eq!(one.limit_value(), Some(Ok(70.0)));
    assert_eq!(
        sensor(chip, SensorKind::Temperature, 2).limit,
        None,
        "no `_crit` or `_max`: nothing is guessed from its other limits"
    );
}

#[test]
fn limits_wait_for_an_awake_chip_and_are_read_once() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/temp1_crit", "100000\n"),
        ("hwmon0/device/power/runtime_status", "suspended\n"),
    ]);
    let chip = &reader.sample().unwrap()[0];
    let limit = sensor(chip, SensorKind::Temperature, 1).limit.unwrap();
    assert_eq!(limit.kind, LimitKind::Critical);
    assert_eq!(limit.raw, None, "not read while the chip sleeps");

    write(
        &root,
        "sys/class/hwmon/hwmon0/device/power/runtime_status",
        "active\n",
    );
    let chip = &reader.sample().unwrap()[0];
    let temp = sensor(chip, SensorKind::Temperature, 1);
    assert_eq!(temp.limit_value(), Some(Ok(100.0)));

    write(&root, "sys/class/hwmon/hwmon0/temp1_crit", "90000\n");
    let chip = &reader.sample().unwrap()[0];
    assert_eq!(
        sensor(chip, SensorKind::Temperature, 1).limit_value(),
        Some(Ok(100.0)),
        "kept until the next rescan"
    );
    reader.rescan().unwrap();
    let chip = &reader.sample().unwrap()[0];
    assert_eq!(
        sensor(chip, SensorKind::Temperature, 1).limit_value(),
        Some(Ok(90.0))
    );
}

#[test]
fn an_unreadable_limit_is_unavailable_and_tried_again() {
    let (root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/temp1_crit", "hot\n"),
    ]);
    let chip = &reader.sample().unwrap()[0];
    let temp = sensor(chip, SensorKind::Temperature, 1);
    assert_eq!(temp.raw, Some(Ok(40_000)), "the reading is read as usual");
    assert_eq!(
        temp.limit_value(),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );

    write(&root, "sys/class/hwmon/hwmon0/temp1_crit", "95000\n");
    let chip = &reader.sample().unwrap()[0];
    assert_eq!(
        sensor(chip, SensorKind::Temperature, 1).limit_value(),
        Some(Ok(95.0))
    );
}

#[test]
fn chips_of_another_machine_report_their_own_limits() {
    let mut reader = SensorsReader::new(&intel_desktop());
    let chips = reader.sample().unwrap();
    let names: Vec<_> = chips.iter().map(|c| c.name().unwrap().unwrap()).collect();
    assert_eq!(names, ["coretemp", "nct6798", "i915", "drivetemp"]);
    assert_eq!(
        temperature_limits(chips, 0),
        [Some((LimitKind::Critical, 100.0))]
    );
    assert_eq!(
        temperature_limits(chips, 1),
        [Some((LimitKind::Max, 80.0))],
        "no temp1_crit: its maximum"
    );
    assert_eq!(
        sensor(&chips[1], SensorKind::Fan, 1).limit,
        None,
        "fan1_min is not a limit"
    );
    let i915 = chips[2].sensors().unwrap();
    assert_eq!(i915.len(), 1, "in0 only: energy1 is not a reading");
    assert_eq!(i915[0].limit, None);
    assert_eq!(
        temperature_limits(chips, 3),
        [Some((LimitKind::Critical, 70.0))],
        "drivetemp: its critical limit, not temp1_lcrit or its maximum"
    );
}

#[test]
fn an_unset_limit_gives_way_to_the_next_or_to_none() {
    let (_root, mut reader) = hwmon_tree(&[
        ("hwmon0/temp1_input", "40000\n"),
        ("hwmon0/temp1_crit", "65261850\n"),
        ("hwmon0/temp1_max", "70000\n"),
        ("hwmon0/temp2_input", "40000\n"),
        ("hwmon0/temp2_max", "0\n"),
        ("hwmon0/fan1_input", "900\n"),
        ("hwmon0/fan1_max", "0\n"),
    ]);
    let chip = &reader.sample().unwrap()[0];
    let one = sensor(chip, SensorKind::Temperature, 1).limit.unwrap();
    assert_eq!(
        (one.kind, one.raw),
        (LimitKind::Max, Some(Ok(70_000))),
        "NVM Express's unset critical limit: its maximum"
    );
    assert_eq!(
        sensor(chip, SensorKind::Temperature, 2).limit,
        None,
        "a Super I/O chip's unset 0 °C maximum"
    );
    assert_eq!(
        sensor(chip, SensorKind::Fan, 1).limit_value(),
        Some(Ok(0.0)),
        "only temperatures have an unset value"
    );
    let chip = &reader.sample().unwrap()[0];
    assert_eq!(sensor(chip, SensorKind::Temperature, 2).limit, None);
}

/// Which device each chip is on.
#[path = "sensors_parent_tests.rs"]
mod parent;
