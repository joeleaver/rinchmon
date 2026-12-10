//! A steady sample allocates nothing: once every reader has sampled once and
//! grown its buffers, sampling the same files again must not touch the heap.
//!
//! This is its own test binary with a single test, so no other test's
//! allocations are counted while it measures.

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

#[test]
fn a_second_sample_of_every_reader_allocates_nothing() {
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
    let mut sample_all = || {
        stat.sample().unwrap();
        meminfo.sample().unwrap();
        vmstat.sample().unwrap();
        assert!(pressure.sample().unwrap().is_some());
        loadavg.sample().unwrap();
        uptime.sample().unwrap();
        assert_eq!(swaps.sample().unwrap().len(), 2);
        assert_eq!(zram.sample().unwrap().len(), 1);
    };

    sample_all();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(before > 0, "the counting allocator is installed and counts");
    sample_all();
    let during = ALLOCATIONS.load(Ordering::Relaxed) - before;
    assert_eq!(during, 0, "a steady sample allocated {during} times");
}
