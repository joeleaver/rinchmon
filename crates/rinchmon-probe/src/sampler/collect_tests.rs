use std::io::ErrorKind;
use std::time::{Duration, Instant};

use super::*;
use crate::test_support::{desktop, scratch, write};

#[test]
fn the_first_sample_reads_everything_but_has_no_rates() {
    let mut collectors = Collectors::new(&desktop());
    let sample = collectors.take(Instant::now(), true);

    let cpu = sample.cpu.unwrap();
    assert_eq!(cpu.stat.cores.len(), 32);
    assert_eq!(cpu.usage, None);
    assert_eq!(cpu.cores.len(), 32);
    assert!(cpu.cores.iter().all(|(_, usage)| usage.is_none()));

    assert_eq!(sample.memory.unwrap().total, 32_746_426_368);
    assert_eq!(sample.paging.unwrap().rates, None);
    assert!(sample.pressure.memory.is_ok());
    assert!(sample.load.is_ok());
    assert_eq!(sample.swaps.unwrap().len(), 2);
    assert_eq!(sample.zram.unwrap().len(), 1);

    let disks = sample.disks.unwrap();
    assert!(disks.iter().any(|(disk, _)| disk.stat.name == "nvme0n1"));
    assert!(disks.iter().all(|(_, rates)| rates.is_none()));
    let interfaces = sample.interfaces.unwrap();
    assert!(interfaces.iter().any(|(i, _)| i.stat.name == "wlp10s0"));
    assert!(interfaces.iter().all(|(_, rates)| rates.is_none()));

    assert_eq!(sample.gpus.unwrap().len(), 2);
    assert_eq!(sample.sensors.unwrap().unwrap().len(), 8);

    assert_eq!(sample.online_cpus, Ok(32));
    assert_eq!(sample.waiting, Ok(None));
    assert_eq!(sample.hostname, Ok(Some("desktop")));
    assert!(sample.uptime.is_ok());
    let mounts = sample.mounts.unwrap();
    assert!(mounts.iter().any(|mount| mount.mount_point == "/mnt/data"));
}

#[test]
fn the_sensors_are_read_only_when_asked() {
    let mut collectors = Collectors::new(&desktop());
    assert!(collectors.take(Instant::now(), false).sensors.is_none());
}

#[test]
fn the_next_sample_has_rates_against_the_one_before() {
    let mut collectors = Collectors::new(&desktop());
    let start = Instant::now();
    collectors.take(start, false);
    let sample = collectors.take(start + Duration::from_secs(1), false);

    // The fixture's files do not change, so nothing happened in between.
    let cpu = sample.cpu.unwrap();
    assert_eq!(cpu.usage, Some(CpuUsage::default()));
    assert!(
        cpu.cores
            .iter()
            .all(|(_, usage)| usage == Some(CpuUsage::default()))
    );
    // Nobody waited for a CPU in between.
    assert_eq!(sample.waiting, Ok(Some(0.0)));
    let paging = sample.paging.unwrap().rates.unwrap();
    assert!(paging.minor_faults.abs() < f64::EPSILON);
    assert_eq!(paging.oom_kills, Some(0));
    assert!(
        sample
            .disks
            .unwrap()
            .iter()
            .all(|(_, rates)| rates == Some(DiskRates::default()))
    );
    for (interface, rates) in sample.interfaces.unwrap().iter() {
        assert_eq!(rates.is_some(), interface.ifindex.is_ok());
    }
}

/// A tree with one core, one disk and one interface, whose counters are
/// written by `counters`.
fn machine(dir: &tempfile::TempDir, cpu: [u64; 4], disk: [u64; 2], net: [u64; 2]) {
    let [user, system, idle, iowait] = cpu;
    let times = format!("{user} 0 {system} {idle} {iowait} 0 0 0 0 0");
    write(dir, "proc/stat", &format!("cpu {times}\ncpu0 {times}\n"));
    let [read, written] = disk;
    write(
        dir,
        "proc/diskstats",
        &format!("   8 0 sda 10 0 {read} 5 20 0 {written} 7 0 9 12\n"),
    );
    let [received, sent] = net;
    write(
        dir,
        "proc/net/dev",
        &format!(
            "Inter-|   Receive\n face |bytes\n  eth0: {received} 1 0 0 0 0 0 0 {sent} 1 0 0 0 0 0 0\n"
        ),
    );
    write(dir, "sys/class/block/sda/device/model", "Disk\n");
    write(dir, "sys/class/block/sda/size", "1000\n");
    write(dir, "sys/class/net/eth0/device/vendor", "0x8086\n");
    write(dir, "sys/class/net/eth0/ifindex", "2\n");
    write(dir, "sys/class/net/eth0/type", "1\n");
    write(dir, "sys/class/net/eth0/operstate", "up\n");
}

