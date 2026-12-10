//! The moving fixture works on every fixture machine, not only the desktop
//! the memory tests use: a machine without a GPU, hwmon sensors or pressure
//! stall information has nothing of that kind to move, and the rest still
//! moves. The memory gauges stay within a tenth of what was captured and
//! never pass the total, however many samples a test takes.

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
        check_memory(&machine, churn.path(), &name.to_string());
    }
}

/// Each memory gauge in the copy at `root` is within a tenth either way of
/// what the fixture at `machine` captured, and at most the total.
fn check_memory(machine: &Path, root: &Path, name: &str) {
    let (Some(captured), Some(moved)) = (meminfo(machine), meminfo(root)) else {
        return;
    };
    let total = field(&captured, "MemTotal").unwrap_or(u64::MAX);
    for gauge in ["MemFree", "MemAvailable", "Cached"] {
        let (Some(base), Some(reading)) = (field(&captured, gauge), field(&moved, gauge)) else {
            continue;
        };
        let wander = base / 10;
        assert!(
            reading >= base - wander && reading <= base + wander && reading <= total,
            "{name}: {gauge} reads {reading} kB after {STEPS} samples, from {base} kB \
             captured (total {total} kB)"
        );
    }
}

/// The `/proc/meminfo` under `root`, if it has one.
fn meminfo(root: &Path) -> Option<String> {
    fs::read_to_string(root.join("proc/meminfo")).ok()
}

/// The value in kB of `name` in a `/proc/meminfo`.
fn field(meminfo: &str, name: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let (key, rest) = line.split_once(':')?;
        if key != name {
            return None;
        }
        rest.trim().trim_end_matches("kB").trim().parse().ok()
    })
}
