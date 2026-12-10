//! GPUs of other drivers in the window: an Intel iGPU whose busy share is
//! taken from this user's processes, with its clock, beside a sleeping
//! `nouveau` card; and an NVIDIA card on a system without NVML, whose values
//! each say what they need.

mod support;

use std::path::Path;

use rinch::testing::TestApp;
use support::{DESKTOP, attributes, copy_tree, has_rates, mount, texts, wait_for};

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
    let mut app = mount(machine.to_str().expect("a UTF-8 path"));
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
