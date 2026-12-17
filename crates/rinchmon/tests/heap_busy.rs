//! The window's heap on a busy machine: thousands of processes, two in
//! five of them kernel threads, a hundred and twenty apps, one process in
//! twenty with a command line of 32 to 64 KiB, and a hundredth of them
//! starting and ending on every sample ([`Generated`]), with both trees in
//! Advanced. The heap budget's fixture (`heap_budget.rs`) runs a few dozen
//! processes, too few to see what each costs.
//!
//! Two things are held: the most heap live at [`BUSY`] processes, and what
//! each process adds, the slope of that peak from [`FEW`] processes to
//! [`BUSY`]. The live heap is counted as in `heap_budget.rs`.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

#[expect(
    dead_code,
    reason = "the churn's shared support; this one brings its own processes, never the fixture's"
)]
mod churn;
mod easing;
mod fixture;
mod generated;
mod heap;
#[expect(
    dead_code,
    reason = "the paced window's shared support; this one mounts it over its own machine"
)]
mod paced;

use std::io;
use std::time::Duration;

use rinchmon::settings::{Detail, Settings};
use rinchmon_probe::sampler::Config;

use churn::Churn;
use fixture::DESKTOP;
use generated::Generated;
use paced::Paced;

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Processes on the busy machine.
const BUSY: usize = 2_000;

/// Processes on the machine the slope is measured from.
const FEW: usize = 200;

/// The most live heap the window may hold at [`BUSY`] processes, in bytes.
///
/// Raised from 28 to 29 MiB on 2026-12-14, when rinch began easing a
/// percentage width (joeleaver/rinch#2051) and the bars' transitions ran:
/// the many tree-row segments easing at once raise the peak by about
/// 0.4 MiB, a cost that does not grow. Measured that day at 2,000
/// processes, each pair side by side: `main` before the change, 27.93 MiB
/// in a debug build and 26.49 in release; with it, 28.34 and 26.91; with
/// it but the bars' transitions taken out, 26.57 in release. The slope
/// stayed where it was: 3,928 and 3,899 bytes a process in debug, 3,887
/// and 3,845 in release. 29 MiB leaves the same room over the debug
/// figure that 28 did over 2026-12-12's.
///
/// Measured on 2026-12-12: 26.49 and 26.86 MiB at 2,000 processes in a
/// debug build, 26.26 twice in release; 19.6 MiB (20.6 in debug) at 200.
/// It was 31.2 MiB (31.3 in debug) before rinch parsed its component
/// stylesheets only when a component of the kind is first made
/// (rinch#3340), and 35.5 MiB (35.4 in release) before a history column
/// was stored only once its values moved, entries were merged in place
/// rather than built anew in a second list, the trackers' lists grew to
/// what is wanted, a working folder was held once and an app's unit memory
/// was kept apart from the process rows. Before an app's history kept one
/// ring of its memory, the table its rows once and their labels in its text
/// buffer, it was 41.8 MiB and 30.3 MiB; before command lines were cut at
/// [`CMDLINE_KEPT`](rinchmon_probe::process::CMDLINE_KEPT), processes
/// boxed, history rings kept as columns, the trees' text kept in one
/// buffer a table and lists grown by an eighth rather than doubled, 57.7
/// MiB and 32.0 MiB. 28 MiB left about 4% for the scatter between runs
/// and machines while catching any of those coming back. Of the 19.6 MiB
/// a window over 200 processes holds, about 9 MiB is rinch's software
/// frame-sized buffers and 3.5 MiB the 77 apps' ten minutes of history:
/// 6,000 samples of 8 bytes each at this test's 100 ms, ten times what the
/// default 1 s interval keeps.
///
/// Raised from 29 to 30.5 MiB on 2026-12-15, when the overview became a
/// scroll container so that a window shorter than its cards' floors
/// scrolls (rinchmon#44). rinch keeps about 1.3 MiB for an overflow
/// container over a subtree that size, even when nothing scrolls, and the
/// same with `overflow:hidden` or `overflow-y:clip` as with `auto`
/// (joeleaver/rinch#3660). Measured that day at 2,000 processes in a debug
/// build, each run in turn with the others on one machine: the commit
/// before, 27.79 to 27.93 MiB over seven runs; with the change, 29.14 to
/// 29.43 over seventeen; with it but the overview's `overflow-y` taken
/// out, 27.99 to 28.04 over three (the rest of the change costs 0.1 MiB).
/// The step is the same at 200 processes, about 21.1 to 22.6 MiB, so the
/// slope is unchanged.
/// `main` measured 27.94 to 28.02 and 2026-12-14's last green commit 27.62
/// to 27.73, so the earlier budget still held there. 30.5 MiB leaves
/// about 1 MiB (3.6%) over the highest run; the 1.5 MiB comes back out when
/// rinch#3660 is fixed.
///
/// Lowered from 30.5 to 29 MiB on 2026-12-16, when rinch moved to cd71b0c,
/// whose software painter keeps no mask for a clip that covers whole pixels
/// (joeleaver/rinch#3736, fixing rinch#3660), with rinch's `a11y` feature
/// on. Measured that day at 2,000 processes, on `main` (31bea57) and then
/// with the change, one run after another on one machine: in release,
/// 28.85 to 28.91 MiB over three runs before, 26.27 to 26.29 over three
/// after; in a debug build, 29.90 to 30.04 over six before, 27.33 to 27.92
/// over twelve after. At 200 processes it went from about 22.1 to 19.5 MiB
/// in release and 23.4 to 20.9 in debug. 29 MiB leaves about 1.1 MiB
/// (3.9%) over the highest debug run, as 30.5 did.
///
/// After the change the debug peak at 2,000 processes falls in two groups,
/// 27.33 to 27.49 MiB in seven runs and 27.73 to 27.92 in five, where
/// before it was within 0.14 MiB. The slope follows it: 3,753 to 3,836
/// bytes a process over the six debug runs before, 3,759 to 4,141 over the
/// twelve after, two of them over [`PER_PROCESS`]. In release it stayed
/// where it was: 3,901 to 3,992 before, 3,858 to 3,971 after.
const BUSY_BUDGET: usize = 58 << 19;

