use std::io::ErrorKind;
use std::time::Instant;

use super::discover::{is_card, uevent_value};
use super::*;
use crate::sensors::{LimitKind, SensorLimit};
use crate::test_support::{copy_fixture, desktop, intel_desktop, scratch, vm, write};

const A_DIRECTORY: Unavailable = Unavailable::Unreadable(ErrorKind::IsADirectory);
const MISSING: Unavailable = Unavailable::Unreadable(ErrorKind::NotFound);

fn labels<'a>(sensors: impl Iterator<Item = &'a Sensor>) -> Vec<Option<&'a str>> {
    sensors
        .map(|s| s.label.as_ref().map(|label| label.as_deref().unwrap()))
        .collect()
}

fn value(sensor: Option<&Sensor>) -> f64 {
    sensor.unwrap().value().unwrap().unwrap()
}

fn busy(gpu: &Gpu) -> f32 {
    gpu.busy().unwrap().unwrap()
}

#[test]
fn reads_a_real_discrete_gpu() {
    let mut reader = GpuReader::new(&desktop());
    let gpus = reader.sample(Instant::now()).unwrap();
    let cards: Vec<_> = gpus.iter().map(Gpu::card).collect();
    assert_eq!(
        cards,
        ["card0", "card1"],
        "connectors and render nodes skipped"
    );
    for gpu in gpus {
        for sensor in gpu.sensors().unwrap() {
            assert!(matches!(sensor.raw, Some(Ok(_))), "{sensor:?}");
        }
    }

    let gpu = &gpus[1];
    assert_eq!(gpu.driver(), Ok(Some("amdgpu")));
    assert_eq!(gpu.pci_id(), Ok(Some("1002:7550")));
    assert_eq!(gpu.pci_slot(), Ok(Some("0000:03:00.0")));
    assert_eq!(gpu.subsystem_id(), Ok(Some("1043:0633")));
    assert_eq!(
        gpu.name(),
        Some(Ok(&GpuName {
            name: "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]".to_owned(),
            source: NameSource::PciDevice,
        })),
        "no `product_name`, and the database lists no board for ASUS's 0633"
    );
    assert_eq!(gpu.power_limit(), Some(Ok(317.0)));
    assert_eq!(gpu.power_limit_max(), Some(Ok(340.0)));
    let limits: Vec<_> = gpu.temperatures().map(Sensor::limit_value).collect();
    assert_eq!(limits, [Some(Ok(110.0)), Some(Ok(110.0)), Some(Ok(108.0))]);
    assert_eq!(gpu.hwmon_chip(), Some("hwmon6"));
    assert_eq!(gpu.is_suspended(), Ok(false));
    assert!((busy(gpu) - 0.04).abs() < 1e-6);
    assert_eq!(gpu.busy_source(), Some(BusySource::Device));
    assert_eq!(
        gpu.vram(),
        Some(Ok(MemoryUse {
            used: 2_706_001_920,
            total: 17_095_983_104
        }))
    );
    assert_eq!(
        gpu.gtt(),
        Some(Ok(MemoryUse {
            used: 210_944_000,
            total: 16_373_211_136
        }))
    );
    assert_eq!(
        labels(gpu.temperatures()),
        [Some("edge"), Some("junction"), Some("mem")]
    );
    assert!((value(gpu.temperatures().next()) - 29.0).abs() < 1e-9);
    assert_eq!(labels(gpu.clocks()), [Some("sclk"), Some("mclk")]);
    assert!((gpu.power().unwrap().unwrap() - 11.0).abs() < 1e-9);
    assert_eq!(
        gpu.fan().unwrap().raw,
        Some(Ok(0)),
        "the fan stops when cool"
    );
}

#[test]
fn an_integrated_gpu_lacks_a_fan() {
    let mut reader = GpuReader::new(&desktop());
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.pci_id(), Ok(Some("1002:13C0")));
    assert_eq!(
        gpu.name().unwrap().unwrap().name,
        "Granite Ridge [Radeon Graphics]"
    );
    assert_eq!(gpu.power_limit(), None, "amdgpu reports no cap for it");
    assert_eq!(gpu.power_limit_max(), None);
    assert_eq!(gpu.temperatures().next().unwrap().limit, None);
    assert_eq!(gpu.busy(), Some(Ok(0.0)));
    assert_eq!(gpu.vram().unwrap().unwrap().total, 536_870_912);
    assert!(gpu.fan().is_none());
    assert_eq!(labels(gpu.clocks()), [Some("sclk")]);
    assert!((gpu.power().unwrap().unwrap() - 0.152).abs() < 1e-9);
}

