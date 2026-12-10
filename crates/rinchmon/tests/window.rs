//! The rinchmon window, mounted in rinch's headless test harness and fed by
//! a real sampler reading the probe's fixture of a 32-thread desktop: the
//! values arrive, a new sample changes only reactive attributes, what is
//! unavailable or of unknown type shows a dash with the reason, and a
//! sleeping GPU says so.

mod fixture;
mod support;

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use fixture::{DESKTOP, copy_tree};
use rinch::core::dom::NodeId;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::{APP_ID, TITLE, root, window_props};
use rinchmon::graph::Unit;
use rinchmon::settings::Settings;
use rinchmon_probe::Unavailable;
use rinchmon_probe::sampler::Config;
use support::{attributes, has_rates, mount, mount_with, texts, wait_for};

/// The nodes' ids, to tell whether two queries found the same elements.
fn ids(nodes: &[NodeHandle]) -> Vec<NodeId> {
    nodes.iter().map(NodeHandle::node_id).collect()
}

/// `kib` KiB written in bytes, as the cards write it.
fn kib(kib: u32) -> String {
    Unit::Bytes.show(f64::from(kib) * 1024.0).to_string()
}

#[test]
fn the_window_is_rinchmon() {
    let app = TestApp::builder(root)
        .window_props(window_props(&Settings::default()))
        .theme(ThemeProviderProps::default())
        .mount();
    let props = app.window_props();
    assert_eq!(props.title, TITLE);
    assert_eq!(props.app_id.as_deref(), Some(APP_ID));
    assert_eq!(APP_ID, "io.github.joeleaver.rinchmon");
    assert_eq!((props.width, props.height), (1_180, 1_060));
    assert!(app.is_visible());
    let zoomed = window_props(&Settings {
        zoom: Some(0.9),
        ..Settings::default()
    });
    assert_eq!(
        (zoomed.width, zoomed.height),
        (1_062, 954),
        "a remembered zoom opens the window at its size"
    );
}

