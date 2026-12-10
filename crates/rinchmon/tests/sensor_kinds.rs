//! The Temperatures card on machines whose sensors are of every kind the
//! window knows, and of none: a chip is classed by its parent device or its
//! driver's documented role, and anything else is listed under its own
//! name, in a neutral colour, never guessed at.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// The hand-built 2-thread virtual machine, which has no sensor at all.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// A hwmon chip to add to a machine.
struct Chip<'a> {
    /// Its directory's name (`hwmon8`).
    id: &'a str,
    /// Its driver's name.
    name: &'a str,
    /// The subsystem its device is in (`bus/platform`).
    subsystem: &'a str,
    /// Its temperatures' labels and millidegrees.
    temperatures: &'a [(&'a str, u32)],
}

/// A copy of `base`, with `chips` added to it.
fn machine(base: &str, chips: &[Chip<'_>]) -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(base), machine.path())?;
    for chip in chips {
        let dir = machine.path().join("sys/class/hwmon").join(chip.id);
        std::fs::create_dir_all(dir.join("device"))?;
        std::fs::write(dir.join("name"), format!("{}\n", chip.name))?;
        std::os::unix::fs::symlink(
            format!("../../../../../{}", chip.subsystem),
            dir.join("device/subsystem"),
        )?;
        for (index, (label, millidegrees)) in chip.temperatures.iter().enumerate() {
            let index = index + 1;
            std::fs::write(dir.join(format!("temp{index}_label")), format!("{label}\n"))?;
            std::fs::write(
                dir.join(format!("temp{index}_input")),
                format!("{millidegrees}\n"),
            )?;
        }
    }
    Ok(machine)
}

/// The window on `machine`, once it has drawn its temperature rows.
fn mounted(machine: &tempfile::TempDir) -> TestApp {
    let mut app = mount(&machine.path().to_string_lossy());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "temperature rows", |app| {
        !app.query_all(".rinchmon-temp-row").is_empty()
    });
    app
}

/// Each temperature row's name and whether it is graphed.
fn rows(app: &TestApp) -> Vec<(String, Option<String>)> {
    texts(app, ".rinchmon-temp-name")
        .into_iter()
        .zip(attributes(app, ".rinchmon-temp-row", "data-graphed"))
        .collect()
}

#[test]
fn a_machine_whose_sensors_are_all_unclassified_lists_and_graphs_them() {
    let machine = machine(
        SMALL_VM,
        &[
            Chip {
                id: "hwmon0",
                name: "acpitz",
                subsystem: "bus/acpi",
                temperatures: &[("temp1", 27_800)],
            },
            Chip {
                id: "hwmon1",
                name: "nct6798",
                subsystem: "bus/platform",
                temperatures: &[("SYSTIN", 35_000), ("CPUTIN", 41_000)],
            },
        ],
    )
    .expect("the machine");
    let app = mounted(&machine);
    assert_eq!(
        texts(&app, ".rinchmon-temp-device"),
        ["acpitz · hwmon0", "nct6798 · hwmon1"],
        "each under its own name"
    );
    // The hottest of them gets the graph's one line, as no other kind has
    // a sensor.
    assert_eq!(
        rows(&app),
        [
            ("temp1".to_owned(), Some("no".to_owned())),
            ("SYSTIN".to_owned(), Some("no".to_owned())),
            ("CPUTIN".to_owned(), Some("yes".to_owned())),
        ]
    );
    let swatches = attributes(&app, ".rinchmon-temp-row .rinchmon-swatch", "style");
    assert_eq!(
        swatches[2].as_deref(),
        Some("background: var(--rinchmon-color-temp-other)")
    );
    // "CPUTIN" is not taken to be the CPU: no CPU badge.
    let badges = attributes(&app, ".rinchmon-subdial", "style");
    assert!(
        badges
            .iter()
            .all(|style| style.as_deref() == Some("display: none")),
        "{badges:?}"
    );
}

#[test]
fn an_unknown_driver_beside_known_ones_is_listed_but_not_graphed() {
    let machine = machine(
        DESKTOP,
        &[Chip {
            id: "hwmon8",
            name: "it8628",
            subsystem: "bus/platform",
            temperatures: &[("temp1", 99_000)],
        }],
    )
    .expect("the machine");
    let app = mounted(&machine);
    let titles = texts(&app, ".rinchmon-temp-device");
    assert!(titles.contains(&"CPU".to_owned()), "{titles:?}");
    assert!(titles.contains(&"it8628 · hwmon8".to_owned()), "{titles:?}");
    let unknown = rows(&app)
        .into_iter()
        .zip(texts(&app, ".rinchmon-temp-value"))
        .find(|(_, value)| value == "99°")
        .expect("the unknown chip's row");
    assert_eq!(
        unknown.0.1.as_deref(),
        Some("no"),
        "the hottest, but of no known kind"
    );
    // The CPU's badge is there: k10temp's role is documented.
    let badges = attributes(&app, ".rinchmon-subdial", "style");
    assert_ne!(badges[0].as_deref(), Some("display: none"));
}
