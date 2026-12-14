//! The system's own facts in the window: the host's name and uptime in the
//! bar, a meter per mounted filesystem on the Disks card, and Load's
//! figures with their verdict.

#[expect(
    dead_code,
    reason = "the window tests' shared fixtures; these tests change no machine, so never copy one"
)]
mod fixture;
mod support;

use fixture::DESKTOP;
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// The hand-built 2-thread virtual machine.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// The Load card's legend values: using, waiting for a CPU, waiting for I/O.
fn load_legend(app: &TestApp) -> Vec<String> {
    texts(app, "[data-area=load] .rinchmon-legend-value")
}

#[test]
fn the_bar_names_the_host_and_its_uptime() {
    let mut app = mount(SMALL_VM);
    wait_for(&mut app, "the host", |app| {
        texts(app, ".rinchmon-hostname") == ["vm"]
    });
    // proc/uptime: 5321.44 s.
    assert_eq!(texts(&app, ".rinchmon-uptime"), ["up 1 h 28 min"]);
}

#[test]
fn the_disks_card_has_a_meter_per_mount() {
    let mut app = mount(DESKTOP);
    wait_for(&mut app, "the mounts", |app| {
        !app.query_all("[data-area=disk] .rinchmon-meter").is_empty()
    });
    assert_eq!(
        texts(&app, "[data-area=disk] .rinchmon-meter-label"),
        ["/", "/boot/efi", "/mnt/data"]
    );
    assert_eq!(
        attributes(&app, "[data-area=disk] .rinchmon-meter-label", "title")[0].as_deref(),
        Some("/dev/nvme0n1p2 · xfs")
    );
    // The fixture's own directory stands for `/`, so its size is real; the
    // other mount points are not there to measure, so they say why.
    let values = texts(&app, "[data-area=disk] .rinchmon-meter-value");
    assert!(
        values[0].contains(" of ") && !values[0].contains('–'),
        "{values:?}"
    );
    assert_eq!(values[1], "– of –");
    let why = attributes(&app, "[data-area=disk] .rinchmon-meter-value", "title");
    assert!(why[0].as_deref().unwrap_or_default().is_empty(), "{why:?}");
    assert!(
        why[1]
            .as_deref()
            .is_some_and(|why| why.starts_with("Not available"))
    );
}

#[test]
fn load_shows_using_waiting_and_io_and_whether_they_fit() {
    let mut app = mount(SMALL_VM);
    wait_for(&mut app, "the load", has_rates);
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-legend-label"),
        ["Using CPU", "Waiting for CPU", "Waiting for I/O"]
    );
    assert!(load_legend(&app).iter().all(|value| value != "–"));
    // The fixture does not change between samples, so nothing is busy and
    // both threads are free; its `/proc/stat` counts 3 threads runnable on
    // its 2 CPUs, so one is waiting.
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-figure"), ["1.0"]);
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-readout-note"),
        ["2.0 free"]
    );
    assert_eq!(app.query_all("[data-area=load] .rinchmon-seg").len(), 3);
    // Waiting for CPU is a count at the sample, unlike using's average,
    // and says so.
    let notes = attributes(&app, "[data-area=load] .rinchmon-legend-label", "title");
    assert_eq!(
        notes[1].as_deref(),
        Some("Threads ready to run beyond the CPUs available, at the moment of the sample")
    );
}
