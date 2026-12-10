//! A steady sample allocates nothing: once every reader has sampled once and
//! grown its buffers, sampling the same files again must not touch the heap.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rinchmon_probe::apps::AppTracker;
use rinchmon_probe::process::{ProcessReader, Reads};
use rinchmon_probe::{
    Source, cpu, disk, gpu, load, memory, net, pressure, sampler, sensors, swap, vmstat, zram,
};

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
    assert_eq!(
        allocations_in_second(processes_and_apps_on_the_fixture()),
        0,
        "a steady sample of every process, read in full, and its apps allocated"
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
        assert!(gpus.sample().unwrap()[1].busy().is_some());
        assert_eq!(chips.sample().unwrap().len(), 8);
    }
}

/// Reads every captured process with everything a sample can read (each
/// thread's waiting, every process's `smaps_rollup`, working folders and
/// cgroups again), and groups them into apps with their trees, cgroups and
/// histories.
#[cfg(test)]
fn processes_and_apps_on_the_fixture() -> impl FnMut() {
    let source =
        Source::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop-32-threads"));
    let mut reader = ProcessReader::new(&source);
    let mut tracker = AppTracker::new(&source, 600)
        .with_desktop_dirs(vec![source.host_path("/usr/share/applications")]);
    let mut at = Instant::now();
    move || {
        let reads = Reads {
            waiting: true,
            memory: true,
            memory_of: &[2_537_086],
            refresh: true,
        };
        at += Duration::from_secs(1);
        let processes = reader.sample(at, &reads).unwrap();
        assert_eq!(processes.len(), 19);
        tracker.update(processes, at);
        assert_eq!(tracker.apps().len(), 5);
    }
}

/// Takes a sample of every collector together, the sensors included, as
/// the sampler does, with rates against the sample before.
#[cfg(test)]
fn every_collector_with_rates() -> impl FnMut() {
    let source =
        Source::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop-32-threads"));
    let mut collectors = sampler::Collectors::new(&source);
    let mut at = Instant::now();
    move || {
        at += Duration::from_secs(1);
        let sample = collectors.take(at, true);
        assert_eq!(sample.cpu.unwrap().cores.len(), 32);
        assert!(sample.sensors.unwrap().is_ok());
    }
}

/// Samples readers whose every item fails: a root with no pressure files,
/// a zram device without `mm_stat` (as on kernels before 4.1), and a disk,
/// an interface, a GPU and a sensor each with one file that cannot be read
/// (a directory in its place) and one that is garbled.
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
        &format!("header\nheader\neth0: {counters}\neth1: {counters}\n"),
    );
    for name in ["eth0", "eth1"] {
        write(&format!("sys/class/net/{name}/type"), "1\n");
        write(&format!("sys/class/net/{name}/ifindex"), "2\n");
    }
    unreadable("sys/class/net/eth0/operstate");
    write("sys/class/net/eth1/operstate", "sideways\n");
    unreadable("sys/class/drm/card0/device/gpu_busy_percent");
    write("sys/class/drm/card0/device/mem_info_vram_used", "lots\n");
    unreadable("sys/class/hwmon/hwmon0/temp1_input");
    write("sys/class/hwmon/hwmon0/temp2_input", "hot\n");
    let source = Source::at(root.path());
    let mut pressure = pressure::PressureReader::new(&source);
    let mut zram = zram::ZramReader::new(&source);
    let mut disks = disk::DiskReader::new(&source);
    let mut interfaces = net::NetReader::new(&source);
    let mut gpus = gpu::GpuReader::new(&source);
    let mut chips = sensors::SensorsReader::new(&source);
    move || {
        let _root = &root;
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
        assert!(
            interfaces
                .sample()
                .unwrap()
                .iter()
                .all(|i| i.state.is_err())
        );
        let gpu = &gpus.sample().unwrap()[0];
        assert!(matches!(gpu.busy(), Some(Err(_))));
        assert!(matches!(gpu.vram(), Some(Err(_))));
        let chip = &chips.sample().unwrap()[0];
        assert!(
            chip.sensors()
                .unwrap()
                .iter()
                .all(|s| matches!(s.raw, Some(Err(_))))
        );
    }
}