#[test]
fn real_values_arrive() {
    let mut app = mount(DESKTOP);
    wait_for(&mut app, "the load", has_rates);
    wait_for(&mut app, "the GPU cards", |app| {
        app.query_all("[data-area=gpu]").len() == 2
    });

    assert_eq!(app.query_all(".rinchmon-glance-item").len(), 8);
    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-unit"),
        ["of 32 threads"]
    );
    // The fixture's meminfo: free 3 242 256 kB. Memory's four values come
    // first, then one per swap device, in /proc/swaps' order.
    let memory = texts(&app, "[data-area=mem] .rinchmon-legend-value");
    assert_eq!(memory.len(), 6, "{memory:?}");
    assert_eq!(memory[3], kib(3_242_256));
    assert_eq!(
        texts(
            &app,
            "[data-area=mem] [data-kind=swap] .rinchmon-legend-label"
        ),
        ["/swapfile", "zram"]
    );
    assert_eq!(
        texts(
            &app,
            "[data-area=mem] [data-kind=swap] .rinchmon-legend-value"
        ),
        ["6.8 GiB of 8.0 GiB", "14.9 GiB of 15.2 GiB"]
    );
    assert_eq!(
        texts(&app, "[data-area=psi] .rinchmon-legend-value"),
        ["5.6%", "3.6%", "7.2%"]
    );
    assert_eq!(
        texts(&app, "[data-area=gpu] .rinchmon-panel-title"),
        ["card0", "card1"]
    );
    let interfaces = texts(&app, "[data-area=net] .rinchmon-facts [data-unknown]");
    assert_eq!(interfaces.len(), 2, "{interfaces:?}");
    assert!(interfaces[0].starts_with("eno1 · "), "{interfaces:?}");
    assert!(interfaces[1].starts_with("wlp10s0 · "), "{interfaces:?}");
    assert!(
        texts(&app, ".rinchmon-temp-device")
            .iter()
            .any(|group| group == "CPU")
    );
    // Nothing is unavailable on this machine.
    for selector in [
        ".rinchmon-legend-value",
        ".rinchmon-figure",
        "[data-unknown]",
    ] {
        assert!(
            attributes(&app, selector, "title")
                .iter()
                .all(|title| title.as_deref().unwrap_or_default().is_empty()),
            "{selector}"
        );
    }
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
    wait_for(&mut app, "the load", has_rates);
    wait_for(&mut app, "the GPU cards", |app| {
        app.query_all("[data-area=gpu]").len() == 2
    });
    let paths = app.query_all(".rinchmon-graph path");
    let before = attributes(&app, ".rinchmon-graph path", "d");
    let element_count = app.query_all("*").len();

    wait_for(&mut app, "another sample", |app| {
        attributes(app, ".rinchmon-graph path", "d") != before
    });

    assert_eq!(ids(&app.query_all(".rinchmon-graph path")), ids(&paths));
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
        attributes(app, "[data-area=load] .rinchmon-figure", "title")[0].as_deref()
            == Some(reason.as_str())
    });
    assert_eq!(texts(&app, "[data-area=load] .rinchmon-figure"), ["–"]);

    // Load, memory and pressure: every value is a dash with the reason.
    for card in ["load", "mem", "psi"] {
        let selector = format!("[data-area={card}] .rinchmon-legend-value");
        assert!(
            texts(&app, &selector).iter().all(|value| value == "–"),
            "{card}"
        );
        let mut titles = attributes(&app, &selector, "title");
        if card == "load" {
            // With no /proc/schedstat, waiting is not provided by this
            // kernel, rather than unreadable.
            let waiting = titles.remove(1);
            let not_provided = format!("Not available: {}", Unavailable::NotProvided);
            assert_eq!(waiting.as_deref(), Some(not_provided.as_str()));
        }
        assert!(
            titles
                .iter()
                .all(|title| title.as_deref() == Some(reason.as_str())),
            "{card}: {titles:?}"
        );
    }
    // The disks and interfaces could not be listed: a dash with the reason.
    for card in ["disk", "net"] {
        let selector = format!("[data-area={card}] .rinchmon-unknown");
        assert_eq!(texts(&app, &selector), ["–"], "{card}");
        assert_eq!(
            attributes(&app, &selector, "title"),
            [Some(reason.clone())],
            "{card}"
        );
    }
    // There are simply no GPUs.
    assert!(app.query_all("[data-area=gpu]").is_empty());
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
    let notes = "[data-area=gpu] .rinchmon-readout-note";
    wait_for(&mut app, "the GPU cards", |app| {
        texts(app, notes).len() == 2
    });
    wait_for(&mut app, "the sleeping GPU's note", |app| {
        texts(app, notes)[0] == "asleep, not read"
    });
    assert_eq!(texts(&app, notes), ["asleep, not read", "busy"]);
}

#[test]
fn an_interface_of_unknown_type_is_a_dash_with_the_reason() {
    // The desktop with eno1's type garbled.
    let machine = tempfile::tempdir().unwrap();
    copy_tree(Path::new(DESKTOP), machine.path()).unwrap();
    std::fs::write(machine.path().join("sys/class/net/eno1/type"), "ether\n").unwrap();

    let mut app = mount(machine.path().to_str().unwrap());
    let interfaces = "[data-area=net] .rinchmon-facts [data-unknown]";
    wait_for(&mut app, "the interfaces", |app| {
        texts(app, interfaces).len() == 2
    });
    assert_eq!(texts(&app, interfaces)[0], "eno1 · –");
    assert_eq!(
        attributes(&app, interfaces, "data-unknown"),
        [Some("yes".to_owned()), Some("no".to_owned())]
    );
    let titles = attributes(&app, interfaces, "title");
    assert!(
        titles[0]
            .as_deref()
            .is_some_and(|title| title.starts_with("Not available: ")),
        "{titles:?}"
    );
}
