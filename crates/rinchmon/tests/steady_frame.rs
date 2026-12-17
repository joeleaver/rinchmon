//! A steady sample allocates nothing on the window's side either: once the
//! frame, the histories and the window's copies of both have grown to the
//! machine, posting and recording a sample, copying it out and writing what
//! the cards draw from it must not touch the heap; nor must the hover
//! readout's, with the pointer resting on a graph; nor the app trees':
//! filling the app table, ordering its rows, keeping the line at the top,
//! asking the sampler for what is in view, and writing the rows and the
//! "biggest then" names; Memory's with a filter on, which marks every row
//! on every sample; nor the custom cards': a wanted set naming every class
//! of device, with selectors over several devices, totals and a device
//! that is not present, read by slot into the frame and pushed into its
//! rings, and every sensor's value and ring read back; and what a layout
//! of every widget kind draws from them ([`every_widget`]): graphs of each
//! kind and scale, small multiples, ranked bars and text lines, with the
//! ready-made Each disk and Each interface.
//!
//! The probe proves the same of taking the sample (its
//! `tests/steady_state.rs`). Sending the tick to the window is rinch's one
//! allocation per cross-thread send (rinch#3275), outside this measure.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

mod every_widget;

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::{self, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use rinchmon::apptree::{Filter, Line, Order, Shown, SortBy, anchor};
use rinchmon::card::BoundCard;
use rinchmon::custom::{Keep, Series, State, Want, Wanted};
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
use rinchmon_probe::names::{self, Selector};
use rinchmon_probe::sampler::{Collectors, ProcessPlan, Sample, SharedDemand};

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
fn draw(
    out: &mut Sink,
    store: &Store,
    frame: &Frame,
    readouts: &[PlotSpec; 2],
    cards: &[BoundCard],
) -> fmt::Result {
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
    write!(out, "{:?}", frame.busiest_disk())?;
    // What a custom card's widgets read: each sensor's value and state,
    // and the ring of each that keeps one.
    for sensor in frame.custom.sensors() {
        write!(out, "{} {:?}", sensor.value(), sensor.state())?;
        if let Series::Kept(history) = store.custom.series(sensor) {
            write_line_path(&mut *out, history, 0.0, 100.0, step)?;
        }
    }
    every_widget::draw(&mut *out, store, frame, cards)?;
    // What the glance strip reads of each GPU.
    for gpu in &frame.gpus.list {
        let values = &gpu.values;
        write!(
            out,
            "{:?} {:?} {:?} {:?}",
            values.busy.ok(),
            values.vram_percent(),
            values.hottest(),
            values.nearest_limit()
        )?;
    }
    Ok(())
}

/// What the app trees keep between samples.
#[derive(Default)]
struct Trees {
    order: Order,
    shown: Shown,
    /// No filter, for Load's tree.
    unfiltered: Filter,
    /// A filter, for Memory's.
    filter: Filter,
    lines: Vec<Line>,
    next: Vec<Line>,
    pids: Vec<u32>,
}

impl Trees {
    /// Orders, lays out and writes both trees of `frame` as the window does
    /// on a sample, and asks `demand` for the processes in view.
    fn draw(
        &mut self,
        out: &mut Sink,
        store: &Store,
        frame: &Frame,
        demand: &SharedDemand,
        at: Instant,
    ) -> fmt::Result {
        let table = &frame.apps;
        self.filter.mark(table);
        for (by, filter) in [
            (SortBy::Threads, &self.unfiltered),
            (SortBy::Ram, &self.filter),
        ] {
            self.order.resort(table, by, at);
            self.order
                .lines(table, &self.shown, false, filter, &mut self.next);
            write!(out, "{:?}", anchor(&self.lines, 0, &self.next))?;
            self.lines.clone_from(&self.next);
        }
        self.pids.clear();
        for line in &self.lines {
            let Some((_, row)) = table.find(line.id) else {
                continue;
            };
            self.pids.extend(row.pid());
            write!(
                out,
                "{}{}{}{:?}{:?}{:?}",
                table.text(row.label),
                table.text(row.tag),
                row.figures.threads,
                row.figures.waiting,
                row.change,
                row.card.nice
            )?;
        }
        demand.set(|demand| {
            demand.waiting_of.clear();
            demand.waiting_of.extend_from_slice(&self.pids);
        });
        for top in [store.biggest.using.latest(), store.biggest.ram.latest()]
            .into_iter()
            .flatten()
        {
            for entry in top {
                if let Some((name, value)) = store.biggest.named(entry) {
                    write!(out, "{name}{value}")?;
                }
            }
        }
        Ok(())
    }
}

/// The first two histories of `series`.
fn two(series: &[History<f64>]) -> [&History<f64>; 2] {
    [&series[0], &series[1]]
}

/// Whether every process in `sample` has had its proportional memory read,
/// or it has none: the plan reads it a few at a time, and the apps'
/// figures move until it has.
fn memory_read(sample: &Sample<'_>) -> bool {
    sample
        .processes
        .as_ref()
        .and_then(|processes| processes.as_ref().ok())
        .is_none_or(|processes| {
            processes
                .processes
                .iter()
                .all(|process| process.stat().kernel_thread || process.memory().is_some())
        })
}

/// A wanted set naming every class of device: selectors over each class's
/// devices, narrowed and not, totals, and a device no machine has.
fn every_class() -> Wanted {
    let name = |text: &str| -> names::SensorName {
        text.parse()
            .unwrap_or_else(|error| panic!("a sensor name: {error}"))
    };
    let selector = |text: &str, filter| {
        Want::selector(
            Selector::new(&name(text), filter, Vec::new()).unwrap_or_else(|| panic!("a selector")),
            Keep::History,
        )
    };
    let mut wanted = Wanted::new();
    wanted.push(selector("disk:*/read-rate", names::Filter::WholeDisks));
    wanted.push(Want::name(name("disk:*/busy"), Keep::History));
    wanted.push(Want::name(name("disk:*/queue"), Keep::Latest));
    wanted.push(selector("net:*/rx-rate", names::Filter::Physical));
    wanted.push(Want::name(name("net:*/link-speed"), Keep::Latest));
    wanted.push(Want::name(name("gpu:*/busy"), Keep::History));
    wanted.push(Want::name(name("gpu:*/vram-used"), Keep::Latest));
    wanted.push(Want::name(name("disk:total/write-rate"), Keep::History));
    wanted.push(Want::name(name("net:total/tx-rate"), Keep::Latest));
    wanted.push(Want::name(
        name("disk:wwid=eui.ffffffffffffffff/busy"),
        Keep::History,
    ));
    wanted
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
    let demand = SharedDemand::default();
    let plan = ProcessPlan {
        refresh_every: 2,
        cgroups_every: 2,
        ..ProcessPlan::default()
    };
    let mut collectors = Collectors::new(&source).with_processes(&source, plan, demand.clone());
    let mut trees = Trees::default();
    // Upper case, so that matching folds case; a letter most names and
    // command lines hold, so that many rows show and open.
    trees.filter.set("S");
    let handoff = Handoff::new(600, 600);
    let layout = every_widget::file();
    let mut wanted = every_class();
    let declared = every_widget::declare(&layout, &mut wanted);
    let version = handoff.wanted().set(wanted);
    let cards = every_widget::bind(&layout, declared, version);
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
        let settled = memory_read(&sample);
        handoff.post(&sample, SystemTime::now(), |_| {});
        let mailbox = reader
            .take(&handoff)
            .unwrap_or_else(|| panic!("{machine}: each sample is new"));
        latest.clone_from(mailbox.frame());
        store.catch_up(mailbox.store());
        drop(mailbox);
        // Every row that has children is open, as far as a reader can open
        // them: from the first sample, before the measure.
        if trees.shown.expanded.is_empty() {
            let open = latest.apps.rows().iter().filter(|row| row.children > 0);
            trees.shown.expanded.extend(open.map(|row| row.id));
            // A process's history is open too.
            let process = latest.apps.rows().iter().find_map(|row| row.process);
            demand.set(|demand| demand.history_of = process);
        }
        assert!(
            draw(&mut out, &store, &latest, &readouts, &cards).is_ok(),
            "a sink takes everything"
        );
        assert!(
            trees.draw(&mut out, &store, &latest, &demand, at).is_ok(),
            "a sink takes everything"
        );
        settled
    };
    // The first samples grow every buffer, the second has rates, and those
    // until every process's memory is read move the apps' figures.
    let mut warming = 0;
    while !step() {
        warming += 1;
        assert!(warming < 60, "the plan reads every process's memory");
    }
    step();
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(before > 0, "the counting allocator is installed and counts");
    for _ in 0..5 {
        assert!(step(), "memory read once stays read");
    }
    assert_eq!(
        ALLOCATIONS.load(Ordering::Relaxed) - before,
        0,
        "{machine}: a steady sample allocated in the window's data"
    );
    assert!(out.0 > 0, "{machine}: something was drawn");
    shown(machine, &store, &latest, &trees);
    custom_shown(machine, &store, &latest, version);
    every_widget::assert_found(machine, &latest, &cards);
}

