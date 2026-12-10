use std::time::SystemTime;

use rinchmon_probe::Unavailable;

use super::{MEMORY_SWAP, MEMORY_ZRAM, Store};
use crate::frame::{
    ChipValues, CpuNow, Device, DiskRatesNow, DiskValues, Frame, GpuValues, Head, Item, Labelled,
    MemoryNow, SwapValues, ZramNow,
};

const GIB: u64 = 1 << 30;

/// A frame with `gpus`, each busy `busy` percent.
fn frame(gpus: &[&str], busy: f64) -> Frame {
    let mut frame = Frame {
        cpu: Ok(CpuNow {
            busy: Some(50.0),
            cores: 8,
            runnable: 3,
            blocked: 1,
        }),
        memory: Ok(MemoryNow {
            total: 16 * GIB,
            free: 4 * GIB,
            available: 9 * GIB,
            cache: 5 * GIB,
        }),
        online: Ok(8),
        waiting: Ok(2.5),
        zram: Ok(ZramNow {
            data: 3 * GIB,
            ram: GIB,
            devices: 1,
        }),
        ..Frame::default()
    };
    frame.swaps.list.push(Item {
        head: Head::default(),
        values: SwapValues {
            size: 8 * GIB,
            used: 2 * GIB,
            zram: true,
        },
    });
    for key in gpus {
        frame.gpus.list.push(Item {
            head: Head {
                key: (*key).to_owned(),
                ..Head::default()
            },
            values: GpuValues {
                busy: Ok(busy),
                ..GpuValues::default()
            },
        });
    }
    frame.gpus.generation = gpus.len() as u64;
    frame
}

#[test]
fn load_counts_threads() {
    let mut store = Store::new(10);
    store.record(&frame(&[], 0.0), SystemTime::now());
    let series = store.load.series();
    assert_eq!(series[0].latest(), Some(4.0), "half of 8 CPUs busy");
    assert_eq!(series[1].latest(), Some(2.5), "waiting for a CPU");
    assert_eq!(series[2].latest(), Some(1.0), "one task blocked");
}

#[test]
fn load_has_waiting_unless_the_kernel_never_counts_it() {
    let mut store = Store::new(10);
    let mut uncounted = frame(&[], 0.0);
    uncounted.waiting = Err(Some(Unavailable::NotProvided));
    store.record(&uncounted, SystemTime::now());
    let mut failed = frame(&[], 0.0);
    failed.waiting = Err(Some(Unavailable::Malformed { line: 2 }));
    store.record(&failed, SystemTime::now());
    store.record(&frame(&[], 0.0), SystemTime::now());
    let had: Vec<u8> = store.load_had.iter().collect();
    assert_eq!(had, [0b101, 0b111, 0b111]);
    let waiting = &store.load.series()[1];
    assert!(waiting.get(0).unwrap().is_nan() && waiting.get(1).unwrap().is_nan());
}

#[test]
fn memory_stacks_to_the_ram_there_is_then_swap() {
    let mut store = Store::new(10);
    store.record(&frame(&[], 0.0), SystemTime::now());
    let latest: Vec<f64> = store
        .memory
        .series()
        .iter()
        .map(|series| series.latest().unwrap() / f64::from(1u32 << 30))
        .collect();
    // 16 GiB: 4 free and 5 cache leave 7 in use, 1 of it zram's store.
    assert_eq!(latest, [6.0, 1.0, 5.0, 4.0, 2.0]);
    assert_eq!(latest[..MEMORY_SWAP].iter().sum::<f64>(), 16.0);
}

#[test]
fn what_cannot_be_read_is_a_gap() {
    let mut store = Store::new(10);
    let mut unread = frame(&[], 0.0);
    unread.cpu = Frame::default().cpu;
    unread.memory = Frame::default().memory;
    store.record(&unread, SystemTime::now());
    assert!(store.load.series()[0].latest().unwrap().is_nan());
    assert_eq!(
        store.load.series()[1].latest(),
        Some(2.5),
        "waiting does not come from the CPU times, so stays"
    );
    assert!(store.memory.series()[0].latest().unwrap().is_nan());
    assert_eq!(store.load.len(), 1, "a gap keeps the rings in step");
}

#[test]
fn a_new_gpu_gets_one_point_for_its_first_sample() {
    let mut store = Store::new(10);
    store.record(&frame(&["card0"], 10.0), SystemTime::now());
    store.record(&frame(&["card0"], 20.0), SystemTime::now());
    store.record(&frame(&["card0", "card1"], 30.0), SystemTime::now());
    let card1 = store.gpu("card1").unwrap();
    assert_eq!(card1.len(), 1, "its first sample is recorded once");
    assert_eq!(card1.latest(), Some(30.0));
    let card0 = store.gpu("card0").unwrap();
    assert_eq!(card0.iter().collect::<Vec<_>>(), [10.0, 20.0, 30.0]);
}

