//! A steady sample allocates nothing: once every reader has sampled once and
//! grown its buffers, sampling the same files again must not touch the heap.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rinchmon_probe::apps::{AppTracker, CgroupReads};
use rinchmon_probe::process::{HistoryShape, Part, ProcessHistories, ProcessReader, Reads};
use rinchmon_probe::{
    Source, cpu, cpu_online, disk, gpu, host, load, memory, mounts, net, pressure, sampler,
    sensors, swap, thermal, vmstat, zram,
};
use support::{MACHINES, machine};

/// The system allocator, counting every allocation and reallocation.
struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

#[expect(
    unsafe_code,
    reason = "a global allocator is an unsafe trait; this one only forwards to System"
)]
// SAFETY: every method forwards its arguments unchanged to `System`, which
// upholds `GlobalAlloc`'s contract; counting touches only an atomic.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's guarantees for `alloc` are passed on as they are.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` through `alloc` or `realloc` above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `ptr` came from `System`, and the caller's guarantees for
        // `realloc` are passed on as they are.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Allocations made by the second of two calls to `sample_all`.
fn allocations_in_second(mut sample_all: impl FnMut()) -> usize {
    sample_all();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(before > 0, "the counting allocator is installed and counts");
    sample_all();
    ALLOCATIONS.load(Ordering::Relaxed) - before
}

#[test]
fn steady_samples_allocate_nothing() {
    assert_eq!(
        allocations_in_second(every_reader_on_the_fixture()),
        0,
        "a steady sample of every reader allocated"
    );
    assert_eq!(
        allocations_in_second(every_collector_with_rates()),
        0,
        "a steady sample of the sampler's collectors, with rates, allocated"
    );
    for name in MACHINES {
        assert_eq!(
            allocations_in_second(every_collector_on(name)),
            0,
            "a steady sample of every collector on {name} allocated"
        );
    }
    assert_eq!(
        allocations_in_second(drives_and_interfaces_with_identities()),
        0,
        "a steady sample of drives and interfaces that carry ids allocated"
    );
    assert_eq!(
        allocations_in_second(gpus_of_every_driver()),
        0,
        "a steady sample of the GPUs of each driver allocated"
    );
    assert_eq!(
        allocations_in_second(processes_and_apps_on_the_fixture()),
        0,
        "a steady sample of every process, read in full, and its apps allocated"
    );
    assert_eq!(
        allocations_in_second(mounts_on_this_machine()),
        0,
        "a steady sample of the mounts allocated"
    );
    assert_eq!(
        allocations_in_second(items_that_keep_failing()),
        0,
        "an item that keeps failing allocated"
    );
}

/// Samples every reader on the dev machine's captured files.
#[cfg(test)] // `unwrap` is how a test helper reports a broken expectation.
fn every_reader_on_the_fixture() -> impl FnMut() {
    let source =
        Source::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop-32-threads"));
    let mut stat = cpu::StatReader::new(&source);
    let mut meminfo = memory::MemInfoReader::new(&source);
    let mut vmstat = vmstat::VmStatReader::new(&source);
    let mut pressure = pressure::PressureReader::new(&source);
    let mut loadavg = load::LoadAvgReader::new(&source);
    let mut uptime = load::UptimeReader::new(&source);
    let mut swaps = swap::SwapsReader::new(&source);
    let mut zram = zram::ZramReader::new(&source);
    let mut disks = disk::DiskReader::new(&source);
    let mut interfaces = net::NetReader::new(&source);
    let mut gpus = gpu::GpuReader::new(&source);
    let mut chips = sensors::SensorsReader::new(&source);
    let mut hostname = host::HostnameReader::new(&source);
    let mut online = cpu_online::OnlineCpusReader::new(&source);
    move || {
        stat.sample().unwrap();
        meminfo.sample().unwrap();
        vmstat.sample().unwrap();
        assert!(pressure.sample().cpu.is_ok());
        loadavg.sample().unwrap();
        uptime.sample().unwrap();
        assert_eq!(swaps.sample().unwrap().len(), 2);
        assert_eq!(zram.sample().unwrap().len(), 1);
        assert_eq!(disks.sample().unwrap().len(), 28);
        assert_eq!(interfaces.sample().unwrap().len(), 7);
        assert!(gpus.sample(Instant::now()).unwrap()[1].busy().is_some());
        assert_eq!(chips.sample().unwrap().len(), 8);
        assert_eq!(hostname.sample().unwrap(), Some("desktop"));
        assert_eq!(online.sample().unwrap(), 32);
    }
}