/// Checks that the wanted set was resolved and kept: every class's
/// sensors, a ring for each history-keeping one, and the missing device
/// shown as not present.
fn custom_shown(machine: &str, store: &Store, latest: &Frame, version: u64) {
    let readings = &latest.custom;
    assert_eq!(
        readings.version(),
        version,
        "{machine}: the set was resolved"
    );
    assert!(
        readings.sensors().len() > 2,
        "{machine}: the selectors took devices"
    );
    assert!(
        readings
            .sensors()
            .any(|sensor| matches!(sensor.state(), State::NotPresent { .. })),
        "{machine}: the missing device is not present"
    );
    let kept = readings
        .sensors()
        .filter(|sensor| matches!(store.custom.series(*sensor), Series::Kept(_)))
        .count();
    assert_eq!(
        kept,
        store.custom.len(),
        "{machine}: a ring per kept series"
    );
    if machine == "desktop-32-threads" {
        let gpus = readings
            .sensors()
            .filter(|sensor| sensor.quantity() == names::Quantity::GpuBusy)
            .count();
        assert_eq!(gpus, 2, "a selector over several GPUs");
    }
}

/// Checks that the steady samples of `machine` showed what the window shows:
/// its processes, the trees' lines, the biggest apps and the open process's
/// history.
fn shown(machine: &str, store: &Store, latest: &Frame, trees: &Trees) {
    assert!(
        latest.apps.rows().iter().any(|row| row.pid().is_some()),
        "{machine}: the fixture's processes are in the table"
    );
    assert!(!trees.lines.is_empty(), "{machine}: the trees have lines");
    assert!(
        store.process.process.is_some() && !store.process.threads.series()[0].is_empty(),
        "{machine}: the open process's history is graphed"
    );
    let named = |top: Option<[rinchmon::biggest::Entry; 3]>| {
        top.is_some_and(|top| {
            top.iter()
                .any(|&entry| store.biggest.named(entry).is_some())
        })
    };
    // The other machines' fixtures hold no memory, and nothing is the
    // biggest of nothing.
    let holds_memory = latest.apps.rows().iter().any(|row| row.figures.ram > 0);
    assert_eq!(
        named(store.biggest.ram.latest()),
        holds_memory,
        "{machine}: the biggest apps are named, if any hold memory"
    );
}
