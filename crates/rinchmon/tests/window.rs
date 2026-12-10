//! The rinchmon window, mounted in rinch's headless test harness and fed by
//! a real sampler reading the probe's fixture of a 32-thread desktop: the
//! values arrive, a new sample changes only reactive attributes, and what is
//! unavailable shows a dash with the reason, and a sleeping GPU says so.

use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

use rinch::core::dom::NodeId;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::{APP_ID, TITLE, root, window_props};
use rinchmon::graph::Unit;
use rinchmon::overview::overview;
use rinchmon_probe::sampler::Config;
use rinchmon_probe::{Source, Unavailable};

/// The probe's fixture of a 32-thread desktop with two GPUs.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// Samples every few milliseconds, sensors included, so a test sees several
/// at once.
const QUICK: Config = Config {
    interval: Duration::from_millis(5),
    sensors_interval: Duration::from_millis(5),
};

/// The overview of `source`, sampled as `config` says.
fn mount_with(source: &str, config: Config) -> TestApp {
    let source = Source::at(source);
    TestApp::builder(move |scope| overview(scope, &source, config))
        .window_props(window_props())
        .theme(ThemeProviderProps::default())
        .mount()
}

/// The overview of `source`, sampled quickly.
fn mount(source: &str) -> TestApp {
    mount_with(source, QUICK)
}

