//! A live figure keeps its place: when a sample changes how many digits a
//! figure has, what sits beside it stays where it was. The window is fed
//! the desktop fixture, then the same machine with smaller or larger
//! figures, and the neighbours' boxes are compared.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// Replaces `file` under `machine` whole, so the sampler never reads it
/// half written.
fn rewrite(machine: &Path, file: &str, contents: &str) -> std::io::Result<()> {
    let path = machine.join(file);
    let next = path.with_extension("next");
    std::fs::write(&next, contents)?;
    std::fs::rename(&next, &path)
}

/// A node to look at: the `.1`th, from 0, that the selector `.0` finds.
type Node = (&'static str, usize);

/// Where `node` starts, across and down.
fn place(app: &TestApp, (selector, n): Node) -> (f32, f32) {
    let found = app.query_all(selector);
    let node = found.get(n).unwrap_or_else(|| panic!("no {selector} #{n}"));
    let bounds = app.bounds(node);
    (bounds.x, bounds.y)
}

/// The text of `node`; empty while there is none.
fn text(app: &TestApp, (selector, n): Node) -> String {
    texts(app, selector).into_iter().nth(n).unwrap_or_default()
}

/// The machine's meminfo with 2 GiB of its 31 978 932 kB in use: the
/// rest free, and no cache.
fn two_gib_in_use(machine: &Path) -> std::io::Result<String> {
    let meminfo = std::fs::read_to_string(machine.join("proc/meminfo"))?;
    let free = 31_978_932 - 2 * 1024 * 1024;
    Ok(meminfo
        .lines()
        .map(|line| {
            let field = line.split(':').next().unwrap_or_default();
            match field {
                "MemFree" | "MemAvailable" => format!("{field}: {free} kB\n"),
                "Buffers" | "Cached" | "SReclaimable" => format!("{field}: 0 kB\n"),
                _ => format!("{line}\n"),
            }
        })
        .collect())
}

#[test]
fn a_figure_that_gains_or_loses_a_digit_moves_nothing_beside_it() {
    let machine = tempfile::tempdir().unwrap();
    copy_tree(Path::new(DESKTOP), machine.path()).unwrap();
    let mut app = mount(machine.path().to_str().unwrap());

    let memory = ("[data-area=mem] .rinchmon-figure", 0);
    let memory_unit = ("[data-area=mem] .rinchmon-unit", 0);
    // The first of the two memory dials, RAM's; swap's is the second.
    let dial = (
        ".rinchmon-glance-item[data-target=mem] .rinchmon-gauge-value",
        0,
    );
    let dial_unit = (
        ".rinchmon-glance-item[data-target=mem] .rinchmon-gauge-unit",
        0,
    );
    let pressure = ("[data-area=psi] .rinchmon-legend-value", 0);
    let pressure_next = ("[data-area=psi] .rinchmon-legend-item .rinchmon-swatch", 1);
    let gpu = ("[data-area=gpu] .rinchmon-figure", 1);
    let gpu_note = ("[data-area=gpu] .rinchmon-readout-note", 1);
    let gpu_busy = "sys/class/drm/card1/device/gpu_busy_percent";

    wait_for(&mut app, "the load", has_rates);
    // Each figure keeps its room.
    for (selector, n) in [memory, dial, pressure, gpu] {
        let style = attributes(&app, selector, "style").swap_remove(n);
        assert!(
            style
                .as_deref()
                .is_some_and(|style| style.starts_with("min-width: ")),
            "{selector}: {style:?}"
        );
    }

    // The fixture: 20.4 GiB of 30.5 in use (67 %), CPU pressure 5.6 %, and
    // the second GPU 4 % busy.
    wait_for(&mut app, "the fixture's figures", |app| {
        text(app, memory) == "20.4"
            && text(app, dial) == "67"
            && text(app, pressure) == "5.6%"
            && text(app, gpu) == "4"
    });
    let before = [
        place(&app, memory_unit),
        place(&app, dial_unit),
        place(&app, pressure_next),
        place(&app, gpu_note),
    ];

    // Then 2.0 GiB in use (7 %), CPU pressure 45.7 % and the GPU 100 %
    // busy: each figure a digit shorter or longer.
    rewrite(
        machine.path(),
        "proc/meminfo",
        &two_gib_in_use(machine.path()).unwrap(),
    )
    .unwrap();
    rewrite(
        machine.path(),
        "proc/pressure/cpu",
        "some avg10=45.67 avg60=4.64 avg300=3.27 total=2658364274\n\
         full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
    )
    .unwrap();
    rewrite(machine.path(), gpu_busy, "100\n").unwrap();
    wait_for(&mut app, "the changed figures", |app| {
        text(app, memory) == "2.0"
            && text(app, dial) == "7"
            && text(app, pressure) == "45.7%"
            && text(app, gpu) == "100"
    });
    let after = [
        place(&app, memory_unit),
        place(&app, dial_unit),
        place(&app, pressure_next),
        place(&app, gpu_note),
    ];

    let moved: Vec<_> = [
        "Memory's unit",
        "the dial's unit",
        "the next pressure",
        "the GPU's note",
    ]
    .into_iter()
    .zip(before.into_iter().zip(after))
    .filter(|(_, (before, after))| before != after)
    .collect();
    assert!(moved.is_empty(), "moved, from and to: {moved:?}");

    // With its two GPUs the strip draws its dials smaller: the second
    // GPU's busy dial still has room for 100 %, its widest figure.
    let dial = &app.query_all(".rinchmon-glance-pair .rinchmon-gauge")[2];
    let figure = &app.query_all(".rinchmon-glance-pair .rinchmon-gauge-figure")[2];
    assert_eq!(app.text(figure), "100%");
    let (dial, figure) = (app.bounds(dial), app.bounds(figure));
    assert!(dial.width < 80.0, "the smaller dial: {dial:?}");
    let digits = &app.query_all(".rinchmon-glance-pair .rinchmon-gauge-value")[2];
    let unit = &app.query_all(".rinchmon-glance-pair .rinchmon-gauge-unit")[2];
    let (digits, unit) = (app.bounds(digits), app.bounds(unit));
    assert!(
        digits.x >= dial.x && unit.x + unit.width <= dial.x + dial.width,
        "100 % within its dial: {digits:?} {unit:?} in {dial:?} ({figure:?})"
    );
}