/// Writes `files` under a fresh `sys/class/drm`, and a reader of it.
fn drm_tree(files: &[(&str, &str)]) -> (tempfile::TempDir, GpuReader) {
    let (root, source) = scratch();
    for (path, contents) in files {
        write(&root, &format!("sys/class/drm/{path}"), contents);
    }
    (root, GpuReader::new(&source))
}

#[test]
fn another_driver_is_listed_with_nothing_reported() {
    let (_root, mut reader) = drm_tree(&[
        ("card0/device/uevent", "DRIVER=i915\nPCI_ID=8086:A780\n"),
        ("card0-eDP-1/status", "connected\n"),
        ("version", "drm 1.1.0 20060810\n"),
    ]);
    let gpus = reader.sample(Instant::now()).unwrap();
    assert_eq!(gpus.len(), 1);
    let gpu = &gpus[0];
    assert_eq!(gpu.driver(), Ok(Some("i915")));
    assert_eq!(gpu.pci_slot(), Ok(None));
    assert_eq!(gpu.name(), None, "no database here");
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.vram(), None);
    assert_eq!(gpu.gtt(), None);
    assert_eq!(gpu.sensors(), Ok(&[][..]));
    assert_eq!(gpu.hwmon_chip(), None);
    assert!(gpu.power().is_none());
}

#[test]
fn a_sleeping_card_is_left_alone() {
    let (root, mut reader) = drm_tree(&[
        ("card1/device/uevent", "DRIVER=amdgpu\n"),
        ("card1/device/power/runtime_status", "suspended\n"),
        ("card1/device/gpu_busy_percent", "7\n"),
        ("card1/device/mem_info_vram_used", "10\n"),
        ("card1/device/mem_info_vram_total", "20\n"),
        ("card1/device/hwmon/hwmon4/temp1_input", "31000\n"),
        ("card1/device/hwmon/hwmon4/temp1_crit", "100000\n"),
        ("card1/device/hwmon/hwmon4/power1_cap", "200000000\n"),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.is_suspended(), Ok(true));
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.vram(), None);
    assert_eq!(gpu.power_limit(), None);
    let edge = gpu.temperatures().next().unwrap();
    assert_eq!(edge.raw, None);
    assert_eq!(
        edge.limit,
        Some(SensorLimit {
            kind: LimitKind::Critical,
            raw: None
        }),
        "known to be there, not read yet"
    );

    write(
        &root,
        "sys/class/drm/card1/device/power/runtime_status",
        "active\n",
    );
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.is_suspended(), Ok(false));
    assert!((busy(gpu) - 0.07).abs() < 1e-6);
    assert_eq!(
        gpu.vram(),
        Some(Ok(MemoryUse {
            used: 10,
            total: 20
        }))
    );
    assert_eq!(gpu.temperatures().next().unwrap().raw, Some(Ok(31_000)));
    assert_eq!(
        gpu.temperatures().next().unwrap().limit_value(),
        Some(Ok(100.0))
    );
    assert_eq!(gpu.power_limit(), Some(Ok(200.0)));
    assert_eq!(gpu.power_limit_max(), None);
}

#[test]
fn memory_with_one_of_its_two_files_is_unavailable() {
    let (_root, mut reader) = drm_tree(&[("card0/device/mem_info_gtt_used", "5\n")]);
    assert_eq!(
        reader.sample(Instant::now()).unwrap()[0].gtt(),
        Some(Err(MISSING))
    );
}

