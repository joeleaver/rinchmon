//! The moving fixture works on every fixture machine, not only the desktop
//! the memory tests use: a machine without a GPU, hwmon sensors or pressure
//! stall information has nothing of that kind to move, and the rest still
//! moves. The memory gauges wander around what was captured and never pass
//! the total, however many samples a test takes.

mod churn;
mod fixture;

use std::fs;
use std::path::Path;

use churn::Churn;
use fixture::DESKTOP;

/// Samples taken: more than any memory test takes, so a gauge that drifted
/// would show.
const STEPS: usize = 2_000;

#[test]
fn every_fixture_machine_churns() {
    let fixtures = Path::new(DESKTOP)
        .parent()
        .expect("the desktop fixture is in the fixtures directory");
    let mut machines = fs::read_dir(fixtures)
        .expect("the fixtures directory lists")
        .map(|entry| entry.expect("a fixture entry reads").path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    machines.sort();
    assert!(
        machines.len() > 1,
        "only {} fixture machines",
        machines.len()
    );

    for machine in machines {
        let name = machine.display();
        let mut churn = Churn::new(machine.to_str().expect("a UTF-8 fixture path"))
            .unwrap_or_else(|error| panic!("{name}: the copy was not made: {error}"));
        let stat = churn.path().join("proc/stat");
        let before = fs::read_to_string(&stat).ok();
        for _ in 0..STEPS {
            churn
                .step()
                .unwrap_or_else(|error| panic!("{name}: a step failed: {error}"));
        }
        if let Some(before) = before {
            let after = fs::read_to_string(&stat).expect("/proc/stat stays readable");
            assert_ne!(before, after, "{name}: /proc/stat did not move");
        }
        check_memory(churn.path(), &name.to_string());
    }
}

/// Each memory gauge in the copy at `root` is at most the total.
fn check_memory(root: &Path, name: &str) {
    let Ok(meminfo) = fs::read_to_string(root.join("proc/meminfo")) else {
        return;
    };
    let value = |field: &str| {
        meminfo.lines().find_map(|line| {
            let (key, rest) = line.split_once(':')?;
            (key == field).then(|| {
                rest.trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })?
        })
    };
    let Some(total) = value("MemTotal") else {
        return;
    };
    for gauge in ["MemFree", "MemAvailable", "Cached"] {
        if let Some(reading) = value(gauge) {
            assert!(
                reading <= total,
                "{name}: {gauge} reads {reading} kB, over MemTotal {total} kB"
            );
        }
    }
}
