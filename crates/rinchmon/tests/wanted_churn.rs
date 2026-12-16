//! Changing the custom cards' wanted set many times leaks nothing: after
//! 1,000 changes, between sets of every size (selectors over every class,
//! totals, names of devices that are not present, past the cap on kept
//! series), the heap live with the first set again is what it was. A ring
//! or a table left behind by a layout that went would hold its bytes.
//!
//! Both sides are measured: the sampler's frame and store, and the
//! window's copies of them, as the window keeps them.
//!
//! The counter is process-wide, so this is its own test binary with a single
//! test: nothing else runs while it measures.

#[expect(
    dead_code,
    reason = "the heap counter's shared support; this one reads the live count, never the peak"
)]
mod heap;

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use rinchmon::custom::{Keep, MAX_KEPT, Want, Wanted};
use rinchmon::frame::Frame;
use rinchmon::mailbox::{Handoff, Reader};
use rinchmon::store::Store;
use rinchmon_probe::Source;
use rinchmon_probe::names::{Filter, Selector, SensorName};
use rinchmon_probe::sampler::Collectors;

#[global_allocator]
static GLOBAL: heap::Counting = heap::Counting;

/// How many times the set changes.
const CHANGES: usize = 1_000;

/// The samples each history keeps: ten minutes at one a second, so a
/// ring is 4,800 bytes.
const CAPACITY: usize = 600;

/// What the heap may hold above where it was, in bytes: less than a ring,
/// and less than a thousand leaks of the smallest table entry.
const SLACK: usize = 1_024;

/// The name `text` writes.
fn name(text: &str) -> SensorName {
    text.parse()
        .unwrap_or_else(|error| panic!("a sensor name: {error}"))
}

/// The `n`th of the sets the test changes between: they differ in size,
/// in what keeps a history, and in the classes they name.
fn set(n: usize) -> Wanted {
    let mut wanted = Wanted::new();
    let keep = if n.is_multiple_of(2) {
        Keep::History
    } else {
        Keep::Latest
    };
    match n % 5 {
        0 => {
            wanted.push(Want::name(name("disk:*/busy"), keep));
            wanted.push(Want::name(name("gpu:*/busy"), Keep::History));
        }
        1 => {
            let selector = Selector::new(&name("net:*/rx-rate"), Filter::Physical, Vec::new())
                .unwrap_or_else(|| panic!("a selector"));
            wanted.push(Want::selector(selector, Keep::History));
            wanted.push(Want::name(name("net:total/tx-rate"), keep));
        }
        2 => {
            // Past the cap: the extra series are refused.
            for _ in 0..=MAX_KEPT + n % 7 {
                wanted.push(Want::name(name("disk:total/read-rate"), Keep::History));
            }
        }
        3 => {
            wanted.push(Want::name(
                name("disk:wwid=eui.ffffffffffffffff/busy"),
                keep,
            ));
            wanted.push(Want::name(name("gpu:*/vram-used"), keep));
        }
        _ => {}
    }
    for _ in 0..n % 3 {
        wanted.push(Want::name(name("disk:*/write-rate"), keep));
    }
    wanted
}

/// The sampler's side and the window's, as the window keeps them.
struct Sides {
    collectors: Collectors,
    handoff: Handoff,
    reader: Reader,
    latest: Frame,
    store: Store,
    start: Instant,
    seconds: u64,
}

impl Sides {
    /// Posts a sample and copies it to the window's side.
    fn step(&mut self) {
        self.seconds += 1;
        let sample = self
            .collectors
            .take(self.start + Duration::from_secs(self.seconds), false);
        self.handoff.post(&sample, SystemTime::now(), |_| {});
        let mailbox = self
            .reader
            .take(&self.handoff)
            .unwrap_or_else(|| panic!("a new sample"));
        self.latest.clone_from(mailbox.frame());
        self.store.catch_up(mailbox.store());
    }

    /// Asks for `wanted` and takes two samples with it: the first resolves
    /// it, the second is steady.
    fn want(&mut self, wanted: Wanted) {
        self.handoff.wanted().set(wanted);
        self.step();
        self.step();
    }
}

#[test]
fn a_thousand_changes_of_the_wanted_set_leave_the_heap_where_it_was() {
    let source = Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../rinchmon-probe/tests/fixtures/desktop-32-threads"),
    );
    let mut sides = Sides {
        collectors: Collectors::new(&source),
        handoff: Handoff::new(CAPACITY, CAPACITY),
        reader: Reader::default(),
        latest: Frame::default(),
        store: Store::new(CAPACITY),
        start: Instant::now(),
        seconds: 0,
    };
    let first = set(0);
    for _ in 0..3 {
        sides.want(first.clone());
    }
    let before = heap::live();
    let mut most = before;
    for change in 1..=CHANGES {
        sides.want(set(change));
        most = most.max(heap::live());
        if change % 100 == 0 {
            sides.want(first.clone());
            let now = heap::live();
            assert!(
                now <= before + SLACK,
                "after {change} changes the heap holds {now} bytes, {} more than the \
                 {before} it held",
                now - before
            );
        }
    }
    sides.want(first.clone());
    let after = heap::live();
    eprintln!(
        "live heap with the first set {before} bytes; after {CHANGES} changes {after}; \
         at most {most} ({:.2} MiB) in between",
        heap::mib(most)
    );
    assert!(
        sides.latest.custom.sensors().next().is_some(),
        "the first set is resolved"
    );
    assert!(
        after <= before + SLACK,
        "the heap grew from {before} to {after} bytes"
    );
}