#[test]
fn rates_are_the_growth_over_the_time_between_samples() {
    let (dir, source) = scratch();
    machine(&dir, [100, 100, 800, 0], [0, 0], [0, 0]);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    collectors.take(start, false);

    // In half a second: 50 ticks of user time, 25 of system, 25 idle; 2048
    // sectors read and 1024 written; 1000 bytes received and 500 sent.
    machine(&dir, [150, 125, 825, 0], [2048, 1024], [1000, 500]);
    let sample = collectors.take(start + Duration::from_millis(500), false);

    let cpu = sample.cpu.unwrap();
    let usage = cpu.usage.unwrap();
    assert!((usage.user - 0.5).abs() < 1e-6, "{usage:?}");
    assert!((usage.system - 0.25).abs() < 1e-6, "{usage:?}");
    assert_eq!(cpu.cores.iter().next().unwrap().1, Some(usage));

    let (disk, rates) = sample.disks.unwrap().iter().next().unwrap();
    assert_eq!(disk.stat.name, "sda");
    let rates = rates.unwrap();
    assert!((rates.read_bytes_per_sec - 2048.0 * 512.0 * 2.0).abs() < 1e-6);
    assert!((rates.written_bytes_per_sec - 1024.0 * 512.0 * 2.0).abs() < 1e-6);

    let (interface, rates) = sample.interfaces.unwrap().iter().next().unwrap();
    assert_eq!(interface.stat.name, "eth0");
    let rates = rates.unwrap();
    assert!((rates.rx_bytes_per_sec - 2000.0).abs() < 1e-6);
    assert!((rates.tx_bytes_per_sec - 1000.0).abs() < 1e-6);
}

#[test]
fn an_interface_made_again_starts_afresh() {
    let (dir, source) = scratch();
    machine(&dir, [100, 100, 800, 0], [0, 0], [5000, 5000]);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    collectors.take(start, false);

    machine(&dir, [100, 100, 800, 0], [0, 0], [100, 100]);
    write(&dir, "sys/class/net/eth0/ifindex", "7\n");
    let sample = collectors.take(start + Duration::from_secs(1), false);
    let (interface, rates) = sample.interfaces.unwrap().iter().next().unwrap();
    assert_eq!(interface.ifindex, Ok(7));
    assert_eq!(rates, None);
}