#[test]
fn a_garbled_reading_is_unavailable_and_the_rest_are_read() {
    let (root, mut reader) = drm_tree(&[
        ("card0/device/gpu_busy_percent", "busy\n"),
        ("card0/device/mem_info_vram_used", "10\n"),
        ("card0/device/mem_info_vram_total", "20\n"),
        ("card1/device/gpu_busy_percent", "30\n"),
    ]);
    let gpus = reader.sample(Instant::now()).unwrap();
    assert_eq!(
        gpus[0].busy(),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
    assert_eq!(
        gpus[0].vram(),
        Some(Ok(MemoryUse {
            used: 10,
            total: 20
        })),
        "its other readings are read"
    );
    assert!(
        (busy(&gpus[1]) - 0.3).abs() < 1e-6,
        "the other card is read"
    );

    write(&root, "sys/class/drm/card0/device/gpu_busy_percent", "5\n");
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert!((busy(gpu) - 0.05).abs() < 1e-6, "mended, it reads again");
}

#[test]
fn an_unreadable_reading_is_unavailable_and_a_missing_one_not_reported() {
    let (_root, mut reader) = drm_tree(&[
        ("card0/device/uevent", "DRIVER=amdgpu\n"),
        ("card0/device/mem_info_gtt_used/x", ""),
        ("card0/device/mem_info_gtt_total", "20\n"),
        ("card0/device/hwmon/hwmon2/power1_cap/x", ""),
        ("card0/device/hwmon/hwmon2/power1_cap_max", "lots\n"),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.busy(), None, "not written by this driver");
    assert_eq!(gpu.gtt(), Some(Err(A_DIRECTORY)));
    assert_eq!(gpu.power_limit(), Some(Err(A_DIRECTORY)));
    assert_eq!(
        gpu.power_limit_max(),
        Some(Err(Unavailable::Malformed { line: 1 }))
    );
}

#[test]
fn a_card_that_cannot_say_whether_it_sleeps_is_left_alone() {
    let (_root, mut reader) = drm_tree(&[
        ("card0/device/gpu_busy_percent", "5\n"),
        ("card0/device/power/runtime_status/x", ""),
        ("card0/device/hwmon/hwmon4/temp1_input", "31000\n"),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.is_suspended(), Err(A_DIRECTORY));
    assert_eq!(gpu.busy(), None, "not read");
    assert_eq!(gpu.temperatures().next().unwrap().raw, None, "not read");
}

#[test]
fn an_unreadable_uevent_or_hwmon_is_unavailable_and_the_rest_are_read() {
    let (_root, mut reader) = drm_tree(&[
        ("card0/device/gpu_busy_percent", "5\n"),
        ("card0/device/hwmon", "not a directory\n"),
        ("card0/device/uevent/x", ""),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert!((busy(gpu) - 0.05).abs() < 1e-6);
    assert_eq!(
        gpu.sensors(),
        Err(Unavailable::Unreadable(ErrorKind::NotADirectory))
    );
    assert_eq!(gpu.hwmon_chip(), None);
    assert!(gpu.power().is_none());
    assert_eq!(gpu.driver(), Err(A_DIRECTORY));
    assert_eq!(gpu.pci_id(), Err(A_DIRECTORY));
    assert_eq!(gpu.name(), Some(Err(A_DIRECTORY)), "its ids are unknown");
    assert_eq!(gpu.power_limit(), None, "no chip to hold it");
}

#[test]
fn rescan_finds_a_new_card() {
    let (root, mut reader) = drm_tree(&[("card0/device/uevent", "DRIVER=amdgpu\n")]);
    assert_eq!(reader.sample(Instant::now()).unwrap().len(), 1);
    write(&root, "sys/class/drm/card10/device/uevent", "");
    write(&root, "sys/class/drm/card2/device/uevent", "");
    reader.rescan().unwrap();
    let cards: Vec<_> = reader
        .sample(Instant::now())
        .unwrap()
        .iter()
        .map(Gpu::card)
        .collect();
    assert_eq!(cards, ["card0", "card2", "card10"]);
}

#[test]
fn rescan_keeps_the_handles_of_cards_still_there() {
    let (root, source) = copy_fixture("desktop-32-threads");
    let mut reader = GpuReader::new(&source);
    let handles = |reader: &mut GpuReader| -> Vec<(String, Handle)> {
        let gpus = reader.sample(Instant::now()).unwrap();
        gpus.iter()
            .map(|gpu| (gpu.card().to_owned(), gpu.handle()))
            .collect()
    };
    let first = handles(&mut reader);
    assert_eq!(first.len(), 2, "the desktop's two cards");
    assert!(
        reader
            .sample(Instant::now())
            .unwrap()
            .iter()
            .all(|gpu| matches!(gpu.pci_slot(), Ok(Some(_)))),
        "both on PCI"
    );
    reader.rescan().unwrap();
    assert_eq!(
        handles(&mut reader),
        first,
        "the same cards, the same handles"
    );

    // card1's driver reloads, and it comes back as card2: its slot is the
    // same, and so is its handle. card0 goes.
    let drm = root.path().join("sys/class/drm");
    std::fs::rename(drm.join("card1"), drm.join("card2")).unwrap();
    std::fs::rename(drm.join("card0"), root.path().join("card0-away")).unwrap();
    reader.rescan().unwrap();
    assert_eq!(handles(&mut reader), [("card2".to_owned(), first[1].1)]);

    // card0 comes back after a scan that did not find it: a new handle.
    std::fs::rename(root.path().join("card0-away"), drm.join("card0")).unwrap();
    reader.rescan().unwrap();
    let back = handles(&mut reader);
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].0, "card0");
    assert_ne!(back[0].1, first[0].1, "found again, so a new handle");
    assert_eq!(back[1], ("card2".to_owned(), first[1].1));
}

#[test]
fn only_cards_are_cards() {
    for name in ["card0", "card12"] {
        assert!(is_card(name), "{name}");
    }
    for name in ["card", "card1-DP-1", "renderD128", "version", "cardX"] {
        assert!(!is_card(name), "{name}");
    }
}

#[test]
fn uevent_values_are_found_by_key() {
    let text = "DRIVER=amdgpu\nPCI_ID=1002:7550\nMODALIAS=pci:v00001002\n";
    assert_eq!(uevent_value(text, "PCI_ID"), Some("1002:7550"));
    assert_eq!(uevent_value(text, "PCI"), None);
    assert_eq!(uevent_value("", "DRIVER"), None);
}

#[test]
fn an_intel_gpu_reports_its_sustained_limit() {
    let mut reader = GpuReader::new(&intel_desktop());
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.driver(), Ok(Some("i915")));
    assert_eq!(
        gpu.name(),
        Some(Ok(&GpuName {
            name: "DG2 [Arc A770]".to_owned(),
            source: NameSource::PciDevice,
        })),
        "no `product_name`: named from the database"
    );
    assert_eq!(gpu.power_limit(), Some(Ok(225.0)), "power1_max, PL1");
    assert_eq!(gpu.power_limit_max(), None, "i915 has no power1_cap_max");
    assert!(gpu.power().is_none(), "i915 reports energy, not power");
    assert_eq!(gpu.busy(), None, "gpu_busy_percent is amdgpu's");
    assert_eq!(gpu.vram(), None);
    assert_eq!(gpu.temperatures().count(), 0);
}

#[test]
fn a_gpu_with_no_pci_ids_or_hwmon_reports_nothing_it_lacks() {
    let mut reader = GpuReader::new(&vm());
    let gpus = reader.sample(Instant::now()).unwrap();
    assert_eq!(gpus.len(), 1, "its connector is not a card");
    let gpu = &gpus[0];
    assert_eq!(gpu.driver(), Ok(Some("virtio_gpu")));
    assert_eq!(gpu.pci_id(), Ok(None));
    assert_eq!(gpu.name(), None);
    assert_eq!(gpu.hwmon_chip(), None);
    assert_eq!(gpu.sensors(), Ok(&[][..]));
    assert_eq!(gpu.power_limit(), None);
    assert_eq!(gpu.power_limit_max(), None);
}

#[test]
fn a_limit_switched_off_is_no_limit() {
    let (root, mut reader) = drm_tree(&[
        ("card0/device/uevent", "DRIVER=i915\n"),
        ("card0/device/hwmon/hwmon3/power1_max", "0\n"),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.power_limit(), None, "i915: PL1 disabled");
    assert_eq!(gpu.power_limit_max(), None);

    write(
        &root,
        "sys/class/drm/card0/device/hwmon/hwmon3/power1_max",
        "150000000\n",
    );
    assert_eq!(
        reader.sample(Instant::now()).unwrap()[0].power_limit(),
        Some(Ok(150.0))
    );
}

#[test]
fn a_cap_of_zero_is_read_as_it_is() {
    let (_root, mut reader) = drm_tree(&[
        ("card0/device/uevent", "DRIVER=amdgpu\n"),
        ("card0/device/hwmon/hwmon3/power1_cap", "0\n"),
        ("card0/device/hwmon/hwmon3/power1_cap_max", "0\n"),
    ]);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(
        gpu.power_limit(),
        Some(Ok(0.0)),
        "only power1_max uses 0 for a limit switched off"
    );
    assert_eq!(gpu.power_limit_max(), Some(Ok(0.0)));
}
