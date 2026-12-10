//! The system's own facts in the window: the host's name and uptime in the
//! bar, a meter per mounted filesystem on the Disks card, and Load's
//! figures with their verdict, on machines that have them and one that
//! lacks the scheduler's statistics.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use rinchmon_probe::Unavailable;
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
    // The fixture does not change between samples: nothing is busy, and
    // both threads are free.
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-figure"), ["0.0"]);
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-readout-note"),
        ["2.0 free"]
    );
    assert_eq!(app.query_all("[data-area=load] .rinchmon-seg").len(), 3);
}

/// The `d` of each of the Load graph's paths: a band per series, then a
/// top edge per series, in series order (using, waiting, I/O).
fn load_paths(app: &TestApp) -> Vec<String> {
    attributes(app, "[data-area=load] .rinchmon-graph path", "d")
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect()
}

/// The small VM with its `/proc/schedstat` replaced by `schedstat`, or
/// removed when it is `None`.
fn without_waiting(schedstat: Option<&str>) -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(SMALL_VM), machine.path())?;
    let file = machine.path().join("proc/schedstat");
    match schedstat {
        Some(text) => std::fs::write(&file, text)?,
        None => std::fs::remove_file(&file)?,
    }
    Ok(machine)
}

/// The window on `machine`, once the CPU's use and the I/O band show.
fn mount_once_drawn(machine: &Path) -> TestApp {
    let mut app = mount(&machine.to_string_lossy());
    wait_for(&mut app, "the CPU's use", |app| {
        load_legend(app).first().is_some_and(|using| using != "–")
    });
    wait_for(&mut app, "the I/O band", |app| {
        load_paths(app).get(2).is_some_and(|d| d.contains('L'))
    });
    app
}

/// What a kernel without waiting shows: waiting unavailable, as not
/// provided, and left out of the graph, the total and the verdict, which
/// says so; using and I/O as ever.
fn shows_load_without_waiting(app: &TestApp) {
    let legend = load_legend(app);
    assert_eq!(legend[1], "–", "{legend:?}");
    assert_ne!(legend[2], "–", "I/O does not need schedstat: {legend:?}");
    let why = attributes(app, "[data-area=load] .rinchmon-legend-value", "title");
    assert_eq!(
        why[1].as_deref(),
        Some(format!("Not available: {}", Unavailable::NotProvided).as_str())
    );
    // The fixture's CPUs are idle and none blocked: a total of using and
    // I/O, and using alone against the two CPUs.
    assert_eq!(texts(app, "[data-area=load] .rinchmon-figure"), ["0.0"]);
    assert_eq!(
        texts(app, "[data-area=load] .rinchmon-readout-note"),
        ["2.0 free, waiting not counted"]
    );
    // No waiting band; I/O's band and edge are drawn, sitting on using.
    let paths = load_paths(app);
    assert_eq!(paths.len(), 6, "{paths:?}");
    assert!(paths[1].is_empty() && paths[4].is_empty(), "{paths:?}");
    assert!(
        paths[2].contains('L') && paths[5].contains('L'),
        "{paths:?}"
    );
}

#[test]
fn without_schedstat_waiting_is_left_out() {
    let machine = without_waiting(None).expect("the machine");
    shows_load_without_waiting(&mount_once_drawn(machine.path()));
}

#[test]
fn a_schedstat_version_not_known_is_left_out_too() {
    let machine = without_waiting(Some(
        "version 99\ntimestamp 1\ncpu0 0 0 0 0 0 0 0 0 0\ncpu1 0 0 0 0 0 0 0 0 0\n",
    ))
    .expect("the machine");
    shows_load_without_waiting(&mount_once_drawn(machine.path()));
}
