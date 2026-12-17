//! The app trees hold steady under process churn: with processes starting,
//! ending and using CPU time on every sample, every app opened to its
//! processes in both trees, and Memory's filtered, so that the rows it
//! keeps come and go with the processes, neither the live heap nor the
//! window's node count grows.
//!
//! The heap is measured as the memory soak (`soak.rs`) measures it: the
//! floors of windows of rounds and the Theil–Sen slope through them, at
//! most [`MAX_GROWTH`] bytes a round. A row, a buffer or a string kept for
//! each process that came and went raises every floor after it. The node
//! count is each window's most, through the same slope: a node kept for an
//! ended row would add one for every process.
//!
//! Its floors scatter more than the memory soak's: about 80 kB (one
//! standard deviation) from window to window, against about 9 kB, in traces
//! of 6,000 rounds recorded every round (2026-12-11, four on CI's runners
//! and two locally). The scatter is rinch letting go of text layouts and
//! parsed styles for a while and making them again, as the trees re-sort
//! (heaptrack); it does not follow how many rows are shown, and it wanders
//! slowly, so longer windows barely narrow it. More windows do. Over the
//! memory soak's 20, the slope through floors this scattered spread by
//! 47 bytes a round on CI (64 runs, the most 127.5), about one false
//! failure in 200; so this soak measures [`WINDOWS`] (40). Over 40, every
//! stretch of those traces gives a slope between −33 and +50 bytes a round.
//!
//! A step in the heap that stays, such as an app's history kept twice
//! (600,000 bytes at 20 ms), tilts the slope past the limit when it comes in
//! the middle half of the measured rounds (windows 11 to 30), as it did in
//! the middle 45% over 20 windows; `growth_measure.rs` checks both on
//! recorded floors.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test. It takes minutes, so it is ignored by plain `cargo test` and runs
//! in the Soak CI job, in a release build:
//!
//! ```text
//! cargo test --release -p rinchmon --test tree_soak -- --ignored --nocapture
//! ```

mod churn;
mod easing;
mod fixture;
mod growth;
mod heap;
mod paced;

use std::time::Duration;

use rinchmon::settings::{Detail, Interval, Keep, Settings};
use rinchmon_probe::sampler::Config;

use growth::{MAX_GROWTH, WINDOW, slope};
use paced::Paced;
use rinch::testing::TestApp;

/// Sampling every 20 ms, sensors included: quick, so the test runs many
/// rounds.
const BRISK: Config = Config {
    interval: Duration::from_millis(20),
    sensors_interval: Duration::from_millis(20),
};

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// Windows measured after the warm-up: twice the memory soak's, as this
/// soak's floors scatter more (see the notes above).
const WINDOWS: usize = 40;

/// Rounds before the apps are opened: every app the churn starts processes
/// in has a row to open.
const SETTLE: usize = 40;

/// Rounds after the apps are opened and before measuring: the history
/// fills, the first processes the churn started have ended and greyed out,
/// and what the window keeps reaches its steady size (as in `soak.rs`).
const WARM_UP: usize = 600;

/// The most the window's nodes may grow, a round, as the slope through
/// each window's most. Rows come and go as processes do, so a window's
/// most moves by a row or so, but a node kept for each ended process would
/// add two a round.
const MAX_NODE_GROWTH: f64 = 0.05;

/// What Memory's tree is filtered on.
const FILTER: &str = "e";

/// The scroll each step through a tree takes: a few rows, less than the
/// rows a tree shows, so that no app is scrolled past unseen.
const SCROLL_STEP: f64 = 72.0;

/// The most steps through one tree before the test gives up: far more than
/// the fixture's apps need.
const MAX_STEPS: usize = 200;

