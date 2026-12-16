//! The window on machines unlike the one it was written on: a small virtual
//! machine with two threads and nothing but one disk and one interface,
//! and a workstation with six GPUs. What a machine lacks is left out, never
//! shown as a zero, and what it has in number still lays out.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// A hand-built fixture of a 2-thread virtual machine: no GPU, no
/// temperature sensor, no swap or zram, one virtio disk, one wired
/// interface.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// Whether the first node `selector` finds is left out.
fn hidden(app: &TestApp, selector: &str) -> bool {
    let style = attributes(app, selector, "style");
    assert!(!style.is_empty(), "{selector} is in the window");
    style[0].as_deref() == Some("display: none")
}

#[test]
fn a_small_machine_shows_only_what_it_has() {
    let mut app = mount(SMALL_VM);
    wait_for(&mut app, "rates", has_rates);

    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-unit"),
        ["of 2 threads"]
    );
    // The glance strip: no swap, GPU or VRAM dial, and no temperature badge.
    let glance = attributes(&app, ".rinchmon-glance-item", "data-target");
    assert_eq!(glance.len(), 8, "every cell is there, to slot in");
    for (target, at) in [("mem", 2), ("gpu", 3), ("gpu", 4)] {
        assert_eq!(glance[at].as_deref(), Some(target));
        let style = attributes(&app, ".rinchmon-glance-item", "style");
        assert_eq!(style[at].as_deref(), Some("display: none"), "cell {at}");
    }
    assert!(hidden(&app, ".rinchmon-subdial"));
    // No GPU row, and no room left for one.
    assert_eq!(
        attributes(&app, ".rinchmon-place[data-card=gpu]", "style"),
        [Some("display: none".to_owned())]
    );
    assert!(app.query_all("[data-area=gpu]").is_empty());
    // Memory: no zram store, no swap bar.
    let legend = texts(&app, "[data-area=mem] .rinchmon-legend-label");
    let zram = legend
        .iter()
        .position(|label| label == "zram store")
        .expect("the zram store's entry, to slot in");
    let styles = attributes(&app, "[data-area=mem] .rinchmon-legend-item", "style");
    assert_eq!(styles[zram].as_deref(), Some("display: none"));
    assert!(
        app.query_all("[data-area=mem] [data-kind=swap] .rinchmon-legend-item")
            .is_empty()
    );
    // Temperatures: said to be none.
    assert!(!hidden(&app, ".rinchmon-temps-none"));
    assert!(app.query_all(".rinchmon-temp-row").is_empty());
    // One disk and one interface, by the kernel's names.
    let named = |area: &str| -> Vec<String> {
        texts(&app, &format!("[data-area={area}] [data-unknown]"))
            .into_iter()
            .map(|text| text.split(" · ").next().unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(named("disk"), ["vda"]);
    assert_eq!(named("net"), ["enp1s0"]);
    // Both were listed: no dash for a list that failed.
    assert!(hidden(&app, "[data-area=disk] .rinchmon-unknown"));
    assert!(hidden(&app, "[data-area=net] .rinchmon-unknown"));
}

#[test]
fn the_desktop_shows_its_gpus_swap_and_sensors() {
    let mut app = mount(DESKTOP);
    wait_for(&mut app, "rates", has_rates);
    assert_eq!(
        attributes(&app, ".rinchmon-place[data-card=gpu]", "style"),
        [Some("grid-area: 21 / 1 / span 4 / span 12".to_owned())]
    );
    // Two GPUs: the strip is drawn the smaller way.
    assert_eq!(
        attributes(&app, ".rinchmon-glance", "data-gpus"),
        [Some("many".to_owned())]
    );
    // Every cell shows but the pair kept for GPUs that could not be
    // listed; each GPU has a pair of its own, named for its card.
    let styles = attributes(&app, ".rinchmon-glance-item", "style");
    let left_out: Vec<usize> = (0..styles.len())
        .filter(|&at| styles[at].as_deref() == Some("display: none"))
        .collect();
    assert_eq!(left_out, [3, 4]);
    assert_eq!(
        texts(&app, ".rinchmon-glance-item .rinchmon-gauge-label"),
        [
            "CPU", "MEM", "SWAP", "GPU", "VRAM", "GPU 0", "VRAM", "GPU 1", "VRAM", "PSI", "IO"
        ]
    );
    assert!(hidden(&app, ".rinchmon-temps-none"));
    assert!(!app.query_all(".rinchmon-temp-row").is_empty());
}

#[test]
fn six_gpus_lay_out_four_to_a_row() {
    let machine = tempfile::tempdir().expect("tempdir");
    copy_tree(Path::new(DESKTOP), machine.path()).expect("copy");
    let drm = machine.path().join("sys/class/drm");
    for card in 2..6 {
        let card = drm.join(format!("card{card}"));
        std::fs::create_dir(&card).expect("mkdir");
        copy_tree(&drm.join("card1"), &card).expect("copy");
    }
    let mut app = mount(machine.path().to_str().expect("utf-8"));
    wait_for(&mut app, "six GPU cards", |app| {
        app.query_all("[data-area=gpu]").len() == 6
    });
    assert_eq!(
        attributes(&app, ".rinchmon-gpus", "data-count"),
        [Some("4".to_owned())]
    );
    // A pair of dials for each GPU, named for its card.
    let labels = texts(&app, ".rinchmon-glance-item .rinchmon-gauge-label");
    let numbered: Vec<String> = (0..6)
        .flat_map(|card| [format!("GPU {card}"), "VRAM".to_owned()])
        .collect();
    assert_eq!(labels[5..17], numbered[..]);
}
