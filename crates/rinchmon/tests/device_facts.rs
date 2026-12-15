//! The device facts in the window: link speeds on the Network card, GPU
//! names and power limits on their cards, and each sensor's bar against its
//! own limit, with drives' sensors named after their disks.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// A copy of the desktop with a SATA disk's `drivetemp` chip added, at
/// 66 °C against its own critical limit of 70 °C.
fn with_a_hot_disk() -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(DESKTOP), machine.path())?;
    let chip = machine.path().join("sys/class/hwmon/hwmon8");
    std::fs::create_dir_all(chip.join("device/block/sda/queue"))?;
    std::fs::write(chip.join("name"), "drivetemp\n")?;
    std::fs::write(chip.join("temp1_input"), "66000\n")?;
    std::fs::write(chip.join("temp1_crit"), "70000\n")?;
    std::fs::write(chip.join("device/type"), "0\n")?;
    std::fs::write(chip.join("device/block/sda/queue/rotational"), "1\n")?;
    std::os::unix::fs::symlink("../../../../../bus/scsi", chip.join("device/subsystem"))?;
    Ok(machine)
}

/// A copy of the desktop whose discrete GPU's edge sensor reads 100 °C, of
/// its own critical limit of 110 °C.
fn with_a_hot_gpu() -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(DESKTOP), machine.path())?;
    for chip in [
        "sys/class/drm/card1/device/hwmon/hwmon6",
        "sys/class/hwmon/hwmon6",
    ] {
        std::fs::write(machine.path().join(chip).join("temp1_input"), "100000\n")?;
    }
    Ok(machine)
}

/// The window on `machine`, once it has drawn its temperature rows and its
/// GPU cards' names.
fn mounted(machine: &str) -> TestApp {
    let mut app = mount(machine);
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "temperature rows and GPU names", |app| {
        !app.query_all(".rinchmon-temp-row").is_empty()
            && texts(app, "[data-area=gpu] .rinchmon-panel-sub")
                .iter()
                .all(|name| !name.starts_with("amdgpu"))
    });
    app
}

/// Each temperature row's name and level.
fn rows(app: &TestApp) -> Vec<(String, Option<String>)> {
    texts(app, ".rinchmon-temp-name")
        .into_iter()
        .zip(attributes(app, ".rinchmon-temp-row", "data-level"))
        .collect()
}

/// The level of the row named `name`.
fn level_of(rows: &[(String, Option<String>)], name: &str) -> String {
    rows.iter()
        .find(|(row, _)| row == name)
        .and_then(|(_, level)| level.clone())
        .unwrap_or_else(|| panic!("no row {name}: {rows:?}"))
}

#[test]
fn drives_are_listed_by_disk_and_only_a_sensor_with_a_limit_has_a_level() {
    let machine = with_a_hot_disk().expect("the machine");
    let app = mounted(&machine.path().to_string_lossy());
    let titles = texts(&app, ".rinchmon-temp-device");
    assert_eq!(
        titles.iter().filter(|title| *title == "Drives").count(),
        1,
        "every drive under one heading: {titles:?}"
    );
    let rows = rows(&app);
    // A drive with several sensors names each; one with a single sensor is
    // its disk alone.
    for name in [
        "nvme0n1 · Composite",
        "nvme0n1 · Sensor 1",
        "nvme1n1 · Composite",
        "sda",
    ] {
        assert!(rows.iter().any(|(row, _)| row == name), "{name}: {rows:?}");
    }
    // 66 of 70 °C is above 90 %: hot.
    assert_eq!(level_of(&rows, "sda"), "hot");
    // An NVMe drive's composite sensor, well under its own limit.
    assert_eq!(level_of(&rows, "nvme0n1 · Composite"), "ok");
    // k10temp reports no limit: no bar and no level, never a guessed one.
    assert_eq!(level_of(&rows, "Tctl"), "none");
    let bars = attributes(&app, ".rinchmon-temp-bar", "style");
    let names = texts(&app, ".rinchmon-temp-name");
    let bar_of = |name: &str| {
        let at = names.iter().position(|row| row == name).expect(name);
        bars[at].clone()
    };
    assert_eq!(bar_of("Tctl").as_deref(), Some("visibility: hidden"));
    assert_ne!(bar_of("sda").as_deref(), Some("visibility: hidden"));
}

