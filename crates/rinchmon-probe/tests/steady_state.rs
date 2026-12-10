//! A steady sample allocates nothing: once every reader has sampled once and
//! grown its buffers, sampling the same files again must not touch the heap.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use rinchmon_probe::{Source, cpu, load, memory, pressure, swap, vmstat, zram};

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
    move || {
        stat.sample().unwrap();
        meminfo.sample().unwrap();
        vmstat.sample().unwrap();
        assert!(pressure.sample().cpu.is_ok());
        loadavg.sample().unwrap();
        uptime.sample().unwrap();
        assert_eq!(swaps.sample().unwrap().len(), 2);
        assert_eq!(zram.sample().unwrap().len(), 1);
    }
}

/// Samples readers whose every item fails: a root with no pressure files,
/// and a zram device without `mm_stat` (as on kernels before 4.1).
#[cfg(test)]
fn items_that_keep_failing() -> impl FnMut() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("sys/block/zram0")).unwrap();
    let source = Source::at(root.path());
    let mut pressure = pressure::PressureReader::new(&source);
    let mut zram = zram::ZramReader::new(&source);
    move || {
        let _root = &root;
        assert!(pressure.sample().memory.is_err());
        let devices = zram.sample().unwrap();
        assert_eq!(devices.len(), 1);
        assert!(devices[0].stats.is_err());
    }
}
