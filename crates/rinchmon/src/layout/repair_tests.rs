use super::StockCard::{Disks, Glance, Load, Memory, Network, Pressure, Temperatures};
use super::test_support::{assert_valid, cells, index, place};
use super::{CardRef, Layout, MAX_HEIGHT, MAX_ROW, Place, Rect};

#[test]
fn a_valid_layout_is_read_as_it_is() {
    let standard = Layout::standard();
    assert_eq!(
        Layout::repaired(standard.places().iter().copied()),
        standard
    );
}

#[test]
fn of_two_places_that_overlap_the_later_moves_down() {
    let layout = Layout::repaired([place(Disks, 0, 0, 4, 6), place(Network, 2, 3, 4, 3)]);
    assert_eq!(cells(&layout, Disks), (0, 0, 4, 6));
    assert_eq!(cells(&layout, Network), (2, 6, 4, 3));
}

#[test]
fn a_place_too_small_for_its_card_grows_and_then_clears_the_others() {
    let layout = Layout::repaired([place(Disks, 0, 0, 4, 3), place(Load, 0, 4, 2, 2)]);
    assert_eq!(cells(&layout, Disks), (0, 0, 4, 3));
    assert_eq!(cells(&layout, Load), (0, 4, 6, 6));
    let layout = Layout::repaired([place(Load, 8, 0, 4, 6)]);
    assert_eq!(
        cells(&layout, Load),
        (6, 0, 6, 6),
        "grown, then moved left to fit"
    );
    assert_valid(&layout);
}

#[test]
fn any_numbers_at_all_make_a_place_on_the_grid() {
    assert_eq!(Rect::fitting(0, 0, 0, 0), Rect::new(0, 0, 12, 1).unwrap());
    assert_eq!(Rect::fitting(40, 3, 5, 2), Rect::new(7, 3, 5, 2).unwrap());
    assert_eq!(Rect::fitting(3, 9, 99, 2), Rect::new(0, 9, 12, 2).unwrap());
    assert_eq!(
        Rect::fitting(0, u32::MAX, 1, u32::MAX),
        Rect::new(0, MAX_ROW, 1, MAX_HEIGHT).unwrap()
    );
    assert_eq!(Rect::new(0, 0, 0, 1), None);
    assert_eq!(Rect::new(11, 0, 2, 1), None);
    assert_eq!(Rect::new(u32::MAX, 0, 2, 1), None);
}

#[test]
fn tidy_up_moves_every_card_up_into_the_holes_above_it() {
    // The owner's fourth gesture: with Pressure taken away, Network and
    // Disks close up under Temperatures, and nothing else moves.
    let standard = Layout::standard();
    let without = Layout::repaired(
        standard
            .places()
            .iter()
            .copied()
            .filter(|place| place.card != CardRef::Stock(Pressure)),
    );
    let tidied = without.tidied();
    assert_eq!(cells(&tidied, Network), (8, 6, 4, 3));
    assert_eq!(cells(&tidied, Disks), (8, 9, 4, 6));
    for card in [Glance, Load, Temperatures, Memory] {
        assert_eq!(cells(&tidied, card), cells(&standard, card));
    }
}

#[test]
fn tidy_up_keeps_the_order_down_each_column() {
    let layout = Layout::repaired([
        place(Disks, 0, 10, 4, 6),
        place(Network, 2, 20, 4, 3),
        place(Pressure, 8, 4, 4, 5),
    ]);
    let tidied = layout.tidied();
    assert_eq!(cells(&tidied, Disks), (0, 0, 4, 6));
    assert_eq!(cells(&tidied, Network), (2, 6, 4, 3));
    assert_eq!(cells(&tidied, Pressure), (8, 0, 4, 5));
    assert_eq!(tidied.tidied(), tidied);
}

#[test]
fn a_tight_layout_is_already_tidy() {
    let standard = Layout::standard();
    assert_eq!(standard.tidied(), standard);
}

#[test]
fn what_a_change_moved_is_named_by_index() {
    let before = Layout::standard();
    let after = before.moved(index(&before, Disks), 8, 11).unwrap();
    let changed: Vec<usize> = after.changed_since(&before).collect();
    assert_eq!(changed, [index(&before, Network), index(&before, Disks)]);
    assert_eq!(before.changed_since(&before).count(), 0);
}

#[test]
fn an_empty_layout_has_no_rows() {
    let empty = Layout::repaired(std::iter::empty::<Place>());
    assert_eq!(empty.rows(|_| true), 0);
    assert_eq!(empty.reading_order(), Vec::<usize>::new());
}