/// Samples the GPUs of the machines built from each driver's documents:
/// an Intel iGPU whose busy share comes from its DRM clients, scanned for
/// again on every sample; an Intel dGPU whose power comes from its energy
/// counter; and an NVIDIA card on a system without NVML.
#[cfg(test)]
fn gpus_of_every_driver() -> impl FnMut() {
    let fixture = |name: &str| {
        Source::at(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name),
        )
    };
    let mut laptop = gpu::GpuReader::new(&fixture("doc-intel-laptop"));
    let mut desktop = gpu::GpuReader::new(&fixture("doc-intel-desktop"));
    let mut nvidia = gpu::GpuReader::new(&fixture("doc-nvidia-desktop"));
    let mut at = Instant::now();
    // A first read of the iGPU's clients, for each sample's to take a
    // share against.
    laptop.sample(at).unwrap();
    move || {
        // Past the client scan's period, so each sample scans again.
        at += Duration::from_secs(11);
        let igpu = &laptop.sample(at).unwrap()[0];
        assert_eq!(igpu.busy_source(), Some(gpu::BusySource::Clients));
        assert!(desktop.sample(at).unwrap()[0].core_clock().is_some());
        assert!(matches!(nvidia.sample(at).unwrap()[0].busy(), Some(Err(_))));
    }
}

/// Samples the disks and interfaces of `doc-device-ids`, which carry ids
/// and have places in the device tree: those are read once, when each
/// device is found, never on a sample.
#[cfg(test)]
fn drives_and_interfaces_with_identities() -> impl FnMut() {
    let source = machine("doc-device-ids");
    let mut disks = disk::DiskReader::new(&source);
    let mut interfaces = net::NetReader::new(&source);
    move || {
        assert!(
            disks
                .sample()
                .unwrap()
                .iter()
                .any(|disk| disk.identity.carried.is_some())
        );
        assert!(
            interfaces
                .sample()
                .unwrap()
                .iter()
                .any(|i| i.identity.carried.is_some())
        );
    }
}

/// Takes a sample of every collector on the fixture machine `name`, the
/// sensors and thermal zones included.
#[cfg(test)]
fn every_collector_on(name: &str) -> impl FnMut() {
    let mut collectors = sampler::Collectors::new(&machine(name));
    let mut at = Instant::now();
    move || {
        at += Duration::from_secs(1);
        let sample = collectors.take(at, true);
        assert!(sample.cpu.is_ok());
        assert!(sample.thermal_zones.unwrap().is_ok());
    }
}

