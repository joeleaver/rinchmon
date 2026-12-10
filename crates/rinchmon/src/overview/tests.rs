//! The mapping from samples to what the graphs draw, on the probe's fixture
//! of a real desktop.

use std::io::ErrorKind;
use std::time::{Duration, Instant};

use rinchmon_probe::sampler::{Collectors, Config};
use rinchmon_probe::{Source, Unavailable};

use super::feed::{Feed, Pick};
use super::frame::{Frame, Head, Item, Row};
use super::live::{reasons, reasons_hold, record};
use super::sensor_capacity;
use crate::app::HISTORY_CAPACITY;
use crate::graph::Samples;

/// The probe's fixture of a 32-thread desktop with two GPUs.
fn desktop() -> Source {
    Source::at(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rinchmon-probe/tests/fixtures/desktop-32-threads"
    ))
}

/// The first two frames of the desktop, a second apart, sensors read on the
/// first only.
fn frames() -> (Frame, Frame) {
    let mut collectors = Collectors::new(&desktop());
    let at = Instant::now();
    let first = Frame::from_sample(&collectors.take(at, true));
    let second = Frame::from_sample(&collectors.take(at + Duration::from_secs(1), false));
    (first, second)
}

/// `kib` KiB in bytes, as a graph value.
fn kib(kib: u32) -> f64 {
    f64::from(kib) * 1024.0
}

/// The keys of `items`.
fn keys(items: &Result<Vec<Item>, Unavailable>) -> Vec<&str> {
    items
        .as_ref()
        .unwrap()
        .iter()
        .map(|item| item.head.key.as_str())
        .collect()
}

/// Whether every value of `row` is missing, for `reason`.
fn all_missing(row: &Row, reason: Option<Unavailable>) -> bool {
    row.values.iter().all(|value| value.is_nan()) && row.reasons.iter().all(|r| *r == reason)
}

#[test]
fn the_first_frame_has_no_rates_yet() {
    let (first, _) = frames();
    assert!(all_missing(&first.cpu, None), "{:?}", first.cpu);
    let cores = first.cores.unwrap();
    assert_eq!(cores.len(), 32);
    assert_eq!(cores[31].id, 31);
    assert!(cores.iter().all(|core| core.busy.is_nan()));
    for item in first
        .disks
        .unwrap()
        .iter()
        .chain(&first.interfaces.unwrap())
    {
        assert!(all_missing(&item.row, None), "{item:?}");
    }
}

#[test]
fn rates_come_with_the_second_frame() {
    let (_, second) = frames();
    assert_eq!(second.cpu.values, [0.0; 5]);
    assert_eq!(second.cpu.reasons, [None; 5]);
    assert!(second.cores.unwrap().iter().all(|core| core.busy == 0.0));
    let disks = second.disks.unwrap();
    assert!(disks.iter().all(|disk| disk.row.values == [0.0, 0.0]));
    assert_eq!(second.sensors, None);
}

#[test]
fn memory_is_stacked_to_the_total() {
    let (first, _) = frames();
    let free = 3_242_256;
    let cache = 4 + 6_086_076 + 1_301_448;
    let dirty = 27_380 + 188;
    let total = 31_978_932;
    assert_eq!(
        first.memory.values,
        [
            kib(total - free - cache),
            kib(cache - dirty),
            kib(dirty),
            kib(free)
        ]
    );
    assert_eq!(first.memory.values.iter().sum::<f64>(), kib(total));
    let summary = first.memory_summary.unwrap();
    assert_eq!(summary.total, 32_746_426_368);
    assert_eq!(summary.available, 8_094_868 * 1024);
}

#[test]
fn swap_counts_every_device_and_what_zram_holds() {
    let (first, _) = frames();
    assert_eq!(
        first.swap.values,
        [
            kib(7_115_600 + 15_600_452),
            15_474_147_328.0,
            4_163_956_736.0
        ]
    );
    assert_eq!(first.swap.reasons, [None; 3]);
}

#[test]
fn pressure_is_some_avg10_in_percent() {
    let (first, _) = frames();
    let expected = [5.56, 3.57, 7.20];
    for (value, expected) in first.pressure.values.iter().zip(expected) {
        assert!((value - expected).abs() < 1e-4, "{value} for {expected}");
    }
}

#[test]
fn only_whole_disks_and_physical_interfaces_are_shown() {
    let (first, _) = frames();
    assert_eq!(keys(&first.disks), ["nvme0n1", "nvme1n1"]);
    let titles: Vec<String> = first
        .disks
        .unwrap()
        .into_iter()
        .map(|disk| disk.head.title)
        .collect();
    assert_eq!(
        titles,
        [
            "nvme0n1 · SLEG-860-2TBI-S58",
            "nvme1n1 · Micron MTFDKBA1T0TFH"
        ]
    );
    let mut interfaces = keys(&first.interfaces);
    interfaces.sort_unstable();
    assert_eq!(interfaces, ["eno1", "wlp10s0"]);
}