/// `frame` with a disk `key` reading and writing `rate` bytes a second, or
/// with no rates yet when `rate` is `None`.
fn with_disk(mut frame: Frame, key: &str, rate: Option<f64>) -> Frame {
    frame.disks.list.push(Item {
        head: Head {
            key: key.to_owned(),
            ..Head::default()
        },
        values: DiskValues {
            rates: rate.map(|rate| DiskRatesNow {
                read: rate,
                write: rate,
                busy: 10.0,
            }),
        },
    });
    frame
}

#[test]
fn a_new_disk_adds_one_point_a_sample_and_no_rate_until_its_second() {
    let mut store = Store::new(10);
    store.record(
        &with_disk(frame(&[], 0.0), "sda", Some(100.0)),
        SystemTime::now(),
    );
    // sdb arrives: its first sample has no earlier reading, so no rate.
    let arrived = with_disk(frame(&[], 0.0), "sda", Some(100.0));
    store.record(&with_disk(arrived, "sdb", None), SystemTime::now());
    let next = with_disk(frame(&[], 0.0), "sda", Some(100.0));
    store.record(&with_disk(next, "sdb", Some(50.0)), SystemTime::now());

    let read: Vec<f64> = store.disks.series()[0].iter().collect();
    assert_eq!(
        read,
        [100.0, 100.0, 150.0],
        "one point a sample, sdb counted once it has a rate"
    );
    assert_eq!(store.disks.len(), 3);
}

#[test]
fn a_gpu_that_goes_loses_its_ring() {
    let mut store = Store::new(10);
    store.record(&frame(&["card0", "card1"], 10.0), SystemTime::now());
    let mut fewer = frame(&["card1"], 20.0);
    fewer.gpus.generation = 7;
    store.record(&fewer, SystemTime::now());
    assert!(store.gpu("card0").is_none());
    assert_eq!(
        store.gpu("card1").unwrap().len(),
        2,
        "the other keeps its history"
    );
}

#[test]
fn what_the_machine_had_is_kept_for_each_sample() {
    let mut store = Store::new(10);
    store.record(&frame(&[], 0.0), SystemTime::now());
    let mut gone = frame(&[], 0.0);
    gone.swaps.list.clear();
    gone.zram = Ok(ZramNow::default());
    store.record(&gone, SystemTime::now());
    let had: Vec<u8> = store.memory_had.iter().collect();
    let without = 0b1_1111 & !(1 << MEMORY_SWAP) & !(1 << MEMORY_ZRAM);
    assert_eq!(had, [0b1_1111, without]);
    assert_eq!(store.temperatures_had.iter().collect::<Vec<_>>(), [0, 0]);
}

/// `frame` with a chip of kind `device` reading `celsius`.
fn with_chip(mut frame: Frame, device: Device, celsius: f64) -> Frame {
    frame.chips.list.push(Item {
        head: Head::default(),
        values: ChipValues {
            device,
            temperatures: vec![Labelled {
                value: Ok(celsius),
                ..Labelled::default()
            }],
            ..ChipValues::default()
        },
    });
    frame
}

#[test]
fn a_sensor_of_no_known_kind_is_drawn_only_when_it_is_the_only_kind() {
    let latest = |store: &Store| -> Vec<Option<f64>> {
        store
            .temperatures
            .series()
            .iter()
            .map(|series| series.latest().filter(|value| value.is_finite()))
            .collect()
    };
    let mut store = Store::new(10);
    let other = with_chip(frame(&[], 0.0), Device::Other, 99.0);
    store.record(
        &with_chip(other.clone(), Device::Cpu, 60.0),
        SystemTime::now(),
    );
    assert_eq!(latest(&store), [Some(60.0), None, None, None, None]);
    store.record(&other, SystemTime::now());
    assert_eq!(latest(&store), [None, None, None, None, Some(99.0)]);
}

#[test]
fn a_copy_holds_the_same_histories_as_gpus_come_and_go() {
    // Gaps are NaN, which equals nothing: compare what the two print.
    let same = |copy: &Store, store: &Store| format!("{copy:?}") == format!("{store:?}");
    let mut store = Store::new(4);
    let mut copy = Store::new(4);
    let mut two = frame(&["card0", "card1"], 10.0);
    for busy in [10.0, 20.0, 30.0] {
        two.gpus.list[0].values.busy = Ok(busy);
        store.record(&two, SystemTime::now());
        copy.clone_from(&store);
        assert!(same(&copy, &store));
    }
    store.record(&frame(&["card1"], 50.0), SystemTime::now());
    copy.clone_from(&store);
    assert!(same(&copy, &store));
    assert_eq!(copy.gpus.len(), 1);
    assert!(same(&store.clone(), &store));
}
