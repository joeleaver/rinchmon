//! Growing a list that holds something for each process.
//!
//! A `Vec` grown a push at a time doubles, so a list of 2,100 large items
//! ends up with room for 4,096, and the half it never uses is still memory
//! the monitor holds. Lists kept for every process (their histories, the
//! trees' rows) grow through [`make_room`] instead: to what is wanted and
//! an eighth more, so a busy machine's count can wander up a little
//! without the list growing on every sample, and never by much more.

/// The least a list is grown to, so a short one is not grown a push at a
/// time.
const LEAST: usize = 8;

/// Makes room in `list` for at least `wanted` items: when it has less, it
/// is grown to `wanted` and an eighth more, and to at least 8 items so a
/// short one is not grown a push at a time. A list with room enough is
/// left as it is, and allocates nothing.
pub fn make_room<T>(list: &mut Vec<T>, wanted: usize) {
    if list.capacity() < wanted {
        let target = wanted.saturating_add(wanted / 8).max(LEAST);
        list.reserve_exact(target - list.len());
    }
}

#[cfg(test)]
mod tests {
    use super::{LEAST, make_room};

    #[test]
    fn a_list_grows_to_what_is_wanted_and_an_eighth() {
        let mut list: Vec<u64> = Vec::new();
        make_room(&mut list, 2_100);
        assert!(
            (2_362..=2_400).contains(&list.capacity()),
            "{}",
            list.capacity()
        );
    }

    #[test]
    fn a_list_with_room_is_left_alone() {
        let mut list: Vec<u64> = Vec::with_capacity(100);
        list.extend(0..50);
        make_room(&mut list, 80);
        assert_eq!(list.capacity(), 100);
        assert_eq!(list.len(), 50);
    }

    #[test]
    fn a_list_grown_a_push_at_a_time_stays_within_an_eighth() {
        let mut list: Vec<u64> = Vec::new();
        for item in 0..10_000 {
            let wanted = list.len() + 1;
            make_room(&mut list, wanted);
            list.push(item);
            assert!(list.capacity() <= (list.len() + list.len() / 8 + 1).max(LEAST));
        }
    }
}
