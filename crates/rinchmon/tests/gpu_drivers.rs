//! GPUs of other drivers in the window: an Intel iGPU whose busy share is
//! taken from this user's processes, with its clock, beside a sleeping
//! `nouveau` card; and an NVIDIA card on a system without NVML, whose values
//! each say what they need; and a card under runtime PM, whose values are
//! read only so often.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// The probe's fixture machine `name`.
fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rinchmon-probe/tests/fixtures")
        .join(name)
}

/// A copy of the desktop with its GPUs, their PCI ID database and their
/// DRM clients taken from the fixture machine `gpus`.
fn desktop_with_the_gpus_of(gpus: &str) -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    let root = machine.path();
    copy_tree(Path::new(DESKTOP), root)?;
    let from = fixture(gpus);
    std::fs::remove_dir_all(root.join("sys/class/drm"))?;
    std::fs::create_dir(root.join("sys/class/drm"))?;
    copy_tree(&from.join("sys/class/drm"), &root.join("sys/class/drm"))?;
    std::fs::create_dir_all(root.join("usr/share/hwdata"))?;
    std::fs::copy(
        from.join("usr/share/hwdata/pci.ids"),
        root.join("usr/share/hwdata/pci.ids"),
    )?;
    if from.join("proc").is_dir() {
        for entry in std::fs::read_dir(from.join("proc"))? {
            let entry = entry?;
            let target = root.join("proc").join(entry.file_name());
            std::fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target)?;
        }
    }
    Ok(machine)
}

/// The window on `machine`, once its GPU cards are named.
fn mounted(machine: &Path, cards: usize) -> TestApp {
    let mut app = mount(&machine.to_string_lossy());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the GPU cards, named", |app| {
        let names = texts(app, "[data-area=gpu] .rinchmon-panel-sub");
        names.len() == cards && names.iter().all(|name| !name.is_empty())
    });
    app
}

#[test]
fn an_intel_gpus_busy_share_says_it_is_your_processes() {
    let machine = desktop_with_the_gpus_of("doc-intel-laptop").expect("the machine");
    let app = mounted(machine.path(), 2);
    assert_eq!(
        texts(&app, "[data-area=gpu] .rinchmon-panel-sub"),
        [
            "Alder Lake-P GT2 [Iris Xe Graphics]",
            "GA107M [GeForce RTX 3050 Ti Mobile]"
        ]
    );
    assert_eq!(
        texts(&app, "[data-area=gpu] .rinchmon-readout-note"),
        ["busy, your processes", "asleep, not read"]
    );
    let note_titles = attributes(&app, "[data-area=gpu] .rinchmon-readout-note", "title");
    assert!(
        note_titles[0]
            .as_deref()
            .is_some_and(|title| title.contains("other users")),
        "{note_titles:?}"
    );
    // The iGPU's clock from i915's `gt_act_freq_mhz`; nouveau has none, and
    // no line for it.
    assert_eq!(
        texts(&app, ".rinchmon-gpu-clock .rinchmon-meter-value")[0],
        "650 MHz"
    );
    assert_eq!(
        attributes(&app, ".rinchmon-gpu-clock", "style"),
        [Some(String::new()), Some("display: none".to_owned())]
    );
}

#[test]
fn an_nvidia_gpu_without_nvml_says_it_needs_it() {
    let machine = desktop_with_the_gpus_of("doc-nvidia-desktop").expect("the machine");
    let app = mounted(machine.path(), 1);
    assert_eq!(
        texts(&app, "[data-area=gpu] .rinchmon-panel-sub"),
        ["AD102 [GeForce RTX 4090]"]
    );
    let needs = "needs the NVIDIA NVML (libnvidia-ml.so.1) library";
    for selector in [
        "[data-area=gpu] .rinchmon-figure",
        ".rinchmon-gpu-clock .rinchmon-meter-value",
        ".rinchmon-gpu-power .rinchmon-meter-value",
    ] {
        let titles = attributes(&app, selector, "title");
        assert!(
            titles
                .iter()
                .all(|title| title.as_deref().is_some_and(|t| t.contains(needs))),
            "{selector}: {titles:?}"
        );
    }
    assert_eq!(
        texts(&app, ".rinchmon-gpu-clock .rinchmon-meter-value"),
        ["–"]
    );
}

#[test]
fn a_gpu_under_runtime_pm_says_its_values_are_read_only_so_often() {
    let machine = tempfile::tempdir().expect("a directory");
    copy_tree(Path::new(DESKTOP), machine.path()).expect("the desktop");
    let power = machine.path().join("sys/class/drm/card0/device/power");
    std::fs::create_dir_all(&power).expect("a directory");
    std::fs::write(power.join("control"), "auto\n").expect("a file");
    std::fs::write(power.join("autosuspend_delay_ms"), "10000\n").expect("a file");
    std::fs::write(power.join("runtime_status"), "active\n").expect("a file");
    let mut app = mounted(machine.path(), 2);

    let notes = texts(&app, "[data-area=gpu] .rinchmon-readout-note");
    assert_eq!(notes[0], "busy, every 15 s", "{notes:?}");
    assert_eq!(notes[1], "busy", "card1 is not under runtime PM");
    let pace = texts(&app, ".rinchmon-gpu-pace");
    assert!(
        pace[0].starts_with("Updated every 15 s \u{b7} "),
        "{pace:?}"
    );
    assert_eq!(
        attributes(&app, ".rinchmon-gpu-pace", "style"),
        [Some(String::new()), Some("display: none".to_owned())]
    );
    let about = attributes(&app, ".rinchmon-gpu-pace", "title");
    assert!(
        about[0]
            .as_deref()
            .is_some_and(|title| title.contains("every 15 s while the GPU is awake")),
        "{about:?}"
    );
    // Asleep, it has no values to be held, and no line that says so.
    std::fs::write(power.join("runtime_status"), "suspended\n").expect("a file");
    wait_for(&mut app, "the card, asleep", |app| {
        texts(app, "[data-area=gpu] .rinchmon-readout-note")[0] == "asleep, not read"
    });
    assert_eq!(
        attributes(&app, ".rinchmon-gpu-pace", "style"),
        [
            Some("display: none".to_owned()),
            Some("display: none".to_owned())
        ]
    );
}