/// Samples a mount table that takes every path of the mounts reader: a
/// device the table gives numbers for; a btrfs-like anonymous device whose
/// source links to a block device of the machine running the test, so the
/// `stat` and `statvfs` both succeed; one whose source is no block device,
/// and one whose source is missing; a read-only loop mount, left out; a ZFS
/// pool whose mount point is missing; and pseudo filesystems.
#[cfg(test)]
fn mounts_on_this_machine() -> impl FnMut() {
    let root = tempfile::tempdir().unwrap();
    let device = std::fs::read_dir("/sys/class/block")
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .find(|name| Path::new("/dev").join(name).exists())
        .expect("the machine running the tests has a block device in /dev");
    for dir in ["dev", "proc/self", "home", "data", "sys/dev/block/7:0/loop"] {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
    }
    std::os::unix::fs::symlink(Path::new("/dev").join(device), root.path().join("dev/disk"))
        .unwrap();
    std::os::unix::fs::symlink("/dev/null", root.path().join("dev/null")).unwrap();
    let table = "1 0 0:31 / / rw - btrfs /dev/disk rw\n\
                 2 1 0:20 / /proc rw - proc proc rw\n\
                 3 1 0:21 / /run rw - tmpfs tmpfs rw\n\
                 4 1 0:31 / /data rw - btrfs /dev/disk rw\n\
                 5 1 240:0 / /home rw - ext4 /dev/vdb rw\n\
                 6 1 7:0 / /a ro - squashfs /dev/loop0 ro\n\
                 7 1 0:32 / /also rw - btrfs /dev/null rw\n\
                 8 1 0:33 / /gone rw - btrfs /dev/gone rw\n\
                 9 1 0:34 / /missing rw - zfs tank/data rw\n";
    std::fs::write(root.path().join("proc/self/mountinfo"), table).unwrap();
    let mut mounts = mounts::MountsReader::new(&Source::at(root.path()));
    move || {
        let _root = &root;
        let mounts = mounts.sample().unwrap();
        // Compared without collecting: the sample is counted, this included.
        let points = mounts.iter().map(|m| m.mount_point.as_str());
        assert!(points.eq(["/", "/gone", "/home", "/missing"]));
        assert!(mounts[0].usage.is_ok() && mounts[2].usage.is_ok());
        assert!(mounts[1].usage.is_err() && mounts[3].usage.is_err());
    }
}

/// Reads every captured process with everything a sample can read (each
/// thread's waiting, every process's `smaps_rollup`, working folders and
/// cgroups again, their I/O), and groups them into apps with their trees,
/// cgroups and histories, ending a point of every process's own history on
/// each sample.
#[cfg(test)]
fn processes_and_apps_on_the_fixture() -> impl FnMut() {
    let source =
        Source::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop-32-threads"));
    let mut reader = ProcessReader::new(&source);
    let mut tracker = AppTracker::new(&source, 600)
        .with_desktop_dirs(vec![source.host_path("/usr/share/applications")]);
    let mut histories = ProcessHistories::new(HistoryShape {
        samples_per_point: 1,
        points: 200,
    });
    let mut at = Instant::now();
    move || {
        let reads = Reads {
            waiting_of: &[1_507_891, 2_537_082, 2_537_086],
            waiting: Part::ALL,
            memory: Some(Part::ALL),
            memory_of: &[2_537_086],
            refresh: true,
            io: true,
        };
        at += Duration::from_secs(1);
        let processes = reader.sample(at, &reads).unwrap();
        assert_eq!(processes.len(), 19);
        tracker.update(processes, at, CgroupReads::All);
        histories.update(processes, at);
        assert_eq!(tracker.apps().len(), 5);
    }
}

/// Takes a sample of every collector together, the sensors included, as
/// the sampler does, with rates against the sample before, and every
/// process by the sampler's plan, with a demand set out of order.
#[cfg(test)]
fn every_collector_with_rates() -> impl FnMut() {
    let source =
        Source::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop-32-threads"));
    let demand = sampler::SharedDemand::default();
    demand.set(|demand| {
        demand.waiting_of.extend([2_537_086, 1_507_891]);
        demand.memory_of.push(2_537_086);
        demand.history_of = Some((1_507_891, 7_992_291));
    });
    let plan = sampler::ProcessPlan {
        refresh_every: 2,
        cgroups_every: 2,
        ..sampler::ProcessPlan::default()
    };
    let mut collectors = sampler::Collectors::new(&source).with_processes(&source, plan, demand);
    let mut at = Instant::now();
    // The plan's lists grow to the machine over the first samples: what is
    // stale is read on the sample after it is found.
    for _ in 0..3 {
        at += Duration::from_secs(301);
        let _sample = collectors.take(at, true);
    }
    move || {
        // Long enough between samples that every process's memory is out
        // of date again, so each sample reads some.
        at += Duration::from_secs(301);
        let sample = collectors.take(at, true);
        assert_eq!(sample.cpu.unwrap().cores.len(), 32);
        assert!(sample.sensors.unwrap().is_ok());
        assert_eq!(sample.processes.unwrap().unwrap().processes.len(), 19);
    }
}