#[test]
fn a_collector_that_fails_is_unavailable_and_leaves_the_others() {
    let (dir, source) = scratch();
    write(&dir, "proc/stat", "cpu 1 0 1 8 0 0 0 0 0 0\n");
    let mut collectors = Collectors::new(&source);
    let sample = collectors.take(Instant::now(), true);

    assert!(sample.cpu.is_ok());
    let missing = Err(Unavailable::Unreadable(ErrorKind::NotFound));
    assert_eq!(sample.memory.map(|_| ()), missing);
    assert_eq!(sample.paging.map(|_| ()), missing);
    assert_eq!(sample.pressure.cpu.map(|_| ()), missing);
    assert_eq!(sample.load.map(|_| ()), missing);
    assert_eq!(sample.swaps.map(|_| ()), missing);
    assert_eq!(sample.disks.map(|_| ()), missing);
    assert_eq!(sample.interfaces.map(|_| ()), missing);
    assert_eq!(
        sample.online_cpus,
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    assert_eq!(
        sample.waiting,
        Err(Unavailable::NotProvided),
        "no /proc/schedstat: this kernel has none"
    );
    assert_eq!(
        sample.hostname,
        Err(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    assert_eq!(sample.uptime.map(|_| ()), missing);
    assert_eq!(sample.mounts.map(|_| ()), missing);
    // No class directory is no devices, not a failure.
    assert_eq!(sample.zram.unwrap().len(), 0);
    assert_eq!(sample.gpus.unwrap().len(), 0);
    assert_eq!(sample.sensors.unwrap().unwrap().len(), 0);
}

#[test]
fn after_a_failure_the_next_reading_has_no_rate() {
    let (dir, source) = scratch();
    machine(&dir, [100, 100, 800, 0], [0, 0], [0, 0]);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    collectors.take(start, false);

    write(&dir, "proc/stat", "garbled\n");
    let sample = collectors.take(start + Duration::from_secs(1), false);
    assert_eq!(
        sample.cpu.map(|_| ()),
        Err(Unavailable::Malformed { line: 1 })
    );

    machine(&dir, [200, 100, 800, 0], [0, 0], [0, 0]);
    let sample = collectors.take(start + Duration::from_secs(2), false);
    let cpu = sample.cpu.unwrap();
    assert_eq!(cpu.usage, None);
    assert!(cpu.cores.iter().all(|(_, usage)| usage.is_none()));
}

/// `/proc/schedstat` of a 2-CPU machine whose CPUs have waited `waited`
/// nanoseconds on their run queues.
fn schedstat(dir: &tempfile::TempDir, waited: [u64; 2]) {
    let [a, b] = waited;
    write(
        dir,
        "proc/schedstat",
        &format!("version 15\ntimestamp 1\ncpu0 0 0 0 0 0 0 0 {a} 0\ncpu1 0 0 0 0 0 0 0 {b} 0\n"),
    );
}

#[test]
fn waiting_is_the_run_queue_wait_over_the_time_between_samples() {
    let (dir, source) = scratch();
    schedstat(&dir, [0, 0]);
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    assert_eq!(collectors.take(start, false).waiting, Ok(None));

    // In half a second the two CPUs' queues held 0.5 s and 0.25 s of
    // waiting threads: 1.5 threads waiting, on average.
    schedstat(&dir, [500_000_000, 250_000_000]);
    let sample = collectors.take(start + Duration::from_millis(500), false);
    let waiting = sample.waiting.unwrap().unwrap();
    assert!((waiting - 1.5).abs() < 1e-6, "{waiting}");

    // A reading that fails leaves the next with nothing to compare to.
    write(&dir, "proc/schedstat", "version 15\ncpu0 0 0\n");
    assert_eq!(
        collectors
            .take(start + Duration::from_secs(1), false)
            .waiting,
        Err(Unavailable::Malformed { line: 2 })
    );
    schedstat(&dir, [600_000_000, 300_000_000]);
    let later = collectors.take(start + Duration::from_secs(2), false);
    assert_eq!(later.waiting, Ok(None));
}

#[test]
fn waiting_a_kernel_never_provides_is_said_to_be_permanent() {
    let (dir, source) = scratch();
    let start = Instant::now();
    // No file: a kernel built without CONFIG_SCHEDSTATS.
    let missing = Collectors::new(&source).take(start, false).waiting;
    assert_eq!(missing, Err(Unavailable::NotProvided));
    // A format version whose fields are not known, or no version at all.
    for text in [
        "version 99\ncpu0 0 0 0 0 0 0 0 0 0\n",
        "cpu0 0 0 0 0 0 0 0 0 0\n",
        "",
    ] {
        write(&dir, "proc/schedstat", text);
        let waiting = Collectors::new(&source).take(start, false).waiting;
        assert_eq!(waiting, Err(Unavailable::NotProvided), "{text:?}");
        assert!(waiting.unwrap_err().is_permanent());
    }
    // A malformed CPU line in a known version may pass.
    write(
        &dir,
        "proc/schedstat",
        "version 16\ncpu0 0 x 0 0 0 0 0 0 0\n",
    );
    let mut collectors = Collectors::new(&source);
    let waiting = collectors.take(start, false).waiting.unwrap_err();
    assert!(!waiting.is_permanent(), "{waiting:?}");
    // And does: the file is read again.
    write(
        &dir,
        "proc/schedstat",
        "version 16\ncpu0 0 0 0 0 0 0 0 0 0\n",
    );
    assert_eq!(collectors.take(start, false).waiting, Ok(None));
}

#[test]
fn waiting_a_kernel_never_provides_is_not_read_again() {
    let (dir, source) = scratch();
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    assert_eq!(
        collectors.take(start, false).waiting,
        Err(Unavailable::NotProvided)
    );
    write(
        &dir,
        "proc/schedstat",
        "version 15\ncpu0 0 0 0 0 0 0 0 0 0\n",
    );
    assert_eq!(
        collectors.take(start, false).waiting,
        Err(Unavailable::NotProvided)
    );
}

#[test]
fn a_gpus_hwmon_chip_is_left_to_the_gpu_reader() {
    // Reading amdgpu's chip takes the card's runtime-PM reference: the
    // sensors reader, every 5 s, would keep a card with a 10 s delay
    // awake. The GPU reader reads it at the card's pace.
    let (dir, source) = crate::test_support::copy_fixture("desktop-32-threads");
    let power = "sys/class/drm/card0/device/power";
    write(&dir, &format!("{power}/control"), "auto\n");
    write(&dir, &format!("{power}/autosuspend_delay_ms"), "10000\n");
    write(&dir, &format!("{power}/runtime_status"), "active\n");
    let mut collectors = Collectors::new(&source);
    let start = Instant::now();
    for second in [0, 5, 10] {
        let sample = collectors.take(start + Duration::from_secs(second), true);
        let gpus = sample.gpus.unwrap();
        let chip = gpus[0].hwmon_chip().unwrap().to_owned();
        assert!(
            gpus[0]
                .sensors()
                .unwrap()
                .iter()
                .all(|s| s.value().is_some())
        );
        let chips = sample.sensors.unwrap().unwrap();
        let left = chips.iter().find(|c| c.id() == chip).unwrap();
        assert!(left.sensors().unwrap().iter().all(|s| s.value().is_none()));
        let others = chips.iter().filter(|c| c.name() == Some(Ok("k10temp")));
        assert!(
            others
                .flat_map(|c| c.sensors().unwrap())
                .all(|s| s.value().is_some())
        );
    }
}

#[test]
fn a_gpus_hwmon_chip_is_left_alone_when_the_gpu_reader_fails() {
    // `/sys/class/drm` cannot be listed, so no GPU reader names the
    // amdgpu chips; they are still on display controllers, and not read.
    let (dir, source) = crate::test_support::copy_fixture("desktop-32-threads");
    std::fs::remove_dir_all(dir.path().join("sys/class/drm")).unwrap();
    write(&dir, "sys/class/drm", "not a directory\n");
    let mut collectors = Collectors::new(&source);
    let sample = collectors.take(Instant::now(), true);
    assert!(sample.gpus.is_err());
    let chips = sample.sensors.unwrap().unwrap();
    let gpu_chips: Vec<_> = chips.iter().filter(|c| c.parent().is_display()).collect();
    assert_eq!(gpu_chips.len(), 2, "the desktop's two amdgpu chips");
    for chip in gpu_chips {
        assert_eq!(chip.name(), Some(Ok("amdgpu")));
        assert!(chip.sensors().unwrap().iter().all(|s| s.value().is_none()));
    }
    let k10temp = chips.iter().find(|c| c.name() == Some(Ok("k10temp")));
    assert!(
        k10temp
            .unwrap()
            .sensors()
            .unwrap()
            .iter()
            .all(|s| s.value().is_some())
    );
}

#[test]
fn processes_are_read_only_when_asked_for() {
    let source = desktop();
    let mut collectors = Collectors::new(&source);
    assert!(collectors.take(Instant::now(), false).processes.is_none());

    let demand = SharedDemand::default();
    let plan = ProcessPlan {
        memory: crate::process::MemoryPlan {
            per_sample: 2,
            bytes_per_sample: u64::MAX,
            ..crate::process::MemoryPlan::default()
        },
        ..ProcessPlan::default()
    };
    let mut collectors = Collectors::new(&source).with_processes(&source, plan, demand.clone());
    let at = Instant::now();
    let sample = collectors.take(at, false);
    let processes = sample.processes.expect("asked for").expect("read");
    assert!(processes.apps.iter().any(|app| app.name() == "Claude"));
    assert_eq!(processes.nodes.len(), processes.processes.len());
    let read = |processes: &[Box<crate::process::Process>]| {
        processes
            .iter()
            .filter(|process| process.memory().is_some())
            .count()
    };
    assert_eq!(read(processes.processes), 0, "nothing was stale before");

    // Two are read on the next sample, the one on screen first: it takes
    // one of the two reads, not a third.
    demand.set(|demand| demand.memory_of.push(2_537_082));
    let sample = collectors.take(at + Duration::from_secs(1), false);
    let processes = sample.processes.expect("asked for").expect("read");
    assert_eq!(read(processes.processes), 2);
    assert!(
        processes
            .processes
            .iter()
            .any(|process| process.pid() == 2_537_082 && process.memory().is_some())
    );
}
