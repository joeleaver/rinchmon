//! A steady sample allocates nothing on the window's side either: once the
//! frame, the histories and the window's copies of both have grown to the
//! machine, posting and recording a sample, copying it out and writing what
//! the cards draw from it must not touch the heap; nor must the hover
//! readout's, with the pointer resting on a graph.
//!
//! The probe proves the same of taking the sample (its
//! `tests/steady_state.rs`). Sending the tick to the window is rinch's one
//! allocation per cross-thread send (rinch#3275), outside this measure.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::{self, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use rinchmon::frame::{Frame, bytes};
use rinchmon::graph::{
    Colour, Graphed, PlotKind, PlotSeries, PlotSpec, Unit, line_peak, spark_peak, stride,
    write_line_path, write_readout, write_spark_half, write_stacked_area_path,
    write_stacked_top_path,
};
use rinchmon::history::History;
use rinchmon::mailbox::{Handoff, Reader};
use rinchmon::store::Store;
use rinchmon_probe::Source;
use rinchmon_probe::sampler::Collectors;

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

/// A writer that keeps nothing, so writing to it allocates only what the
/// writing itself does.
struct Sink(usize);

impl fmt::Write for Sink {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 += text.len();
        Ok(())
    }
}

/// Writes everything the cards draw of `store` and `frame` to `out`, as
/// their reactive attributes and text do, with the pointer resting on the
/// graphs `readouts` describe.
fn draw(out: &mut Sink, store: &Store, frame: &Frame, readouts: &[PlotSpec; 2]) -> fmt::Result {
    let step = stride(store.capacity());
    for graphed in [Graphed::Load, Graphed::Memory] {
        graphed.stack(store, |stack| {
            let top = stack.peak();
            for which in 0..stack.series.len() {
                write_stacked_area_path(&mut *out, stack, which, top, step)?;
                write_stacked_top_path(&mut *out, stack, which, top, step)?;
            }
            Ok::<(), fmt::Error>(())
        })?;
    }
    for series in [
        store.pressure.series(),
        store.disks.series(),
        store.net.series(),
        store.temperatures.series(),
    ] {
        let top = line_peak(series).max(1.0);
        for history in series {
            write_line_path(out, history, 0.0, top, step)?;
        }
    }
    for gpu in &store.gpus {
        write_line_path(out, &gpu.busy, 0.0, 100.0, step)?;
    }
    for [up, down] in [store.disks.series(), store.net.series()].map(two) {
        let peak = spark_peak(up, down, 60);
        write_spark_half(out, up, 60, true, peak)?;
        write_spark_half(out, down, 60, false, peak)?;
    }
    if let Some(split) = frame.memory_split() {
        write!(out, "{}", Unit::Bytes.show(bytes(split.used())))?;
    }
    if let Some((received, sent)) = frame.net_rates() {
        write!(
            out,
            "{} {}",
            Unit::BytesPerSecond.show(received),
            Unit::BytesPerSecond.show(sent)
        )?;
    }
    for reading in frame.pressure.iter().filter_map(|reading| reading.ok()) {
        write!(out, "{}", Unit::Percent.show(reading))?;
    }
    for celsius in frame.hottest().into_iter().flatten() {
        write!(out, "{}", Unit::Celsius.show(celsius))?;
    }
    // At the newest sample: the history is short, and further back holds
    // nothing yet.
    let [memory, temperatures] = readouts;
    let memory_top = Graphed::Memory.stacked_peak(store);
    write_readout(out, memory, store, 1.0, memory_top)?;
    write_readout(out, temperatures, store, 1.0, 100.0)?;
    write!(out, "{:?} {:?}", frame.busiest_disk(), frame.fullest_vram())
}

/// The first two histories of `series`.
fn two(series: &[History<f64>]) -> [&History<f64>; 2] {
    [&series[0], &series[1]]
}

#[test]
fn a_steady_sample_allocates_nothing_in_the_window() {
    // The desktop has hwmon chips and GPUs; the board, thermal zones shown
    // beside a hwmon chip; the server, zones left out for its chips.
    for machine in [
        "desktop-32-threads",
        "arm-board-openrc",
        "server-lvm-raid-luks",
    ] {
        steady_on(machine);
    }
}

/// Samples `machine` until steady, then checks that a steady sample
/// allocates nothing.
fn steady_on(machine: &str) {
    let source = Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures")
            .join(machine),
    );
    let mut collectors = Collectors::new(&source);
    let handoff = Handoff::new(600);
    let mut reader = Reader::default();
    let mut latest = Frame::default();
    // Ten minutes at one a second: drawn in buckets of three.
    let mut store = Store::new(600);
    let mut out = Sink(0);
    let readouts = [
        PlotSpec {
            graphed: Graphed::Memory,
            kind: PlotKind::Stacked,
            series: vec![
                PlotSeries::new("Used", Colour::MemUsed),
                PlotSeries::hidden("Free"),
            ],
            unit: Unit::Bytes,
            interval: 1.0,
            ..PlotSpec::default()
        },
        PlotSpec {
            graphed: Graphed::Temperatures,
            series: vec![PlotSeries::new("CPU", Colour::TempCpu)],
            unit: Unit::Celsius,
            floor: 20.0,
            interval: 1.0,
            ..PlotSpec::default()
        },
    ];
    let mut at = Instant::now();
    let mut step = || {
        at += Duration::from_secs(1);
        let sample = collectors.take(at, true);
        handoff.post(&sample, SystemTime::now(), |_| {});
        let mailbox = reader
            .take(&handoff)
            .unwrap_or_else(|| panic!("{machine}: each sample is new"));
        latest.clone_from(mailbox.frame());
        store.clone_from(mailbox.store());
        drop(mailbox);
        assert!(
            draw(&mut out, &store, &latest, &readouts).is_ok(),
            "a sink takes everything"
        );
    };
    // The first samples grow every buffer, and the second has rates.
    step();
    step();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(before > 0, "the counting allocator is installed and counts");
    for _ in 0..5 {
        step();
    }
    assert_eq!(
        ALLOCATIONS.load(Ordering::Relaxed) - before,
        0,
        "{machine}: a steady sample allocated in the window's data"
    );
    assert!(out.0 > 0, "{machine}: something was drawn");
}
