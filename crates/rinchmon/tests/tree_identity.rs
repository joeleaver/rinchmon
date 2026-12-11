//! A tree's rows are made once, for their identity, and kept: a sample
//! changes what a row shows, and a re-sort moves it, without making a new
//! node for it.

mod fixture;
#[expect(
    dead_code,
    reason = "this test samples slower than `mount`'s quick pace, so the helpers built on it go unused here"
)]
mod support;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rinchmon_probe::sampler::Config;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount_with, texts, wait_for};

/// Load's rows' names.
const LOAD_LABELS: &str = "[data-area=load] .rinchmon-apptree-label";

/// Konsole's first process in the desktop's fixture.
const KONSOLE: u32 = 2_574_662;

/// The node of each of Load's rows' names, by the name: a row made again
/// makes its name again.
fn nodes(app: &TestApp) -> HashMap<String, rinch::core::dom::NodeId> {
    texts(app, LOAD_LABELS)
        .into_iter()
        .zip(
            app.query_all(LOAD_LABELS)
                .iter()
                .map(rinch::core::dom::NodeHandle::node_id),
        )
        .collect()
}

/// The place of the first of Load's rows whose name holds `name`.
fn place(app: &TestApp, name: &str) -> Option<usize> {
    texts(app, LOAD_LABELS)
        .iter()
        .position(|label| label.contains(name))
}

/// Adds `ticks` of user time to process `pid` of `machine`, as if it ran.
fn run(machine: &Path, pid: u32, ticks: u64) -> std::io::Result<()> {
    let bad = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_owned());
    let path = machine.join(format!("proc/{pid}/stat"));
    let stat = std::fs::read_to_string(&path)?;
    let end = stat.rfind(')').ok_or_else(|| bad("a stat ends its name"))?;
    let (head, rest) = stat.split_at(end + 1);
    let mut fields: Vec<String> = rest.split_whitespace().map(str::to_owned).collect();
    // `utime` is the 14th field; the 3rd is the first after the name.
    let utime: u64 = fields
        .get(11)
        .and_then(|utime| utime.parse().ok())
        .ok_or_else(|| bad("a stat has its user time"))?;
    fields[11] = (utime + ticks).to_string();
    // Written whole and renamed in, so a sample never reads half of it.
    let building = machine.join(format!("proc/{pid}/.stat"));
    std::fs::write(&building, format!("{head} {}\n", fields.join(" ")))?;
    std::fs::rename(&building, &path)
}

#[test]
fn a_row_keeps_its_node_through_samples_and_re_sorts() {
    let machine = tempfile::tempdir().expect("a machine");
    copy_tree(Path::new(DESKTOP), machine.path()).expect("the desktop");
    // Slow enough samples that each sees Konsole's time go up many times
    // below, however the test's threads are scheduled.
    let config = Config {
        interval: Duration::from_millis(100),
        sensors_interval: Duration::from_millis(100),
    };
    let mut app = mount_with(&machine.path().to_string_lossy(), config);
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "Konsole's row", |app| {
        place(app, "Konsole").is_some()
    });
    let before = nodes(&app);
    let konsole = place(&app, "Konsole").expect("Konsole's row");
    assert!(konsole > 0, "Konsole, idle, is not first");

    // Konsole busier than anything on every sample from now on: it rises
    // to the top at the next re-sort.
    let stop = Arc::new(AtomicBool::new(false));
    let busy = {
        let (machine, stop) = (machine.path().to_owned(), Arc::clone(&stop));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                run(&machine, KONSOLE, 1_000).expect("Konsole ran");
                std::thread::sleep(Duration::from_millis(2));
            }
        })
    };
    wait_for(&mut app, "Konsole at the top", |app| {
        place(app, "Konsole") == Some(0)
    });
    stop.store(true, Ordering::Relaxed);
    busy.join().expect("Konsole's thread");

    // It is an app's row still, at the tree's top level.
    let depths = attributes(
        &app,
        "[data-area=load] .rinchmon-apptree-row[data-depth]",
        "data-depth",
    );
    assert_eq!(depths.first(), Some(&Some("0".to_owned())));

    // A row shown both times kept its node. (One that moved under
    // "Everything else" as Konsole rose is not shown the second time.)
    let after = nodes(&app);
    let both: Vec<_> = before
        .iter()
        .filter(|(name, _)| after.contains_key(*name))
        .collect();
    assert!(
        both.len() + 1 >= before.len(),
        "at most one row moved out of sight: before {before:?}, after {after:?}"
    );
    assert!(
        both.iter().any(|(name, _)| name.contains("Konsole")),
        "Konsole shown both times: before {before:?}, after {after:?}"
    );
    let kept = both
        .iter()
        .filter(|(name, node)| after.get(*name) == Some(node))
        .count();
    assert_eq!(
        kept,
        both.len(),
        "every row shown both times kept its node: before {before:?}, after {after:?}"
    );
}