#[test]
#[ignore = "soak: run by the Soak CI job, in release"]
fn trees_hold_steady_under_process_churn() {
    let settings = Settings {
        interval: Interval::FiveSeconds,
        keep: Keep::TwoMinutes,
        load_detail: Detail::Advanced,
        memory_detail: Detail::Advanced,
        ..Settings::default()
    };
    let mut paced = Paced::mount(settings, BRISK, None).expect("the fixture copied");
    let round = |paced: &mut Paced| {
        paced.step().expect("the machine moved on");
        paced.show();
    };
    for _ in 0..SETTLE {
        round(&mut paced);
    }
    // Every app open to its processes, the pointer then off the trees so
    // that they re-sort.
    let apps = open_every_app(&mut paced.app, "load") + open_every_app(&mut paced.app, "mem");
    assert!(apps > 4, "only {apps} apps opened");
    // Memory's tree filtered on a letter most command lines hold.
    paced.app.click_on("[data-area=mem] .rinchmon-panel-title");
    paced.app.type_text(FILTER);
    paced.app.settle();
    let filtered = paced
        .app
        .query("[data-area=mem] .rinchmon-filter-field")
        .and_then(|field| field.live_value());
    assert_eq!(filtered.as_deref(), Some(FILTER), "Memory's tree filtered");
    paced.app.mouse_move(0.0, 0.0);
    let opened = paced
        .app
        .query_all(".rinchmon-apptree-row[data-depth=\"1\"]")
        .len();
    let room = Room::measure(&paced.app);
    eprintln!("{apps} apps opened, {opened} process rows shown, {room}");
    assert!(room.slots > 0, "the trees show no rows: {room}");
    assert!(
        opened >= room.slots / 2,
        "only {opened} process rows shown, {room}: at least {} wanted",
        room.slots / 2
    );
    for _ in 0..WARM_UP {
        round(&mut paced);
        paced.look();
    }

    let mut floors = [0_usize; WINDOWS];
    let mut peaks = [0_usize; WINDOWS];
    let mut nodes = [0_usize; WINDOWS];
    for ((floor, peak), most) in floors.iter_mut().zip(&mut peaks).zip(&mut nodes) {
        *floor = usize::MAX;
        heap::reset_peak();
        for _ in 0..WINDOW {
            round(&mut paced);
            *floor = (*floor).min(heap::live());
            *most = (*most).max(paced.app.query_all("*").len());
            paced.look();
        }
        *peak = heap::peak();
    }

    let rounds = WARM_UP + WINDOW * WINDOWS;
    assert!(
        paced.changes() > rounds / 4,
        "the Load figure changed only {} times in {rounds} rounds: the window \
         did not keep up with the samples, so this measured nothing",
        paced.changes()
    );
    paced.eased().check("rounds");
    let growth = slope(&floors);
    let shown = |values: &[usize]| {
        values
            .iter()
            .map(|bytes| format!("{:.2}", heap::mib(*bytes)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (floors, peaks) = (shown(&floors), shown(&peaks));
    eprintln!(
        "growth {growth:.1} bytes a round; window floors in MiB: {floors}; \
         peaks: {peaks}; nodes: {nodes:?}"
    );
    assert!(
        growth <= MAX_GROWTH,
        "the live heap grew {growth:.1} bytes a round over {} rounds of process \
         churn, more than {MAX_GROWTH} (window floors in MiB: {floors}; peaks: \
         {peaks})",
        WINDOW * WINDOWS
    );
    let node_growth = slope(&nodes);
    assert!(
        node_growth <= MAX_NODE_GROWTH,
        "the window's nodes grew {node_growth:.3} a round over {} rounds of \
         process churn: {nodes:?}",
        WINDOW * WINDOWS
    );
}

/// How many rows the Load and Memory trees' lists have room for, and what
/// that was measured from. The trees mount only the rows their lists show
/// (and a few beyond), so how many process rows the soak can open follows
/// the lists' heights, and those the window's: at least half the rows the
/// lists show are to be processes.
struct Room {
    /// Rows the two lists show, together.
    slots: usize,
    /// Load's list's height.
    load: f32,
    /// Memory's list's height.
    mem: f32,
    /// A row's height, as the stylesheet sets it
    /// (`--rinchmon-tree-row-height`), read from a mounted process row.
    row: f32,
}

impl Room {
    /// The room in `app`'s trees, once a process row is mounted; none
    /// before.
    fn measure(app: &TestApp) -> Self {
        let row = app
            .query_all(".rinchmon-apptree-row[data-depth=\"1\"]")
            .first()
            .map_or(0.0, |process| app.bounds(process).height);
        let shown = |area: &str| {
            app.bounds(format!("[data-area={area}] .rinch-vlist").as_str())
                .height
        };
        let (load, mem) = (shown("load"), shown("mem"));
        let slots = if row > 0.0 {
            rows_in(load, row) + rows_in(mem, row)
        } else {
            0
        };
        Self {
            slots,
            load,
            mem,
            row,
        }
    }
}

impl std::fmt::Display for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "room for {} rows (lists {} and {} high, rows {})",
            self.slots, self.load, self.mem, self.row
        )
    }
}

/// How many whole rows `row` high fit in `height`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a list's height over a row's, floored: a few dozen at most, and neither is negative"
)]
fn rows_in(height: f32, row: f32) -> usize {
    (height / row).floor().max(0.0) as usize
}

/// Opens every app in the tree of `area` (`load` or `mem`) and returns how
/// many it opened, leaving the tree scrolled back to its top.
///
/// The tree is a virtual list: only the rows in or near its view are
/// mounted, and an app opened pushes those below it away, unmounting them.
/// So the closed apps are looked for again after every click, never clicked
/// from a list read beforehand, and only those whose chevron is inside the
/// list's box: a mounted row just outside it is clipped, and a click there
/// would land on something else. The tree is scrolled a few rows at a time
/// to reach the apps below; it has reached its end when a step leaves the
/// list's spacer, whose box moves up as the list scrolls, where it was.
fn open_every_app(app: &mut TestApp, area: &str) -> usize {
    let chevrons =
        format!("[data-area={area}] .rinchmon-apptree-row[data-depth=\"0\"] .rinchmon-chevron");
    let list = format!("[data-area={area}] .rinch-vlist");
    let spacer = format!("[data-area={area}] .rinch-vlist__spacer");
    let scrolled = |app: &TestApp| app.bounds(spacer.as_str()).y;
    let mut opened = 0;
    for _ in 0..MAX_STEPS {
        loop {
            let view = app.bounds(list.as_str());
            let Some(closed) = app.query_all(&chevrons).into_iter().find(|chevron| {
                let centre = {
                    let b = app.bounds(chevron);
                    b.y + b.height / 2.0
                };
                app.text(chevron) == "▸" && centre > view.y && centre < view.y + view.height
            }) else {
                break;
            };
            app.click_on(&closed);
            app.settle();
            assert_ne!(
                app.text(&closed),
                "▸",
                "a click on a closed app in {area}'s tree did not open it"
            );
            opened += 1;
        }
        let before = scrolled(app);
        app.wheel_on(list.as_str(), 0.0, SCROLL_STEP);
        app.settle();
        // Under half a pixel: the list did not move.
        if (scrolled(app) - before).abs() < 0.5 {
            app.wheel_on(list.as_str(), 0.0, -1e6);
            app.settle();
            return opened;
        }
    }
    panic!("{area}'s tree did not reach its end in {MAX_STEPS} steps");
}
