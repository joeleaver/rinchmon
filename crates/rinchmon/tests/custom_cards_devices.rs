//! A layout file's card naming devices that come and go, in the window:
//! a name that finds no device says how it was last seen and why, and one
//! that finds a new device marks where its line began.

mod custom_window;
mod device_ids;
mod fixture;
#[expect(
    dead_code,
    reason = "the shared test helpers are compiled into each test target, and this one uses only some"
)]
mod support;

use std::path::Path;
use std::time::Instant;

use custom_window::{attribute, beside_load, lines_drawn, mounted, replace};
use device_ids::{DEVICE_IDS, add_monitor, net_dev};
use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use rinchmon_probe::Source;
use rinchmon_probe::names::{Device, Present, Quantity, SensorName};
use rinchmon_probe::sampler::Collectors;
use support::{texts, wait_for};

#[test]
fn a_name_that_finds_no_device_says_how_it_was_last_seen_and_why() {
    let machine = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(DESKTOP).with_file_name(DEVICE_IDS),
        machine.path(),
    )
    .unwrap();
    // wlp2s0, by its place: the key a card saves for it.
    let place = {
        let mut collectors = Collectors::new(&Source::at(machine.path()));
        let sample = collectors.take(Instant::now(), false);
        let interfaces = sample.interfaces.expect("the interfaces are listed");
        let wlp2s0 = interfaces
            .items()
            .iter()
            .find(|interface| interface.stat.name == "wlp2s0")
            .expect("the fixture's wlp2s0");
        Present::interface(wlp2s0).key().expect("wlp2s0 has a key")
    };
    let name = SensorName::new(Device::One(place), Quantity::NetRxRate).expect("a name");
    let layout = format!(
        "{}[[card]]\nid = \"wifi\"\n  [[card.line]]\n  widgets = [\n    \
         {{ type = \"text\", sensors = [\"{name}\", \"net:name=wlp9s0/rx-rate\"], \
         seen = [\"\", \"wlp9s0 · Old card\"] }},\n  ]\n",
        beside_load("wifi")
    );
    let folder = tempfile::tempdir().unwrap();
    let mut app = mounted(machine.path(), folder.path(), &layout);
    let lines = |app: &TestApp| texts(app, "[data-custom=wifi] .rinchmon-text-line");
    assert_eq!(
        texts(&app, "[data-custom=wifi] .rinchmon-panel-title"),
        ["wifi"],
        "a card with no title is titled by its id"
    );
    wait_for(&mut app, "wlp2s0's line", |app| {
        lines(app)
            .first()
            .is_some_and(|line| line.starts_with("wlp2s0"))
    });
    let before = lines(&app);
    assert_eq!(before.len(), 2, "{before:?}");
    assert_eq!(
        texts(&app, "[data-custom=wifi] .rinchmon-gone"),
        ["Old card (was wlp9s0): not present"],
        "as the file saw it"
    );

    // mon0 comes, on wlp2s0's device: the place names neither.
    let dev = machine.path().join("proc/net/dev");
    let base = std::fs::read_to_string(&dev).unwrap();
    add_monitor(machine.path());
    replace(&dev, &net_dev(&base, true, 1));
    wait_for(&mut app, "the place shared", |app| {
        lines(app)
            .first()
            .is_some_and(|line| line.contains("not present"))
    });
    assert_eq!(
        texts(&app, "[data-custom=wifi] .rinchmon-gone"),
        [
            "wlp2s0: not present; shares its place with mon0",
            "Old card (was wlp9s0): not present"
        ],
        "how it was last seen, and why it is not found"
    );
}

#[test]
fn a_name_that_finds_a_new_device_marks_where_its_line_began() {
    let machine = tempfile::tempdir().unwrap();
    copy_tree(Path::new(DESKTOP), machine.path()).unwrap();
    // The fixture was captured without nvme0n1's wwid: a real one has one.
    std::fs::write(
        machine.path().join("sys/class/block/nvme0n1/wwid"),
        "eui.0025385b71b0a1c2\n",
    )
    .unwrap();
    let layout = format!(
        "{}[[card]]\nid = \"drive\"\ntitle = \"Drive\"\n  [[card.line]]\n  widgets = [\n    \
         {{ type = \"graph\", sensors = [\"disk:wwid=eui.0025385b71b0a1c2/busy\"] }},\n  ]\n",
        beside_load("drive")
    );
    let folder = tempfile::tempdir().unwrap();
    let mut app = mounted(machine.path(), folder.path(), &layout);
    let began = |app: &TestApp| attribute(app, "[data-custom=drive] .rinchmon-began", "d");
    let gone = |app: &TestApp| {
        attribute(
            app,
            "[data-custom=drive] .rinchmon-legend-item",
            "data-gone",
        )
    };
    wait_for(&mut app, "the drive's line", |app| {
        lines_drawn(app, "drive")
    });
    assert_eq!(
        began(&app),
        [""],
        "a line that began with its sensor has no mark"
    );

    let diskstats = machine.path().join("proc/diskstats");
    let all = std::fs::read_to_string(&diskstats).unwrap();
    let without: String = all
        .split_inclusive('\n')
        .filter(|line| line.split_whitespace().nth(2) != Some("nvme0n1"))
        .collect();
    replace(&diskstats, &without);
    wait_for(&mut app, "the drive gone", |app| gone(app) == ["true"]);
    replace(&diskstats, &all);
    wait_for(&mut app, "the drive back", |app| gone(app) == ["false"]);
    wait_for(&mut app, "the mark", |app| {
        began(app).first().is_some_and(|d| d.starts_with('M'))
    });
}