/// The most heap each process may add, in bytes: the slope of the peak
/// from [`FEW`] processes to [`BUSY`].
///
/// Measured on 2026-12-12: 3,421 and 3,670 bytes a process in a debug
/// build, 3,888 and 3,882 in release. Of that, its `Process` takes 736
/// bytes and its command line about 360; its history about 1,200: an
/// entry of about 240 bytes and the columns whose values moved (800 bytes
/// for its CPU, which in this test most processes use); and its two rows,
/// the sampler's table's and the window's copy, about 290 bytes each with
/// about 140 of text in each table's one buffer; the trackers and the
/// trees' order take the rest. It was about 3,950 before rinch#3340, 6,105
/// before a history's columns were stored only once they moved and an
/// app's unit memory kept apart from the rows, 6,670 with three copies of
/// each row and their labels and tags on the heap, and 14,950 before that.
/// 4,032 leaves about 4%.
const PER_PROCESS: usize = 4_032;

/// Sampling every 100 ms: quick, while leaving a debug build time to read
/// thousands of processes.
const QUICK: Config = Config {
    interval: Duration::from_millis(100),
    sensors_interval: Duration::from_millis(100),
};

/// Rounds before measuring: every process has been sampled with its
/// command line, memory and I/O, and some have ended and been replaced.
const WARM_UP: usize = 20;

/// Rounds measured.
const MEASURED: usize = 40;

/// The most live heap over [`MEASURED`] rounds of a window over `count`
/// generated processes.
fn peak(count: usize) -> io::Result<usize> {
    let churn = Churn::moving(DESKTOP, |root| Generated::start(root, count))?;
    let settings = Settings {
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let mut paced = Paced::over(churn, settings, QUICK);
    for _ in 0..WARM_UP {
        paced.step()?;
        paced.show();
        paced.look();
    }
    heap::reset_peak();
    for _ in 0..MEASURED {
        paced.step()?;
        paced.show();
        paced.look();
    }
    let peak = heap::peak();
    let rounds = WARM_UP + MEASURED;
    assert!(
        paced.changes() > rounds / 4,
        "the Load figure changed only {} times in {rounds} rounds at {count} processes: \
         the window did not keep up with the samples, so this measured nothing",
        paced.changes()
    );
    paced.eased().check("rounds");
    Ok(peak)
}

#[test]
fn heap_stays_within_budget_on_a_busy_machine() {
    let few = peak(FEW).expect("the machine made and moved");
    let busy = peak(BUSY).expect("the machine made and moved");
    let per_process = busy.saturating_sub(few) / (BUSY - FEW);
    eprintln!(
        "live heap peak {:.2} MiB at {FEW} processes, {:.2} MiB at {BUSY}: \
         {per_process} bytes a process",
        heap::mib(few),
        heap::mib(busy)
    );
    assert!(
        busy <= BUSY_BUDGET,
        "the live heap reached {:.2} MiB at {BUSY} processes, over its budget of {:.2} MiB",
        heap::mib(busy),
        heap::mib(BUSY_BUDGET)
    );
    assert!(
        per_process <= PER_PROCESS,
        "each process added {per_process} bytes to the live heap, more than {PER_PROCESS}"
    );
}
