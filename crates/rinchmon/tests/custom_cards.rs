//! The layout file's own cards in the window: every widget kind with its
//! options, the ready-made Each disk and Each interface on a desktop and
//! on a server, the note on a widget past the cap of graphed series, and
//! ranked bars in their order. Devices that come and go are
//! `custom_cards_devices`'s.

mod custom_window;
#[expect(
    dead_code,
    reason = "the layout of every widget is shared with steady_frame, which draws it by hand; this one mounts it"
)]
mod every_widget;
mod fixture;
#[expect(
    dead_code,
    reason = "the shared test helpers are compiled into each test target, and this one uses only some"
)]
mod support;

use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use custom_window::{attribute, beside_load, lines_drawn, mounted, replace};
use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use rinchmon::custom::MAX_KEPT;
use rinchmon::widget::MAX_GRAPHED;
use support::{has_rates, texts, wait_for};

/// A server with two disks in RAID under LVM and LUKS.
const SERVER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/server-lvm-raid-luks"
);

/// The desktop's interfaces, as the kernel lists them.
const INTERFACES: [&str; 7] = [
    "lo",
    "eno1",
    "wlp10s0",
    "lxcbr0",
    "br-0f9292ae80af",
    "docker0",
    "veth8f36db8",
];

#[test]
fn every_widget_kind_is_drawn_with_its_options() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = mounted(Path::new(DESKTOP), folder.path(), &every_widget::text());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the graphs' lines", |app| {
        lines_drawn(app, "graphs")
    });
    assert_eq!(
        texts(&app, "[data-area=custom] .rinchmon-panel-title"),
        ["Graphs", "Lists", "Each disk", "Each interface"]
    );
    let kinds = |id: &str| {
        attribute(
            &app,
            &format!("[data-custom={id}] .rinchmon-widget"),
            "data-widget",
        )
    };
    assert_eq!(kinds("graphs"), ["graph", "graph", "graph"]);
    assert_eq!(
        kinds("lists"),
        ["multiples", "ranked", "text", "unsupported", "unsupported"]
    );
    assert_eq!(
        attribute(
            &app,
            "[data-custom=graphs] .rinchmon-widget-graph",
            "data-height"
        ),
        ["l", "m", "s"]
    );
    assert_eq!(
        texts(&app, "[data-custom=lists] .rinchmon-unknown"),
        [
            "Not supported by this version",
            "Can't be shown: a graph names 1 to 8 sensors"
        ]
    );

    // Two quantities, so each is named with its noun; the missing disk
    // with how it was last seen.
    let legend = texts(&app, "[data-custom=graphs] .rinchmon-legend-label");
    assert_eq!(legend[..2], ["All disks read", "All disks write"]);
    assert_eq!(legend[2], "All interfaces");
    assert_eq!(
        texts(&app, "[data-custom=graphs] .rinchmon-gone"),
        ["Gone SSD 1TB (was nvme9n1): not present"]
    );

    // The lowest of the whole disks, by model: all idle, so the first
    // wanted, nvme0n1.
    let ranks = texts(&app, "[data-custom=lists] .rinchmon-rank-name")
        .into_iter()
        .zip(attribute(
            &app,
            "[data-custom=lists] .rinchmon-rank",
            "style",
        ))
        .collect::<Vec<_>>();
    assert_eq!(
        ranks,
        [
            ("SLEG-860-2TBI-S58".to_owned(), "order: 0".to_owned()),
            (
                "Micron MTFDKBA1T0TFH".to_owned(),
                "display: none".to_owned()
            ),
        ]
    );

    // Every interface's tile, two to a row, each on its own scale.
    assert_eq!(
        attribute(&app, "[data-custom=lists] .rinchmon-multiples", "style"),
        ["grid-template-columns: repeat(2, minmax(0, 1fr))"]
    );
    assert_eq!(
        texts(&app, "[data-custom=lists] .rinchmon-tile-name"),
        INTERFACES
    );
    // Totals and a selector's physical interfaces, each with its noun.
    assert_eq!(
        texts(&app, "[data-custom=lists] .rinchmon-text-name"),
        [
            "All disks read",
            "All interfaces sent",
            "eno1 received",
            "wlp10s0 received"
        ]
    );
}

