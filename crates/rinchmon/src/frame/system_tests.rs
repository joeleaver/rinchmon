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
/// `runnable` threads on the run queues and `blocked` blocked on I/O.
fn frame(busy: f64, cpus: u32, runnable: u64, blocked: u64) -> Frame {
    Frame {
        cpu: Ok(CpuNow {
            busy: Some(busy),
            cores: cpus,
            runnable,
            blocked,
        }),
        online: Ok(cpus),
        ..Frame::default()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn load_is_threads_using_ready_and_blocked() {
    let load = frame(50.0, 32, 35, 1).load();
    assert!(close(load.using.unwrap(), 16.0));
    assert!(close(load.waiting.unwrap(), 3.0), "35 runnable on 32 CPUs");
    assert!(close(load.io.unwrap(), 1.0));
    assert_eq!(load.capacity, Ok(32));
    let figures = load.figures.unwrap();
    assert!(close(f64::from(figures.total()), 20.0));
    let Verdict::Free(free) = figures.verdict() else {
        panic!("16 using and 3 ready fit 32 CPUs");
    };
    assert!(close(f64::from(free), 16.0));
}

#[test]
fn fewer_runnable_than_cpus_is_none_waiting() {
    let load = frame(10.0, 32, 5, 0).load();
    assert_eq!(load.waiting, Ok(0.0));
}

#[test]
fn load_over_capacity_counts_the_ready() {
    let load = frame(100.0, 2, 3, 3).load();
    let Verdict::OverCapacity(over) = load.figures.unwrap().verdict() else {
        panic!("2 using and 1 ready are past 2 CPUs");
    };
    assert!(close(f64::from(over), 1.0));
}

#[test]
fn a_missing_figure_leaves_the_others() {
    let why = Unavailable::Unreadable(ErrorKind::NotFound);
    let mut no_capacity = frame(50.0, 4, 6, 0);
    no_capacity.online = Err(Some(why));
    let load = no_capacity.load();
    assert_eq!(
        load.using,
        Err(Some(why)),
        "using is a share of the CPUs online"
    );
    assert_eq!(load.waiting, Err(Some(why)), "so is ready beyond them");
    assert!(load.io.is_ok());
    assert_eq!(load.figures.map(|_| ()), Err(Some(why)));

    let mut no_stat = frame(50.0, 4, 6, 0);
    no_stat.cpu = Err(why);
    let load = no_stat.load();
    assert_eq!((load.waiting, load.io), (Err(Some(why)), Err(Some(why))));
}

#[test]
fn the_first_sample_has_no_rates_but_a_count() {
    let mut first = frame(0.0, 4, 6, 0);
    first.cpu = first.cpu.map(|cpu| CpuNow { busy: None, ..cpu });
    let load: LoadNow = first.load();
    assert_eq!(load.using, Err(None));
    assert_eq!(load.waiting, Ok(2.0), "a snapshot needs no sample before");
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
    assert!(frame.load().waiting.is_ok(), "ready beyond the CPUs");
}
