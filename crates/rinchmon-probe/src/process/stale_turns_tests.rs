//! Whose proportional memory is read in turn: a big read is paid for over
//! the samples after it, a new process waits until it has run a while,
//! and neither new processes nor big re-reads can starve the other.

use std::time::{Duration, Instant};

use super::tests::{plan, readable, stale};
use super::*;
use crate::process::{ProcessReader, Reads};
use crate::test_support::{FakeProcess, fake_process, scratch};

#[test]
fn a_big_read_is_paid_for_after_it_and_a_newcomer_cannot_delay_it() {
    let (dir, source) = scratch();
    // 8 MiB and 1 MiB, unread; a sample's worth is 2 MiB.
    readable(&dir, 10, 8_192);
    readable(&dir, 11, 1_024);
    // Read as soon as found: this is about the cost, not the wait.
    let plan = MemoryPlan {
        bytes_per_sample: 2 << 20,
        wait: Duration::ZERO,
        ..plan(10)
    };
    let mut reader = ProcessReader::new(&source);
    let (mut credit, mut scratch) = (MemoryCredit::default(), Vec::new());
    let (mut chosen, mut at) = (Vec::new(), Instant::now());
    // Each sample reads what the one before chose, as the sampler does.
    let mut sample = |credit: &mut MemoryCredit| {
        let reads = Reads {
            memory_of: &chosen.clone(),
            ..Reads::default()
        };
        at += Duration::from_secs(1);
        let processes = reader.sample(at, &reads).expect("lists");
        stale_memory(processes, &[], at, &plan, credit, &mut scratch, &mut chosen);
        chosen.clone()
    };
    // The 8 MiB one is chosen at once, though it is four samples' worth,
    // and the small one waits behind it...
    assert_eq!(sample(&mut credit), [10]);
    assert_eq!(credit.first_reads, -(6 << 20));
    // ...while three samples pay for it. A newcomer arriving meanwhile
    // takes nothing that was saved: there is no saving to lose.
    readable(&dir, 12, 512);
    for _ in 0..3 {
        assert_eq!(sample(&mut credit), Vec::<u32>::new());
    }
    // Then the newcomer, the biggest unread, and the other.
    assert_eq!(sample(&mut credit), [11, 12]);
    // Nothing is left to read, and the credit kept is a sample's worth.
    let mut plenty = MemoryCredit {
        rereads: i64::MAX - 1,
        first_reads: i64::MAX - 1,
    };
    assert_eq!(sample(&mut plenty), Vec::<u32>::new());
    assert_eq!(plenty.first_reads, 2 << 20);
}

#[test]
fn a_process_is_first_read_once_it_has_run_for_the_wait() {
    let (dir, source) = scratch();
    readable(&dir, 10, 1_024);
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    // Running at the first sample: read at once, its age unknown.
    let processes = reader.sample(start, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, start, &plan(4)), [10]);
    // One that starts while sampling waits ten seconds from when a sample
    // first found it, however big it is.
    readable(&dir, 11, 1 << 20);
    let found = start + Duration::from_secs(1);
    for second in 0..10 {
        let at = found + Duration::from_secs(second);
        let processes = reader.sample(at, &Reads::default()).expect("lists");
        assert_eq!(
            stale(processes, at, &plan(4)),
            [10],
            "{second} s after it was found"
        );
    }
    let at = found + Duration::from_secs(10);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    assert_eq!(stale(processes, at, &plan(4)), [11, 10]);
}

