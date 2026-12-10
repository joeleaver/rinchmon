use std::io::ErrorKind;
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::Unavailable;
use rinchmon_probe::load_figures::Verdict;
use rinchmon_probe::sampler::Collectors;

use super::super::{CpuNow, Frame};
use super::LoadNow;

/// The desktop the probe's fixtures were captured on.
const DESKTOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
);

/// A frame whose CPUs are `busy` percent busy, with `cpus` online,
/// `waiting` threads waiting for one and `blocked` blocked on I/O.
fn frame(busy: f64, cpus: u32, waiting: f64, blocked: u64) -> Frame {
    Frame {
        cpu: Ok(CpuNow {
            busy: Some(busy),
            cores: cpus,
            runnable: 0,
            blocked,
        }),
        online: Ok(cpus),
        waiting: Ok(waiting),
        ..Frame::default()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn load_is_threads_using_waiting_and_blocked() {
    let load = frame(50.0, 32, 2.5, 1).load();
    assert!(close(load.using.unwrap(), 16.0));
    assert!(close(load.waiting.unwrap(), 2.5));
    assert!(close(load.io.unwrap(), 1.0));
    assert_eq!(load.capacity, Ok(32));
    let figures = load.figures.unwrap();
    assert!(close(f64::from(figures.total()), 19.5));
    let Verdict::Free(free) = figures.verdict() else {
        panic!("16 using and 2.5 waiting fit 32 CPUs");
    };
    assert!(close(f64::from(free), 16.0));
}

#[test]
fn load_over_capacity_counts_the_waiting() {
    let load = frame(100.0, 2, 0.5, 3).load();
    let Verdict::OverCapacity(over) = load.figures.unwrap().verdict() else {
        panic!("2 using and 0.5 waiting are past 2 CPUs");
    };
    assert!(close(f64::from(over), 0.5));
}

#[test]
fn a_missing_figure_leaves_the_others() {
    let why = Unavailable::Unreadable(ErrorKind::NotFound);
    let mut unread = frame(50.0, 4, 1.0, 0);
    unread.waiting = Err(Some(why));
    let load = unread.load();
    assert!(close(load.using.unwrap(), 2.0));
    assert_eq!(load.waiting, Err(Some(why)));
    assert!(load.io.is_ok());
    assert_eq!(load.figures.map(|_| ()), Err(Some(why)));

    let mut no_capacity = frame(50.0, 4, 1.0, 0);
    no_capacity.online = Err(Some(why));
    let load = no_capacity.load();
    assert_eq!(
        load.using,
        Err(Some(why)),
        "using is a share of the CPUs online"
    );
    assert!(load.waiting.is_ok() && load.io.is_ok());
}

#[test]
fn the_first_sample_has_no_rates_and_says_no_reason() {
    let mut first = frame(0.0, 4, 0.0, 0);
    first.cpu = first.cpu.map(|cpu| CpuNow { busy: None, ..cpu });
    first.waiting = Err(None);
    let load: LoadNow = first.load();
    assert_eq!((load.using, load.waiting), (Err(None), Err(None)));
    assert_eq!(load.figures.map(|_| ()), Err(None));
}

#[test]
fn the_host_and_its_mounts_come_from_the_sample() {
    let source = Source::at(DESKTOP);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    let mut frame = Frame::of(&collectors.take(start, false));
    assert_eq!(frame.host.name, "desktop");
    assert!(frame.host.uptime.is_ok());
    let points: Vec<&str> = frame
        .mounts
        .list
        .iter()
        .map(|m| m.head.key.as_str())
        .collect();
    assert_eq!(points, ["/", "/boot/efi", "/mnt/data"]);
    let root = &frame.mounts.list[0];
    assert_eq!(root.head.label, "/dev/nvme0n1p2");
    assert_eq!(root.head.extra, "xfs");
    assert!(
        root.values.usage.is_ok(),
        "the fixture's own root stands for `/`"
    );

    // A steady second sample leaves the list as it was.
    let generation = frame.mounts.generation;
    frame.fill(&collectors.take(start + Duration::from_secs(1), false));
    assert_eq!(frame.mounts.generation, generation);
    assert!(frame.waiting.is_ok(), "the second sample has a rate");
}
