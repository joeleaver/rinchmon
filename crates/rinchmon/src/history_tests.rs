use super::History;

fn collect(history: &History<u32>) -> Vec<u32> {
    history.iter().collect()
}

#[test]
fn an_empty_history_has_nothing() {
    let history = History::<u32>::new(3);
    assert!(history.is_empty());
    assert_eq!(history.len(), 0);
    assert_eq!(history.capacity(), 3);
    assert_eq!(history.latest(), None);
    assert_eq!(history.get(0), None);
    assert_eq!(collect(&history), Vec::<u32>::new());
}

#[test]
fn it_keeps_samples_oldest_first_until_full() {
    let mut history = History::new(3);
    history.push(1);
    history.push(2);
    assert_eq!(collect(&history), [1, 2]);
    assert_eq!(history.latest(), Some(2));
    assert_eq!(history.get(0), Some(1));
    assert_eq!(history.get(2), None);
    history.push(3);
    assert_eq!(collect(&history), [1, 2, 3]);
    assert_eq!(history.len(), 3);
}

#[test]
fn a_full_history_wraps_and_drops_the_oldest() {
    let mut history = History::new(3);
    for sample in 1..=7 {
        history.push(sample);
    }
    assert_eq!(collect(&history), [5, 6, 7]);
    assert_eq!(history.len(), 3);
    assert_eq!(history.latest(), Some(7));
    assert_eq!(history.get(0), Some(5));
    assert_eq!(history.get(2), Some(7));
    assert_eq!(history.get(3), None);
    assert_eq!(history.iter().rev().collect::<Vec<_>>(), [7, 6, 5]);
}

#[test]
fn iterating_from_both_ends_meets_in_the_middle() {
    let mut history = History::new(4);
    for sample in 1..=6 {
        history.push(sample);
    }
    let mut iter = history.iter();
    assert_eq!(iter.len(), 4);
    assert_eq!(iter.next(), Some(3));
    assert_eq!(iter.next_back(), Some(6));
    assert_eq!(iter.len(), 2);
    assert_eq!(iter.next(), Some(4));
    assert_eq!(iter.next_back(), Some(5));
    assert_eq!(iter.next(), None);
    assert_eq!(iter.next_back(), None);
}

#[test]
fn it_never_grows() {
    let mut history = History::new(5);
    let storage = history.slots.as_ptr();
    for sample in 0..1000 {
        history.push(sample);
    }
    assert_eq!(history.capacity(), 5);
    assert_eq!(history.slots.len(), 5);
    assert!(std::ptr::eq(storage, history.slots.as_ptr()));
    assert_eq!(collect(&history), [995, 996, 997, 998, 999]);
}

#[test]
fn a_zero_capacity_keeps_the_latest_sample() {
    let mut history = History::new(0);
    assert_eq!(history.capacity(), 1);
    history.push(1);
    history.push(2);
    assert_eq!(collect(&history), [2]);
}

/// `history` with `samples` pushed.
fn pushed(capacity: usize, samples: std::ops::Range<u32>) -> History<u32> {
    let mut history = History::new(capacity);
    for sample in samples {
        history.push(sample);
    }
    history
}

#[test]
fn a_copy_catches_up_by_the_new_samples_alone() {
    let mut source = pushed(8, 0..5);
    let mut copy = source.clone();
    // A slot of the copy's that holds an old sample: catching up copies
    // only what is new, so it is left as it is.
    copy.slots[0] = 99;
    for sample in 5..8 {
        source.push(sample);
    }
    assert!(copy.follows(&source));
    copy.catch_up(&source);
    assert_eq!(collect(&copy), [99, 1, 2, 3, 4, 5, 6, 7]);
    copy.slots[0] = 0;
    assert_eq!(copy, source);
}

#[test]
fn a_copy_catches_up_across_the_ring_wrapping() {
    let mut source = pushed(4, 0..3);
    let mut copy = source.clone();
    for step in 0..50 {
        // A few samples each time, the ring wrapping again and again.
        for sample in 0..step % 4 {
            source.push(step * 10 + sample);
        }
        copy.catch_up(&source);
        assert_eq!(copy, source, "after {step}");
        assert_eq!(collect(&copy), collect(&source));
    }
}

#[test]
fn a_copy_left_behind_further_than_the_ring_is_copied_whole() {
    let mut source = pushed(4, 0..2);
    let mut copy = source.clone();
    for sample in 2..9 {
        source.push(sample);
    }
    assert!(!copy.follows(&source), "the samples it lacks are dropped");
    copy.catch_up(&source);
    assert_eq!(copy, source);
    assert_eq!(collect(&copy), [5, 6, 7, 8]);
}

#[test]
fn a_history_of_another_run_is_copied_whole() {
    // As many pushed as the copy has, but other samples.
    let source = pushed(4, 10..13);
    let mut other = pushed(4, 0..3);
    assert!(!other.follows(&source));
    other.catch_up(&source);
    assert_eq!(collect(&other), [10, 11, 12]);

    // A source cleared and refilled past where the copy was is a new run.
    let mut source = pushed(4, 0..2);
    let mut copy = source.clone();
    source.clear();
    for sample in 20..23 {
        source.push(sample);
    }
    assert!(!copy.follows(&source));
    copy.catch_up(&source);
    assert_eq!(collect(&copy), [20, 21, 22]);
    // From then on it follows the new run.
    source.push(23);
    assert!(copy.follows(&source));
    copy.catch_up(&source);
    assert_eq!(collect(&copy), [20, 21, 22, 23]);
}

#[test]
fn a_history_of_another_capacity_is_copied_whole() {
    let source = pushed(6, 0..6);
    let mut copy = pushed(3, 0..1);
    copy.catch_up(&source);
    assert_eq!(copy.capacity(), 6);
    assert_eq!(collect(&copy), collect(&source));
}

#[test]
fn equal_histories_of_different_runs_are_equal() {
    assert_eq!(pushed(3, 0..2), pushed(3, 0..2));
}