#[test]
fn new_processes_cannot_starve_reading_again() {
    let (dir, source) = scratch();
    // Three read processes, all out of date by the time the new ones come.
    for pid in [10, 11, 12] {
        readable(&dir, pid, 1_024);
    }
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    let reads = Reads {
        memory_of: &[10, 11, 12],
        ..Reads::default()
    };
    reader.sample(start, &reads).expect("lists");
    // A backlog of big new processes, each a sample's whole budget, waited
    // for and unread.
    for pid in 100..140 {
        readable(&dir, pid, 1 << 20);
    }
    let plan = MemoryPlan {
        bytes_per_sample: 1 << 30,
        ..plan(4)
    };
    let found = start + Duration::from_secs(1);
    reader.sample(found, &Reads::default()).expect("lists");
    let at = found + Duration::from_secs(60);
    let processes = reader.sample(at, &Reads::default()).expect("lists");
    let (mut credit, mut scratch, mut chosen) = (MemoryCredit::default(), Vec::new(), Vec::new());
    stale_memory(
        processes,
        &[],
        at,
        &plan,
        &mut credit,
        &mut scratch,
        &mut chosen,
    );
    // Half the four reads go to the old ones, with half the bytes: a new
    // one's cost cannot use up what theirs need. The first new one spends
    // the other half, and more, so the fourth waits.
    assert_eq!(chosen.len(), 3, "{chosen:?}");
    assert!(
        chosen[..2].iter().all(|pid| [10, 11, 12].contains(pid)),
        "{chosen:?}"
    );
    assert!(chosen[2] >= 100, "{chosen:?}");
    // On the next sample the new ones are still paying for that read, and
    // the old ones are read all the same.
    stale_memory(
        processes,
        &[],
        at,
        &plan,
        &mut credit,
        &mut scratch,
        &mut chosen,
    );
    assert_eq!(chosen.len(), 2, "{chosen:?}");
    assert!(
        chosen.iter().all(|pid| [10, 11, 12].contains(pid)),
        "{chosen:?}"
    );
    // With no new processes waiting, reading again takes every read.
    let waiting = MemoryPlan {
        wait: Duration::from_secs(3_600),
        ..plan
    };
    stale_memory(
        processes,
        &[],
        at,
        &waiting,
        &mut MemoryCredit::default(),
        &mut scratch,
        &mut chosen,
    );
    assert_eq!(chosen.len(), 3, "{chosen:?}");
}

#[test]
fn a_big_re_read_cannot_starve_new_processes() {
    let (dir, source) = scratch();
    // Read at 1 GiB, then grown to 4: it has moved, and stays moved while
    // it is not read again.
    readable(&dir, 10, 1 << 20);
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    let reads = Reads {
        memory_of: &[10],
        ..Reads::default()
    };
    reader.sample(start, &reads).expect("lists");
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            rss_kib: 4 << 20,
            ..FakeProcess::default()
        },
    );
    readable(&dir, 11, 1_024);
    readable(&dir, 12, 2_048);
    reader.sample(start, &Reads::default()).expect("lists");
    let plan = MemoryPlan {
        bytes_per_sample: 1 << 30,
        ..plan(4)
    };
    let (mut credit, mut scratch, mut chosen) = (MemoryCredit::default(), Vec::new(), Vec::new());
    let mut moved_reads = 0;
    for second in 10..20 {
        let at = start + Duration::from_secs(second);
        let processes = reader.sample(at, &Reads::default()).expect("lists");
        stale_memory(
            processes,
            &[],
            at,
            &plan,
            &mut credit,
            &mut scratch,
            &mut chosen,
        );
        // The new ones are chosen on every sample, whatever the big one's
        // read left owing.
        assert!(chosen.ends_with(&[12, 11]), "{second} s: {chosen:?}");
        moved_reads += usize::from(chosen.first() == Some(&10));
    }
    // The big one is read only as often as its part of the bytes pays for:
    // one read in three, so a third of 1 GiB a sample, and 4 GiB takes
    // more than the ten samples to pay off.
    assert_eq!(moved_reads, 1);
}

#[test]
fn a_process_new_under_an_asked_pid_waits_its_turn() {
    let (dir, source) = scratch();
    readable(&dir, 10, 1_024);
    let mut reader = ProcessReader::new(&source);
    let start = Instant::now();
    reader.sample(start, &Reads::default()).expect("lists");
    // Chosen on that sample, then replaced by a new process under the pid
    // before the next reads it.
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            start_ticks: 2_000,
            ..FakeProcess::default()
        },
    );
    let reads = Reads {
        memory_of: &[10],
        ..Reads::default()
    };
    let at = start + Duration::from_secs(1);
    let processes = reader.sample(at, &reads).expect("lists");
    assert!(processes[0].is_new());
    assert!(processes[0].memory().is_none());
    // Asked for again on a later sample, it is read.
    let processes = reader.sample(at, &reads).expect("lists");
    assert!(processes[0].memory().is_some());
}
