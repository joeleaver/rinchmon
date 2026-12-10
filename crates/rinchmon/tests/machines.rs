//! The window on every whole fixture machine ([`MACHINES`]): what each has
//! is shown, under the kernel's names, and what it lacks is left out or a
//! dash with the reason, never a panic or a made-up zero.
//!
//! To add a machine, put its fixture under
//! `crates/rinchmon-probe/tests/fixtures/<kind-of-machine>/` (complete
//! enough for every collector; see the READMEs beside the others), add it to
//! the probe's `tests/support/mod.rs` and `tests/machines.rs`, and add a
//! [`Machine`] here.

#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts its own table of machines, never a copied tree"
)]
mod fixture;
mod support;

use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// What the window shows of one fixture machine.
struct Machine {
    /// Its directory under the probe's `tests/fixtures/`.
    name: &'static str,
    /// Its threads, as the Load card counts them.
    threads: u32,
    /// The disks the Disks card lists, by the kernel's names.
    disks: &'static [&'static str],
    /// The interfaces the Network card lists, by the kernel's names.
    interfaces: &'static [&'static str],
    /// How many GPU cards it has.
    gpus: usize,
    /// The labels of the CPU's temperatures; empty when it has none.
    cpu_temperatures: &'static [&'static str],
    /// The headings of the Temperatures card's other groups, in order.
    other_temperatures: &'static [&'static str],
}

impl Machine {
    /// The path of its fixture.
    fn path(&self) -> String {
        format!(
            "{}/../rinchmon-probe/tests/fixtures/{}",
            env!("CARGO_MANIFEST_DIR"),
            self.name
        )
    }
}

/// Every whole fixture machine.
const MACHINES: [Machine; 4] = [
    Machine {
        name: "desktop-32-threads",
        threads: 32,
        disks: &["nvme0n1", "nvme1n1"],
        interfaces: &["eno1", "wlp10s0"],
        gpus: 2,
        cpu_temperatures: &["Tctl", "Tccd1", "Tccd2"],
        other_temperatures: &[
            "Drives",
            "GPU · card0",
            "GPU · card1",
            "Memory · hwmon3",
            "Memory · hwmon4",
        ],
    },
    Machine {
        name: "vm-2-threads",
        threads: 2,
        disks: &["vda"],
        interfaces: &["enp1s0"],
        gpus: 0,
        cpu_temperatures: &[],
        other_temperatures: &[],
    },
    Machine {
        name: "arm-board-openrc",
        threads: 4,
        disks: &["mmcblk0"],
        interfaces: &["eth0", "wlan0"],
        gpus: 0,
        cpu_temperatures: &["cpu-thermal"],
        other_temperatures: &["soc_thermal · hwmon0", "gpu-thermal · thermal_zone1"],
    },
    Machine {
        name: "server-lvm-raid-luks",
        threads: 8,
        disks: &["sda", "sdb"],
        interfaces: &["eno1", "eno2"],
        gpus: 0,
        cpu_temperatures: &["Package id 0", "Core 0", "Core 1", "Core 2", "Core 3"],
        other_temperatures: &["acpitz · hwmon0"],
    },
];

/// The names leading the rows of the card `area` lists items on.
fn named(app: &TestApp, area: &str) -> Vec<String> {
    texts(app, &format!("[data-area={area}] [data-unknown]"))
        .into_iter()
        .map(|text| text.split(" · ").next().unwrap_or_default().to_owned())
        .collect()
}

/// Whether the Temperatures card shows what the sensors read: its rows, or
/// that there are none.
fn temperatures_shown(app: &TestApp) -> bool {
    !app.query_all(".rinchmon-temp-row").is_empty()
        || attributes(app, ".rinchmon-temps-none", "style")
            .first()
            .is_some_and(|style| style.as_deref() != Some("display: none"))
}

/// Checks the window on `machine`, naming it in every failure.
fn check(machine: &Machine) {
    let name = machine.name;
    let mut app = mount(&machine.path());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the temperatures", temperatures_shown);
    wait_for(&mut app, "the GPU cards", |app| {
        app.query_all("[data-area=gpu]").len() == machine.gpus
    });

    assert_eq!(
        texts(&app, "[data-area=load] .rinchmon-unit"),
        [format!("of {} threads", machine.threads)],
        "{name}"
    );
    assert_eq!(named(&app, "disk"), machine.disks, "{name}");
    assert_eq!(named(&app, "net"), machine.interfaces, "{name}");

    let headings = texts(&app, ".rinchmon-temp-device");
    let groups = texts(&app, ".rinchmon-temp-group");
    let cpu = headings.iter().position(|heading| heading == "CPU");
    // One CPU group at most: a sensor two sources read (a CPU's thermal
    // zone and its hwmon chip) must not make a second.
    let cpu_groups = headings.iter().filter(|heading| *heading == "CPU").count();
    let expected_groups = usize::from(!machine.cpu_temperatures.is_empty());
    assert_eq!(cpu_groups, expected_groups, "{name}: {headings:?}");
    if machine.cpu_temperatures.is_empty() {
        assert_eq!(cpu, None, "{name}: {headings:?}");
    } else {
        let cpu = cpu.unwrap_or_else(|| panic!("{name}: no CPU group in {headings:?}"));
        for label in machine.cpu_temperatures {
            assert!(
                groups[cpu].contains(label),
                "{name}: {label} in {:?}",
                groups[cpu]
            );
        }
    }
    let others: Vec<_> = headings
        .iter()
        .filter(|heading| *heading != "CPU")
        .collect();
    assert_eq!(others, machine.other_temperatures, "{name}");

    // Every dash says why: a value this machine lacks is unavailable, with
    // the reason, never a zero in its place.
    for selector in [
        ".rinchmon-legend-value",
        ".rinchmon-figure",
        ".rinchmon-temp-value",
    ] {
        for (text, title) in texts(&app, selector)
            .into_iter()
            .zip(attributes(&app, selector, "title"))
        {
            if text == "–" {
                assert!(
                    title
                        .as_deref()
                        .is_some_and(|title| title.starts_with("Not available: ")),
                    "{name}: a dash in {selector} without its reason"
                );
            }
        }
    }
}

#[test]
fn every_machine_shows_what_it_has() {
    // One after another: each window samples on threads of its own.
    for machine in &MACHINES {
        check(machine);
    }
}