#[test]
fn gpus_are_named_and_a_power_meter_shows_only_against_a_known_limit() {
    let app = mounted(DESKTOP);
    assert_eq!(
        texts(&app, "[data-area=gpu] .rinchmon-panel-sub"),
        [
            "Granite Ridge [Radeon Graphics]",
            "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]"
        ]
    );
    assert_eq!(
        attributes(&app, "[data-area=gpu] .rinchmon-panel-sub", "title"),
        [
            Some("amdgpu, 1002:13C0".to_owned()),
            Some("amdgpu, 1002:7550".to_owned())
        ],
        "the driver and PCI id, under the name"
    );
    // Each card's power meter. The integrated GPU reports no power cap, so
    // its meter has no bar; the discrete one's does.
    let tracks = attributes(&app, ".rinchmon-gpu-power .rinchmon-meter-track", "style");
    assert_eq!(tracks.len(), 2, "{tracks:?}");
    assert_eq!(tracks[0].as_deref(), Some("display: none"));
    assert_ne!(tracks[1].as_deref(), Some("display: none"));
    let power = texts(&app, ".rinchmon-gpu-power .rinchmon-meter-value");
    assert!(power[1].ends_with(" of 317.0 W"), "{power:?}");
    assert!(!power[0].contains(" of "), "{power:?}");
    // Each one's clock, from its hwmon chip's `sclk`.
    assert_eq!(
        texts(&app, ".rinchmon-gpu-clock .rinchmon-meter-value"),
        ["600 MHz", "0 MHz"]
    );
    // Power has no level, however near its cap: a GPU at its cap is working
    // as meant.
    assert_eq!(
        attributes(&app, "[data-area=gpu] .rinchmon-gpu-power", "data-level"),
        [None, None]
    );
    // Each GPU's pair of dials names the GPU it stands for; the pair kept
    // for GPUs that could not be listed names none.
    let igpu = Some("card0: Granite Ridge [Radeon Graphics]".to_owned());
    let dgpu = Some("card1: Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]".to_owned());
    let dials = attributes(
        &app,
        "[data-target=gpu] .rinchmon-glance-body > div",
        "title",
    );
    assert_eq!(dials, [None, None, igpu.clone(), igpu, dgpu.clone(), dgpu]);
}

#[test]
fn an_interface_shows_its_link_speed_when_its_driver_reports_one() {
    let app = mounted(DESKTOP);
    let speeds = texts(&app, "[data-area=net] .rinchmon-link-speed");
    assert!(speeds.contains(&", 1 Gbit/s".to_owned()), "{speeds:?}");
    assert!(
        speeds.contains(&String::new()),
        "a link with none: {speeds:?}"
    );
}

#[test]
fn a_temperature_badge_has_a_level_only_from_a_sensors_own_limit() {
    let machine = with_a_hot_gpu().expect("the machine");
    let app = mounted(&machine.path().to_string_lossy());
    let badge = |target: &str| {
        attributes(
            &app,
            &format!("[data-target={target}] .rinchmon-subdial"),
            "data-level",
        )
    };
    // card1's 100 of 110 °C is above 90 %: its badge is hot, and card0's,
    // its own, is not.
    let gpus = badge("gpu");
    assert_eq!(gpus.len(), 2, "a badge on each GPU's busy dial: {gpus:?}");
    assert_eq!(gpus[1].as_deref(), Some("hot"));
    assert_ne!(gpus[0].as_deref(), Some("hot"));
    // k10temp reports no limit: the CPU's badge stays plain.
    assert_eq!(badge("cpu"), [Some("none".to_owned())]);
}
