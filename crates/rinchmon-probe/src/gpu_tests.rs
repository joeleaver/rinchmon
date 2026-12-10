use std::path::Path;

use super::*;

fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn labels<'a>(sensors: impl Iterator<Item = &'a Sensor>) -> Vec<Option<&'a str>> {
    sensors.map(|s| s.label.as_deref()).collect()
}

#[test]
fn reads_a_real_discrete_gpu() {
    let mut reader = GpuReader::new(&fixture("desktop-32-threads"));
    let gpus = reader.sample().unwrap();
    let cards: Vec<_> = gpus.iter().map(Gpu::card).collect();
    assert_eq!(
        cards,
        ["card0", "card1"],
        "connectors and render nodes skipped"
    );

    let gpu = &gpus[1];
    assert_eq!(gpu.driver(), Some("amdgpu"));
    assert_eq!(gpu.pci_id(), Some("1002:7550"));
    assert_eq!(gpu.pci_slot(), Some("0000:03:00.0"));
    assert!(!gpu.is_suspended());
    assert!((gpu.busy().unwrap() - 0.04).abs() < 1e-6);
    assert_eq!(
        gpu.vram(),
        Some(MemoryUse {
            used: 2_706_001_920,
            total: 17_095_983_104
        })
    );
    assert_eq!(
        gpu.gtt(),
        Some(MemoryUse {
            used: 210_944_000,
            total: 16_373_211_136
        })
    );
    assert_eq!(
        labels(gpu.temperatures()),
        [Some("edge"), Some("junction"), Some("mem")]
    );
    assert!((gpu.temperatures().next().unwrap().value().unwrap() - 29.0).abs() < 1e-9);
    assert_eq!(labels(gpu.clocks()), [Some("sclk"), Some("mclk")]);
    assert!((gpu.power().unwrap().value().unwrap() - 11.0).abs() < 1e-9);
    assert_eq!(gpu.fan().unwrap().raw, Some(0), "the fan stops when cool");
}

#[test]
fn an_integrated_gpu_lacks_a_fan() {
    let mut reader = GpuReader::new(&fixture("desktop-32-threads"));
    let gpu = &reader.sample().unwrap()[0];
    assert_eq!(gpu.pci_id(), Some("1002:13C0"));
    assert_eq!(gpu.busy(), Some(0.0));
    assert_eq!(gpu.vram().unwrap().total, 536_870_912);
    assert!(gpu.fan().is_none());
    assert_eq!(labels(gpu.clocks()), [Some("sclk")]);
    assert!((gpu.power().unwrap().value().unwrap() - 0.152).abs() < 1e-9);
}

/// Writes `files` under a fresh `sys/class/drm`.
fn drm_tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (path, contents) in files {
        let path = root.path().join("sys/class/drm").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    root
}

#[test]
fn another_driver_is_listed_with_nothing_available() {
    let root = drm_tree(&[
        ("card0/device/uevent", "DRIVER=i915\nPCI_ID=8086:A780\n"),
        ("card0-eDP-1/status", "connected\n"),
        ("version", "drm 1.1.0 20060810\n"),
    ]);
    let mut reader = GpuReader::new(&Source::at(root.path()));
    let gpus = reader.sample().unwrap();
    assert_eq!(gpus.len(), 1);
    let gpu = &gpus[0];
    assert_eq!(gpu.driver(), Some("i915"));
    assert_eq!(gpu.pci_slot(), None);
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.vram(), None);
    assert_eq!(gpu.gtt(), None);
    assert_eq!(gpu.sensors(), []);
    assert!(gpu.power().is_none());
}

#[test]
fn a_sleeping_card_is_left_alone() {
    let root = drm_tree(&[
        ("card1/device/uevent", "DRIVER=amdgpu\n"),
        ("card1/device/power/runtime_status", "suspended\n"),
        ("card1/device/gpu_busy_percent", "7\n"),
        ("card1/device/mem_info_vram_used", "10\n"),
        ("card1/device/mem_info_vram_total", "20\n"),
        ("card1/device/hwmon/hwmon4/temp1_input", "31000\n"),
    ]);
    let mut reader = GpuReader::new(&Source::at(root.path()));
    let gpu = &reader.sample().unwrap()[0];
    assert!(gpu.is_suspended());
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.vram(), None);
    assert_eq!(gpu.temperatures().next().unwrap().raw, None);

    std::fs::write(
        root.path()
            .join("sys/class/drm/card1/device/power/runtime_status"),
        "active\n",
    )
    .unwrap();
    let gpu = &reader.sample().unwrap()[0];
    assert!(!gpu.is_suspended());
    assert!((gpu.busy().unwrap() - 0.07).abs() < 1e-6);
    assert_eq!(
        gpu.vram(),
        Some(MemoryUse {
            used: 10,
            total: 20
        })
    );
    assert_eq!(gpu.temperatures().next().unwrap().raw, Some(31_000));
}

#[test]
fn memory_needs_both_used_and_total() {
    let root = drm_tree(&[("card0/device/mem_info_gtt_used", "5\n")]);
    let mut reader = GpuReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap()[0].gtt(), None);
}

#[test]
fn a_garbled_attribute_is_an_error() {
    let root = drm_tree(&[("card0/device/gpu_busy_percent", "busy\n")]);
    let mut reader = GpuReader::new(&Source::at(root.path()));
    assert!(matches!(reader.sample(), Err(ProbeError::Parse { .. })));
}

#[test]
fn rescan_finds_a_new_card() {
    let root = drm_tree(&[("card0/device/uevent", "DRIVER=amdgpu\n")]);
    let mut reader = GpuReader::new(&Source::at(root.path()));
    assert_eq!(reader.sample().unwrap().len(), 1);
    std::fs::create_dir_all(root.path().join("sys/class/drm/card10/device")).unwrap();
    std::fs::create_dir_all(root.path().join("sys/class/drm/card2/device")).unwrap();
    reader.rescan().unwrap();
    let cards: Vec<_> = reader.sample().unwrap().iter().map(Gpu::card).collect();
    assert_eq!(cards, ["card0", "card2", "card10"]);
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
