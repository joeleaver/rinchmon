use super::StockCard::{Disks, Glance, Gpu, Load, Memory, Network, Pressure, Temperatures};
use super::test_support::{assert_valid, cells, index, others, place};
use super::{Edges, Handle, Layout, MAX_ROW, Step};

#[test]
fn a_card_dropped_exactly_on_one_of_its_size_swaps_with_it() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Memory), 0, 2).unwrap();
    assert_eq!(cells(&after, Memory), (0, 2, 8, 9));
    assert_eq!(cells(&after, Load), (0, 11, 8, 9));
    assert_eq!(
        others(&after, &[Load, Memory]),
        others(&before, &[Load, Memory])
    );
}

#[test]
fn disks_dropped_on_network_push_it_down_by_their_height() {
    // The owner's first gesture: Network is pushed down by just Disks'
    // height, into the cells Disks left.
    let before = Layout::standard();
    let after = before.moved(index(&before, Disks), 8, 11).unwrap();
    assert_eq!(cells(&after, Disks), (8, 11, 4, 6));
    assert_eq!(cells(&after, Network), (8, 17, 4, 3));
    assert_eq!(
        others(&after, &[Disks, Network]),
        others(&before, &[Disks, Network])
    );
    assert_valid(&after);
}

#[test]
fn an_overlapped_card_moves_down_just_clear_and_the_cards_below_follow() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Load), 0, 5).unwrap();
    assert_eq!(cells(&after, Load), (0, 5, 8, 9));
    assert_eq!(cells(&after, Memory), (0, 14, 8, 9));
    assert_eq!(cells(&after, Gpu), (0, 23, 12, 4));
    // Nothing beside them moved, and Load's old rows stay empty.
    let beside = [Glance, Temperatures, Pressure, Network, Disks];
    for card in beside {
        assert_eq!(cells(&after, card), cells(&before, card));
    }
    assert_valid(&after);
}

#[test]
fn a_card_overlapped_from_below_moves_below_the_dropped_card() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Pressure), 8, 2).unwrap();
    assert_eq!(cells(&after, Pressure), (8, 2, 4, 5));
    assert_eq!(cells(&after, Temperatures), (8, 7, 4, 4));
    // Temperatures now ends where Pressure did, so Network stays.
    assert_eq!(cells(&after, Network), (8, 11, 4, 3));
    assert_valid(&after);
}

#[test]
fn a_hole_left_behind_stays_empty() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Disks), 8, 30).unwrap();
    assert_eq!(cells(&after, Disks), (8, 30, 4, 6));
    assert_eq!(others(&after, &[Disks]), others(&before, &[Disks]));
}

#[test]
fn a_drop_past_the_right_edge_lands_at_the_last_column_that_fits() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Temperatures), 11, 2).unwrap();
    assert_eq!(after, before);
}

#[test]
fn a_drop_where_the_card_already_is_changes_nothing() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Load), 0, 2).unwrap();
    assert_eq!(after, before);
}

#[test]
fn there_is_no_card_past_the_last() {
    let layout = Layout::standard();
    let past = layout.places().len();
    assert_eq!(layout.moved(past, 0, 0), None);
    assert_eq!(layout.stepped(past, Step::Up), None);
}

#[test]
fn a_step_up_pushes_the_card_above_below_it() {
    let before = Layout::standard();
    let after = before.stepped(index(&before, Pressure), Step::Up).unwrap();
    assert_eq!(cells(&after, Pressure), (8, 5, 4, 5));
    assert_eq!(cells(&after, Temperatures), (8, 10, 4, 4));
    assert_valid(&after);
}

#[test]
fn a_step_towards_the_edge_of_the_grid_from_it_stays() {
    let before = Layout::standard();
    for (card, step) in [
        (Glance, Step::Up),
        (Load, Step::Left),
        (Temperatures, Step::Right),
    ] {
        let after = before.stepped(index(&before, card), step).unwrap();
        assert_eq!(after, before, "{card:?} {step:?}");
    }
}

#[test]
fn a_step_sideways_moves_one_column() {
    let before = Layout::repaired([place(Disks, 4, 0, 4, 6)]);
    let left = before.stepped(0, Step::Left).unwrap();
    let right = before.stepped(0, Step::Right).unwrap();
    let down = before.stepped(0, Step::Down).unwrap();
    assert_eq!(cells(&left, Disks), (3, 0, 4, 6));
    assert_eq!(cells(&right, Disks), (5, 0, 4, 6));
    assert_eq!(cells(&down, Disks), (4, 1, 4, 6));
}

/// A small, fixed pseudo-random sequence, so the walk is the same on every
/// run.
struct Walk(u64);

impl Walk {
    fn next(&mut self, below: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(below)).unwrap()
    }
}

#[test]
fn no_sequence_of_moves_and_resizes_makes_cards_overlap() {
    let mut walk = Walk(7);
    let mut layout = Layout::standard();
    let cards = u32::try_from(layout.places().len()).unwrap();
    for _ in 0..2_000 {
        let card = walk.next(cards) as usize;
        layout = match walk.next(6) {
            0 => layout.moved(card, walk.next(14), walk.next(30)),
            1 => layout.stepped(
                card,
                [Step::Left, Step::Right, Step::Up, Step::Down][walk.next(4) as usize],
            ),
            2 => Some(layout.tidied()),
            _ => {
                let handle = [Handle::Left, Handle::Right, Handle::Bottom, Handle::Corner];
                let edges = [Edges::Shared, Edges::Alone][walk.next(2) as usize];
                let handle = handle[walk.next(4) as usize];
                layout.resized(card, handle, walk.next(13), walk.next(40), edges)
            }
        }
        .unwrap();
        assert_valid(&layout);
    }
}

#[test]
fn a_card_moved_or_stepped_far_down_stops_at_the_last_row() {
    let before = Layout::standard();
    let disks = index(&before, Disks);
    let after = before.moved(disks, 8, u32::MAX).unwrap();
    assert_eq!(after.places()[disks].at.row(), MAX_ROW);
    let stepped = after.stepped(disks, Step::Down).unwrap();
    assert_eq!(stepped.places()[disks].at.row(), MAX_ROW);
    assert_valid(&stepped);
}

#[test]
fn a_card_dropped_on_one_at_the_last_row_pushes_it_past_without_overflow() {
    let before = Layout::standard();
    let disks = index(&before, Disks);
    let network = index(&before, Network);
    let low = before.moved(disks, 8, MAX_ROW).unwrap();
    let after = low.moved(network, 8, MAX_ROW).unwrap();
    let at = after.places()[disks].at;
    assert_eq!(at.row(), MAX_ROW + 3);
    assert_eq!(at.bottom(), MAX_ROW + 9);
    assert_valid(&after);
}