/// Samples readers whose every item fails: a root with no pressure files,
/// a zram device without `mm_stat` (as on kernels before 4.1), and a disk,
/// an interface, a GPU, a sensor and a thermal zone each with one file that cannot be read
/// (a directory in its place) and one that is garbled; and an interface's
/// link speed, a GPU's power limit and a sensor's limit that cannot be read.
#[cfg(test)]
fn items_that_keep_failing() -> impl FnMut() {
    let root = tempfile::tempdir().unwrap();
    let write = |path: &str, contents: &str| {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    };
    let unreadable = |path: &str| std::fs::create_dir_all(root.path().join(path)).unwrap();
    let counters = "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16";
    std::fs::create_dir_all(root.path().join("sys/block/zram0")).unwrap();
    write(
        "proc/diskstats",
        "8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n8 16 sdb 1 2 3 4 5 6 7 8 9 10 11\n",
    );
    unreadable("sys/class/block/sda/size");
    write("sys/class/block/sdb/size", "big\n");
    write(
        "proc/net/dev",
        &format!("header\nheader\neth0: {counters}\neth1: {counters}\neth2: {counters}\n"),
    );
    for name in ["eth0", "eth1", "eth2"] {
        write(&format!("sys/class/net/{name}/type"), "1\n");
        write(&format!("sys/class/net/{name}/ifindex"), "2\n");
    }
    unreadable("sys/class/net/eth0/operstate");
    write("sys/class/net/eth1/operstate", "sideways\n");
    write("sys/class/net/eth2/operstate", "up\n");
    unreadable("sys/class/net/eth2/speed");
    unreadable("sys/class/drm/card0/device/gpu_busy_percent");
    write("sys/class/drm/card0/device/mem_info_vram_used", "lots\n");
    unreadable("sys/class/drm/card0/device/hwmon/hwmon9/power1_cap");
    unreadable("sys/class/hwmon/hwmon0/temp1_input");
    write("sys/class/hwmon/hwmon0/temp2_input", "hot\n");
    unreadable("sys/class/hwmon/hwmon0/temp1_crit");
    write("sys/class/thermal/thermal_zone0/type", "cpu-thermal\n");
    unreadable("sys/class/thermal/thermal_zone0/temp");
    write("sys/class/thermal/thermal_zone1/type", "gpu-thermal\n");
    write("sys/class/thermal/thermal_zone1/temp", "warm\n");
    let source = Source::at(root.path());
    let mut pressure = pressure::PressureReader::new(&source);
    let mut zram = zram::ZramReader::new(&source);
    let mut disks = disk::DiskReader::new(&source);
    let mut interfaces = net::NetReader::new(&source);
    let mut gpus = gpu::GpuReader::new(&source);
    let mut chips = sensors::SensorsReader::new(&source);
    let mut zones = thermal::ThermalReader::new(&source);
    move || {
        let _root = &root;
        assert!(
            zones
                .sample()
                .unwrap()
                .iter()
                .all(|zone| matches!(zone.sensor().raw, Some(Err(_))))
        );
        assert!(pressure.sample().memory.is_err());
        let devices = zram.sample().unwrap();
        assert_eq!(devices.len(), 1);
        assert!(devices[0].stats.is_err());
        assert!(
            disks
                .sample()
                .unwrap()
                .iter()
                .all(|d| d.size_bytes.is_err())
        );
        let interfaces = interfaces.sample().unwrap();
        assert!(interfaces[..2].iter().all(|i| i.state.is_err()));
        assert!(matches!(interfaces[2].link_speed, Some(Err(_))));
        let gpu = &gpus.sample(Instant::now()).unwrap()[0];
        assert!(matches!(gpu.busy(), Some(Err(_))));
        assert!(matches!(gpu.vram(), Some(Err(_))));
        assert!(matches!(gpu.power_limit(), Some(Err(_))));
        let chip = &chips.sample().unwrap()[0];
        assert!(
            chip.sensors()
                .unwrap()
                .iter()
                .all(|s| matches!(s.raw, Some(Err(_))))
        );
        let crit = chip.sensors().unwrap()[0].limit.unwrap();
        assert!(matches!(crit.raw, Some(Err(_))));
    }
}