/// The names on Each disk's tiles and bars, and on Each interface's, on
/// the machine at `root`.
fn ready_made(root: &Path) -> [Vec<String>; 4] {
    let folder =
        tempfile::tempdir().unwrap_or_else(|error| panic!("a temporary directory: {error}"));
    let mut app = mounted(root, folder.path(), &every_widget::text());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the ready-made cards' tiles", |app| {
        !app.query_all("[data-custom=each-disk] .rinchmon-tile")
            .is_empty()
    });
    ["each-disk", "each-interface"]
        .into_iter()
        .flat_map(|id| {
            [
                texts(&app, &format!("[data-custom={id}] .rinchmon-tile-name")),
                texts(&app, &format!("[data-custom={id}] .rinchmon-rank-name")),
            ]
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_else(|names: Vec<_>| panic!("four lists, not {}", names.len()))
}

#[test]
fn each_disk_and_each_interface_on_a_desktop_and_a_server() {
    // The desktop: two NVMe drives, and loop devices and zram that are not
    // drives; a wired and a wireless interface beside bridges and virtual
    // ones.
    let [disks, bars, interfaces, interface_bars] = ready_made(Path::new(DESKTOP));
    assert_eq!(disks, ["nvme0n1", "nvme1n1"], "the whole disks");
    let every_device = [
        "loop0",
        "loop1",
        "loop2",
        "loop3",
        "loop4",
        "loop5",
        "loop6",
        "loop7",
        "nvme0n1",
        "nvme0n1p1",
        "nvme0n1p2",
        "nvme1n1",
        "nvme1n1p1",
        "zram0",
        "loop8",
        "loop9",
        "loop10",
        "loop11",
        "loop12",
        "loop13",
        "loop14",
        "loop15",
        "loop16",
        "loop17",
        "loop18",
        "loop19",
        "loop20",
        "loop21",
    ];
    assert_eq!(
        bars,
        [every_device, every_device].concat(),
        "reads, then writes"
    );
    assert_eq!(interfaces, ["eno1", "wlp10s0"], "the physical interfaces");
    assert_eq!(interface_bars, [INTERFACES, INTERFACES].concat());

    // The server: two SATA disks, their partitions, RAID and LVM over LUKS
    // on them; two wired interfaces.
    let [disks, bars, interfaces, interface_bars] = ready_made(Path::new(SERVER));
    assert_eq!(disks, ["sda", "sdb"]);
    let every_device = [
        "sda", "sda1", "sda2", "sdb", "sdb1", "sdb2", "md0", "md1", "dm-0", "dm-1", "dm-2", "dm-3",
    ];
    assert_eq!(bars, [every_device, every_device].concat());
    assert_eq!(interfaces, ["eno1", "eno2"]);
    let every_interface = ["lo", "eno1", "eno2"];
    assert_eq!(interface_bars, [every_interface, every_interface].concat());
}

#[test]
fn a_widget_past_the_cap_of_graphed_series_says_so() {
    // Graphs of disks no machine has, each keeping a ring all the same:
    // one series more than the cap holds, and the rest of its graph.
    let graphs = MAX_KEPT / MAX_GRAPHED + 1;
    let mut layout = beside_load("many");
    layout.push_str("[[card]]\nid = \"many\"\ntitle = \"Many\"\n");
    for graph in 0..graphs {
        let names: Vec<String> = (0..MAX_GRAPHED)
            .map(|which| {
                format!(
                    "\"disk:wwid=eui.{:016x}/busy\"",
                    graph * MAX_GRAPHED + which + 1
                )
            })
            .collect();
        writeln!(
            layout,
            "  [[card.line]]\n  widgets = [{{ type = \"graph\", sensors = [{}] }}]",
            names.join(", ")
        )
        .unwrap();
    }
    let folder = tempfile::tempdir().unwrap();
    let mut app = mounted(Path::new(DESKTOP), folder.path(), &layout);
    let notes = |app: &TestApp| {
        texts(app, "[data-custom=many] .rinchmon-widget-note")
            .into_iter()
            .filter(|note| !note.is_empty())
            .collect::<Vec<_>>()
    };
    wait_for(&mut app, "the note", |app| !notes(app).is_empty());
    let asked = graphs * MAX_GRAPHED;
    assert_eq!(
        notes(&app),
        [format!(
            "too many graphed series: showing the first {MAX_KEPT} of {asked}"
        )],
        "only the widget with series past the cap says so"
    );
    let hidden = attribute(&app, "[data-custom=many] .rinchmon-widget-note", "style");
    assert_eq!(
        hidden
            .iter()
            .filter(|style| *style == "display: none")
            .count(),
        graphs - 1
    );
}

/// `diskstats`, with `more` sectors read by `disk`.
fn reading(diskstats: &str, disk: &str, more: u64) -> String {
    let mut text = String::new();
    for line in diskstats.lines() {
        let mut fields: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        if fields.get(2).map(String::as_str) == Some(disk) {
            let sectors = fields[5]
                .parse::<u64>()
                .unwrap_or_else(|error| panic!("{disk}'s sectors read: {error}"));
            fields[5] = (sectors + more).to_string();
        }
        writeln!(text, "{}", fields.join(" "))
            .unwrap_or_else(|error| panic!("a line written: {error}"));
    }
    text
}

/// Sets its flag when dropped.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn ranked_bars_are_drawn_busiest_first() {
    let machine = tempfile::tempdir().unwrap();
    copy_tree(Path::new(DESKTOP), machine.path()).unwrap();
    let layout = format!(
        "{}[[card]]\nid = \"reads\"\n  [[card.line]]\n  widgets = [\n    \
         {{ type = \"ranked\", sensors = [\"disk:*/read-rate\"], filter = \"whole-disk\" }},\n  ]\n",
        beside_load("reads")
    );
    let folder = tempfile::tempdir().unwrap();
    let mut app = mounted(machine.path(), folder.path(), &layout);
    wait_for(&mut app, "rates", has_rates);
    let diskstats = machine.path().join("proc/diskstats");
    let all = std::fs::read_to_string(&diskstats).unwrap();
    let places = |app: &TestApp| attribute(app, "[data-custom=reads] .rinchmon-rank", "style");
    // nvme1n1, wanted second, reads while nvme0n1 does not: more often
    // than the sampler samples, so each sample sees it read.
    let reading_stops = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut read = 0;
            while !reading_stops.load(Ordering::Relaxed) {
                read += 4_096;
                replace(&diskstats, &reading(&all, "nvme1n1", read));
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        // Stops the reading even when the wait fails, so the scope ends.
        let _stop = Stop(&reading_stops);
        wait_for(&mut app, "nvme1n1 ranked first", |app| {
            places(app) == ["order: 1", "order: 0"]
        });
    });
    let bars = app.query_all("[data-custom=reads] .rinchmon-rank");
    let (nvme0n1, nvme1n1) = (app.bounds(&bars[0]), app.bounds(&bars[1]));
    assert!(
        nvme1n1.y + nvme1n1.height <= nvme0n1.y + 0.5,
        "nvme1n1's bar {nvme1n1:?} is drawn above nvme0n1's {nvme0n1:?}"
    );
}
