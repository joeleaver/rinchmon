//! The system's own facts in the window: the host's name and uptime in the
//! bar, a meter per mounted filesystem on the Disks card, and Load's
//! figures with their verdict, on machines that have them and one that
//! lacks the scheduler's statistics.

mod support;

use std::io::ErrorKind;
use std::path::Path;

use rinch::testing::TestApp;
use rinchmon_probe::Unavailable;
use support::{DESKTOP, attributes, copy_tree, has_rates, mount, texts, wait_for};

/// The hand-built 2-thread virtual machine.
const SMALL_VM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vm-2-threads");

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
    // The fixture does not change between samples: nothing is busy, and
    // both threads are free.
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-figure"), ["0.0"]);
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-readout-note"),
        ["2.0 free"]
    );
    assert_eq!(app.query_all("[data-area=load] .rinchmon-seg").len(), 3);
}

#[test]
fn without_schedstat_waiting_and_the_total_are_unavailable() {
    let machine = tempfile::tempdir().expect("a temporary directory");
    copy_tree(Path::new(SMALL_VM), machine.path()).expect("copy the fixture");
    std::fs::remove_file(machine.path().join("proc/schedstat")).expect("remove schedstat");
    let mut app = mount(machine.path().to_str().expect("a UTF-8 path"));
    wait_for(&mut app, "the CPU's use", |app| {
        load_legend(app).first().is_some_and(|using| using != "–")
    });

    let reason = format!(
        "Not available: {}",
        Unavailable::Unreadable(ErrorKind::NotFound)
    );
    let legend = load_legend(&app);
    assert_eq!(legend[1], "–", "{legend:?}");
    assert_ne!(legend[2], "–", "I/O does not need schedstat: {legend:?}");
    // No total and no verdict is guessed from a missing figure.
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-figure"), ["–"]);
    assert_eq!(
        attributes(&app, "[data-area=load] .rinchmon-figure", "title")[0].as_deref(),
        Some(reason.as_str())
    );
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-readout-note"), [""]);
}