/// Runs the app's loop until `ready` holds, as the sampler's frames arrive.
fn wait_for(app: &mut TestApp, what: &str, ready: impl Fn(&TestApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.settle();
        if ready(app) {
            return;
        }
        assert!(Instant::now() < deadline, "no {what} after 20 s");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The text of every node `selector` finds.
fn texts(app: &TestApp, selector: &str) -> Vec<String> {
    app.query_all(selector)
        .iter()
        .map(|node| app.text(node))
        .collect()
}

/// The `name` attribute of every node `selector` finds.
fn attributes(app: &TestApp, selector: &str, name: &str) -> Vec<Option<String>> {
    app.query_all(selector)
        .iter()
        .map(|node| app.attribute(node, name))
        .collect()
}

/// The nodes' ids, to tell whether two queries found the same elements.
fn ids(nodes: &[NodeHandle]) -> Vec<NodeId> {
    nodes.iter().map(NodeHandle::node_id).collect()
}

/// Whether the CPU graph shows a rate: from the second sample on.
fn has_rates(app: &TestApp) -> bool {
    texts(app, ".rinchmon-graph-reading")
        .first()
        .map(String::as_str)
        == Some("0.0%")
}

/// `kib` KiB written in bytes, as the graphs write it.
fn kib(kib: u32) -> String {
    Unit::Bytes.show(f64::from(kib) * 1024.0).to_string()
}

#[test]
fn the_window_is_rinchmon() {
    let app = TestApp::builder(root)
        .window_props(window_props())
        .theme(ThemeProviderProps::default())
        .mount();
    let props = app.window_props();
    assert_eq!(props.title, TITLE);
    assert_eq!(props.app_id.as_deref(), Some(APP_ID));
    assert_eq!(APP_ID, "io.github.joeleaver.rinchmon");
    assert!(app.is_visible());
}

#[test]
fn real_values_arrive() {
    let mut app = mount(DESKTOP);
    wait_for(&mut app, "CPU rates", has_rates);
    wait_for(&mut app, "sensor chips", |app| {
        app.query_all(".rinchmon-sensors .rinchmon-graph").len() == 5
    });

    let titles = texts(&app, ".rinchmon-graph-title");
    assert_eq!(
        titles[..8],
        [
            "CPU",
            "Memory",
            "Swap and zram",
            "Pressure (some, 10 s)",
            "nvme0n1 · SLEG-860-2TBI-S58",
            "nvme1n1 · Micron MTFDKBA1T0TFH",
            "eno1",
            "wlp10s0",
        ],
        "{titles:?}"
    );
    assert_eq!(titles.len(), 4 + 2 + 2 + 2 * 4 + 5, "{titles:?}");
    assert_eq!(
        texts(&app, ".rinchmon-gpu-title"),
        ["card0 · amdgpu (1002:13C0)", "card1 · amdgpu (1002:7550)"]
    );
    let sensors = texts(&app, ".rinchmon-sensors .rinchmon-graph-title");
    assert_eq!(sensors[2], "k10temp · hwmon2", "{sensors:?}");
    assert!(sensors.iter().all(|title| !title.starts_with("amdgpu")));

    // The fixture's meminfo: total 31 978 932 kB, free 3 242 256 kB, buffers,
    // cache and reclaimable slab 7 387 528 kB, of it 27 568 kB dirty or in
    // writeback, available 8 094 868 kB.
    let readings = texts(&app, ".rinchmon-graph-reading");
    assert_eq!(
        readings[5..9],
        [
            kib(21_349_148),
            kib(7_387_528 - 27_568),
            kib(27_568),
            kib(3_242_256)
        ]
    );
    assert_eq!(
        texts(&app, ".rinchmon-memory-summary"),
        [format!(
            "Available {} of {}",
            kib(8_094_868),
            kib(31_978_932)
        )]
    );
    assert_eq!(readings[12..15], ["5.6%", "3.6%", "7.2%"], "{readings:?}");

    assert_eq!(app.query_all(".rinchmon-core").len(), 32);
    assert_eq!(
        attributes(&app, ".rinchmon-core", "title")[31].as_deref(),
        Some("CPU 31: 0.0%")
    );
    assert!(
        texts(&app, ".rinchmon-section-note")
            .iter()
            .all(String::is_empty)
    );
    // Nothing is unavailable on this machine.
    assert!(
        attributes(&app, ".rinchmon-graph-reading", "title")
            .iter()
            .all(|title| title.as_deref().unwrap_or_default().is_empty())
    );
}

#[test]
fn a_sample_changes_attributes_not_elements() {
    // Slow enough that the graphs do not fill up, after which a line of the
    // fixture's unchanging values would stay the same.
    let interval = Duration::from_millis(200);
    let config = Config {
        interval,
        sensors_interval: interval,
    };
    let mut app = mount_with(DESKTOP, config);
    wait_for(&mut app, "CPU rates", has_rates);
    wait_for(&mut app, "sensor chips", |app| {
        app.query_all(".rinchmon-sensors .rinchmon-graph").len() == 5
    });
    let lines = app.query_all(".rinchmon-series");
    let before = attributes(&app, ".rinchmon-series", "d");
    let element_count = app.query_all("*").len();

    wait_for(&mut app, "another sample", |app| {
        attributes(app, ".rinchmon-series", "d")[0] != before[0]
    });

    assert_eq!(ids(&app.query_all(".rinchmon-series")), ids(&lines));
    assert_eq!(app.query_all("*").len(), element_count);
}

#[test]
fn what_is_unavailable_is_a_dash_with_the_reason() {
    let mut app = mount("/nonexistent/rinchmon-window-test");
    let reason = format!(
        "Not available: {}",
        Unavailable::Unreadable(ErrorKind::NotFound)
    );
    wait_for(&mut app, "the reasons", |app| {
        attributes(app, ".rinchmon-graph-reading", "title")[0].as_deref() == Some(&reason)
    });

    // CPU, memory, swap and pressure: every series is a dash with the
    // reason, but zram's, which simply has no devices to count.
    let readings = texts(&app, ".rinchmon-graph-reading");
    let titles = attributes(&app, ".rinchmon-graph-reading", "title");
    assert_eq!(readings.len(), 5 + 4 + 3 + 3);
    for (which, (reading, title)) in readings.iter().zip(&titles).enumerate() {
        if which == 10 || which == 11 {
            assert_eq!(reading, "0 B");
            assert_eq!(title.as_deref(), Some(""));
        } else {
            assert_eq!(reading, "–", "{readings:?}");
            assert_eq!(title.as_deref(), Some(reason.as_str()), "{titles:?}");
        }
    }
    assert_eq!(
        attributes(&app, ".rinchmon-memory-summary", "title"),
        [Some(reason.clone())]
    );

    // The disks and interfaces could not be listed: a dash with the reason.
    // There are simply no GPUs or sensor chips.
    assert_eq!(
        texts(&app, ".rinchmon-section-note"),
        ["–", "–", "none", "none"]
    );
    let notes = attributes(&app, ".rinchmon-section-note", "title");
    assert_eq!(notes[0].as_deref(), Some(reason.as_str()));
    assert_eq!(notes[2].as_deref(), Some(""));
}

/// Copies the directory tree `from` into `to`, which exists.
///
/// Symbolic links are recreated as links, not followed: a fixture's links
/// (a process's `cwd`, sysfs's `device`) may point at paths that exist only
/// on the machine it was captured from.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, &target)?;
        } else if kind.is_dir() {
            std::fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[test]
fn a_sleeping_gpu_says_so() {
    // The desktop with its integrated card0 runtime suspended.
    let machine = tempfile::tempdir().unwrap();
    copy_tree(Path::new(DESKTOP), machine.path()).unwrap();
    std::fs::write(
        machine
            .path()
            .join("sys/class/drm/card0/device/power/runtime_status"),
        "suspended\n",
    )
    .unwrap();

    let mut app = mount(machine.path().to_str().unwrap());
    wait_for(&mut app, "GPU sections", |app| {
        texts(app, ".rinchmon-gpu-note").len() == 2
    });
    wait_for(&mut app, "the sleeping GPU's note", |app| {
        texts(app, ".rinchmon-gpu-note")[0] == "asleep, not read"
    });
    assert_eq!(texts(&app, ".rinchmon-gpu-note"), ["asleep, not read", ""]);
}