#[test]
fn each_gpu_has_its_graphs_and_its_chip_is_not_a_sensor() {
    let (first, _) = frames();
    let gpus = first.gpus.unwrap();
    let cards: Vec<&str> = gpus.iter().map(|gpu| gpu.head.key.as_str()).collect();
    assert_eq!(cards, ["card0", "card1"]);
    let discrete = &gpus[1];
    assert_eq!(discrete.head.title, "card1 · amdgpu (1002:7550)");
    assert_eq!(discrete.head.labels, ["edge", "junction", "mem"]);
    assert_eq!(discrete.temperatures.values.len(), 3);
    assert!(discrete.temperatures.values.iter().all(|t| t.is_finite()));
    assert_eq!(discrete.vram.values.len(), 2);
    assert_eq!(discrete.busy.values.len(), 1);
    assert_eq!(discrete.power.values.len(), 1);

    let sensors = first.sensors.unwrap();
    assert_eq!(
        keys(&sensors),
        ["hwmon0", "hwmon1", "hwmon2", "hwmon3", "hwmon4"]
    );
    let chip = &sensors.as_ref().unwrap()[2];
    assert_eq!(chip.head.title, "k10temp · hwmon2");
    assert_eq!(chip.row.values.len(), chip.head.labels.len());
}

#[test]
fn a_failed_collector_is_missing_with_its_reason() {
    let mut collectors = Collectors::new(&Source::at("/nonexistent/rinchmon-overview-test"));
    let frame = Frame::from_sample(&collectors.take(Instant::now(), true));
    let gone = Unavailable::Unreadable(ErrorKind::NotFound);
    assert!(all_missing(&frame.cpu, Some(gone)));
    assert!(all_missing(&frame.memory, Some(gone)));
    assert!(all_missing(&frame.pressure, Some(gone)));
    assert_eq!(frame.cores, Err(gone));
    assert_eq!(frame.disks, Err(gone));
    assert_eq!(
        Feed::Disk("nvme0n1".to_owned()).pick(&frame),
        Pick::Missing(Some(gone))
    );
}

#[test]
fn a_feed_picks_its_row() {
    let (first, second) = frames();
    assert_eq!(Feed::Cpu.pick(&second), Pick::Row(&second.cpu));
    let disk = Feed::Disk("nvme1n1".to_owned());
    assert_eq!(
        disk.pick(&second),
        Pick::Row(&second.disks.as_ref().unwrap()[1].row)
    );
    assert_eq!(
        Feed::Disk("sda".to_owned()).pick(&second),
        Pick::Missing(None)
    );
    let temperatures = Feed::GpuTemperatures("card1".to_owned());
    assert_eq!(
        temperatures.pick(&first),
        Pick::Row(&first.gpus.as_ref().unwrap()[1].temperatures)
    );
    let chip = Feed::Sensor("hwmon2".to_owned());
    assert!(matches!(chip.pick(&first), Pick::Row(_)));
    assert_eq!(chip.pick(&second), Pick::Skip);
}

#[test]
fn recording_appends_values_gaps_or_nothing() {
    let mut samples = Samples::new(2, 4);
    let row = Row::known(vec![1.0, 2.0]);
    record(&mut samples, Pick::Row(&row));
    record(&mut samples, Pick::Skip);
    record(&mut samples, Pick::Missing(None));
    record(&mut samples, Pick::Row(&Row::known(vec![3.0])));
    let series: Vec<Vec<f64>> = samples
        .series()
        .iter()
        .map(|history| history.iter().collect())
        .collect();
    assert_eq!(series[0][0], 1.0);
    assert_eq!(series[1][0], 2.0);
    assert_eq!(series[0].len(), 3, "a skip appends nothing");
    assert!(
        series
            .iter()
            .all(|values| values[1].is_nan() && values[2].is_nan())
    );
}

#[test]
fn reasons_follow_the_pick_and_are_checked_without_making_them() {
    let gone = Some(Unavailable::Malformed { line: 3 });
    let mut row = Row::known(vec![1.0, f64::NAN]);
    row.reasons[1] = gone;
    let picks = [
        Pick::Row(&row),
        Pick::Missing(gone),
        Pick::Missing(None),
        Pick::Row(&Row::known(vec![1.0])),
    ];
    let expected = [
        vec![None, gone],
        vec![gone, gone],
        vec![None, None],
        vec![None, None],
    ];
    for (pick, expected) in picks.into_iter().zip(expected) {
        assert_eq!(reasons(pick, 2).as_ref(), Some(&expected));
        assert!(reasons_hold(&expected, pick, 2));
        assert!(!reasons_hold(&[gone, None], pick, 2) || expected == [gone, None]);
    }
    assert_eq!(reasons(Pick::Skip, 2), None);
    assert!(reasons_hold(&[gone], Pick::Skip, 2));
}

#[test]
fn the_sensor_graphs_cover_the_same_time() {
    assert_eq!(sensor_capacity(Config::default()), HISTORY_CAPACITY / 5);
    let every_sample = Config {
        interval: Duration::from_secs(1),
        sensors_interval: Duration::from_secs(1),
    };
    assert_eq!(sensor_capacity(every_sample), HISTORY_CAPACITY);
    let unread = Config {
        sensors_interval: Duration::ZERO,
        ..Config::default()
    };
    assert_eq!(sensor_capacity(unread), HISTORY_CAPACITY);
}

#[test]
fn a_head_signature_changes_with_its_series() {
    let head = Head {
        key: "hwmon2".to_owned(),
        title: "k10temp · hwmon2".to_owned(),
        labels: vec!["Tctl".to_owned()],
    };
    let mut more = head.clone();
    more.labels.push("Tccd1".to_owned());
    assert_ne!(head.signature(), more.signature());
    assert_eq!(head.signature(), head.clone().signature());
}
