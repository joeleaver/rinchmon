use std::time::Duration;

use super::*;

const SECOND: u64 = 1_000_000_000;

/// Run delays of the threads `(tid, delay_ns)`, sorted.
fn delays(threads: &[(u32, u64)]) -> RunDelays {
    let mut delays = RunDelays::default();
    for &(tid, delay_ns) in threads {
        delays.push(tid, delay_ns);
    }
    delays.sort();
    delays
}

#[test]
fn waits_within_the_bound_are_taken_as_the_kernel_gives_them() {
    let earlier = delays(&[(10, SECOND), (11, 0)]);
    let now = delays(&[(10, SECOND + SECOND / 4), (11, SECOND / 2)]);
    let waited = now.waited_since(&earlier, Duration::from_secs(1));
    assert_eq!(
        waited,
        Waited {
            ns: 3 * SECOND / 4,
            bounded: false
        }
    );
}

#[test]
fn a_sleeper_reporting_its_whole_sleep_is_cut_to_the_interval() {
    // The kernel's over-count: a thread asleep since boot, migrated while
    // its dequeue was delayed, wakes and reports its sleep as run delay.
    // 143,166 s is what one frame of the Load graph showed on a 32-thread
    // machine, about its uptime then. In a one-second interval among 32
    // threads, the process cannot have waited more than 32 s.
    let mut earlier = Vec::new();
    let mut now = Vec::new();
    for tid in 100..132 {
        earlier.push((tid, 5 * SECOND));
        now.push((tid, 5 * SECOND + SECOND / 10));
    }
    now[7].1 = 5 * SECOND + 143_166 * SECOND;
    let waited = delays(&now).waited_since(&delays(&earlier), Duration::from_secs(1));
    assert!(waited.bounded);
    assert_eq!(waited.ns, 31 * SECOND / 10 + SECOND);
}

#[test]
fn every_thread_waiting_the_whole_interval_is_not_cut() {
    // 200 threads on a CPU each wait almost all of the second: a real
    // queue, just under the bound, taken as it is.
    let earlier: Vec<_> = (1..=200).map(|tid| (tid, 0)).collect();
    let now: Vec<_> = (1..=200).map(|tid| (tid, 99 * SECOND / 100)).collect();
    let waited = delays(&now).waited_since(&delays(&earlier), Duration::from_secs(1));
    assert_eq!(
        waited,
        Waited {
            ns: 198 * SECOND,
            bounded: false
        }
    );
}

#[test]
fn a_thread_started_since_counts_its_whole_run_delay() {
    let earlier = delays(&[(10, SECOND)]);
    let now = delays(&[(10, SECOND), (12, SECOND / 5)]);
    let waited = now.waited_since(&earlier, Duration::from_secs(1));
    assert_eq!(waited.ns, SECOND / 5);
}

#[test]
fn a_reused_tid_counts_as_a_new_thread() {
    // Thread 10 ended and a new thread got its id: its run delay is lower
    // than the old one's, and all of it is new.
    let earlier = delays(&[(10, 50 * SECOND)]);
    let now = delays(&[(10, SECOND / 3)]);
    let waited = now.waited_since(&earlier, Duration::from_secs(1));
    assert_eq!(waited.ns, SECOND / 3);
}

#[test]
fn an_ended_thread_takes_its_wait_with_it() {
    let earlier = delays(&[(10, SECOND), (11, SECOND), (12, SECOND)]);
    let now = delays(&[(12, SECOND + SECOND / 2)]);
    let waited = now.waited_since(&earlier, Duration::from_secs(1));
    assert_eq!(waited.ns, SECOND / 2);
}

#[test]
fn an_over_count_under_the_bound_still_passes() {
    // What the check cannot see: in a 32-thread process whose other
    // threads waited nothing, one sleeper reporting 20 s stays under the
    // bound of 32 s, and is taken as it is.
    let earlier: Vec<_> = (1..=32).map(|tid| (tid, 0)).collect();
    let mut now = earlier.clone();
    now[0].1 = 20 * SECOND;
    let waited = delays(&now).waited_since(&delays(&earlier), Duration::from_secs(1));
    assert_eq!(
        waited,
        Waited {
            ns: 20 * SECOND,
            bounded: false
        }
    );
}

#[test]
fn threads_listed_out_of_order_are_sorted() {
    let mut unsorted = RunDelays::default();
    unsorted.push(12, 0);
    unsorted.push(3, 0);
    unsorted.push(7, 0);
    unsorted.sort();
    let tids: Vec<_> = unsorted.threads().iter().map(|t| t.tid).collect();
    assert_eq!(tids, [3, 7, 12]);
}

#[test]
fn no_interval_bounds_every_wait_to_nothing() {
    let earlier = delays(&[(1, 0)]);
    let now = delays(&[(1, SECOND)]);
    assert_eq!(
        now.waited_since(&earlier, Duration::ZERO),
        Waited {
            ns: 0,
            bounded: true
        }
    );
}

#[test]
fn copying_reuses_the_buffer() {
    let source = delays(&[(1, 1), (2, 2), (3, 3)]);
    let mut kept = delays(&[(9, 9), (8, 8), (7, 7), (6, 6)]);
    let capacity = kept.threads.capacity();
    kept.copy_from(&source);
    assert_eq!(kept, source);
    assert_eq!(kept.threads.capacity(), capacity);
    kept.release();
    assert_eq!(kept.threads.capacity(), 0);
}
