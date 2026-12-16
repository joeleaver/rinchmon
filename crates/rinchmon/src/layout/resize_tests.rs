use super::StockCard::{Disks, Glance, Gpu, Load, Memory, Network, Pressure, Temperatures};
use super::test_support::{assert_valid, cells, index, others, place};
use super::{Edges, Handle, Layout, Side};

#[test]
fn dragging_the_edge_load_shares_widens_it_and_narrows_both_beside_it() {
    // The owner's second gesture.
    let before = Layout::standard();
    let after = before
        .resized(index(&before, Load), Handle::Right, 9, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Load), (0, 2, 9, 9));
    assert_eq!(cells(&after, Temperatures), (9, 2, 3, 4));
    assert_eq!(cells(&after, Pressure), (9, 6, 3, 5));
    // Memory's edge is on the same line but meets neither, so it stays.
    let moved = [Load, Temperatures, Pressure];
    assert_eq!(others(&after, &moved), others(&before, &moved));
}

#[test]
fn a_shared_edge_stops_where_a_card_on_either_side_reaches_its_minimum() {
    let before = Layout::standard();
    let load = index(&before, Load);
    let wide = before
        .resized(load, Handle::Right, 12, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&wide, Temperatures), (9, 2, 3, 4));
    let narrow = before
        .resized(load, Handle::Right, 0, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&narrow, Load), (0, 2, 6, 9));
    assert_eq!(cells(&narrow, Pressure), (6, 6, 6, 5));
}

#[test]
fn a_shared_edge_dragged_from_the_card_on_its_right_moves_the_same_run() {
    let before = Layout::standard();
    let after = before
        .resized(
            index(&before, Temperatures),
            Handle::Left,
            7,
            0,
            Edges::Shared,
        )
        .unwrap();
    assert_eq!(cells(&after, Load), (0, 2, 7, 9));
    assert_eq!(cells(&after, Temperatures), (7, 2, 5, 4));
    assert_eq!(cells(&after, Pressure), (7, 6, 5, 5));
}

#[test]
fn a_run_of_shared_edges_takes_every_edge_that_meets_it() {
    // Network, tall on the right, meets both Temperatures and Pressure on
    // its left: dragging Temperatures' edge takes Pressure's too.
    let before = Layout::repaired([
        place(Temperatures, 0, 0, 6, 3),
        place(Pressure, 0, 3, 6, 3),
        place(Network, 6, 0, 6, 6),
    ]);
    let after = before
        .resized(0, Handle::Right, 7, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Temperatures), (0, 0, 7, 3));
    assert_eq!(cells(&after, Pressure), (0, 3, 7, 3));
    assert_eq!(cells(&after, Network), (7, 0, 5, 6));
}

#[test]
fn alone_an_edge_grows_into_its_neighbours_and_pushes_them_down() {
    let before = Layout::standard();
    let after = before
        .resized(index(&before, Load), Handle::Right, 9, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&after, Load), (0, 2, 9, 9));
    assert_eq!(cells(&after, Temperatures), (8, 11, 4, 4));
    assert_eq!(cells(&after, Memory), (0, 11, 8, 9));
    assert_valid(&after);
}

#[test]
fn alone_an_edge_moving_away_leaves_its_neighbours_be() {
    let before = Layout::standard();
    let after = before
        .resized(index(&before, Load), Handle::Right, 7, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&after, Load), (0, 2, 7, 9));
    assert_eq!(others(&after, &[Load]), others(&before, &[Load]));
}

#[test]
fn a_taller_memory_pushes_down_what_is_below_it_and_nothing_else() {
    // The owner's third gesture. The GPU card is flush below Memory, and
    // a bottom edge is never shared, so it moves down rather than shrink.
    let before = Layout::standard();
    let after = before
        .resized(index(&before, Memory), Handle::Bottom, 0, 22, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Memory), (0, 11, 8, 11));
    assert_eq!(cells(&after, Gpu), (0, 22, 12, 4));
    assert_eq!(
        others(&after, &[Memory, Gpu]),
        others(&before, &[Memory, Gpu])
    );
}

#[test]
fn a_card_is_never_shorter_or_narrower_than_its_minimum() {
    let before = Layout::standard();
    let load = index(&before, Load);
    let short = before
        .resized(load, Handle::Bottom, 0, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&short, Load), (0, 2, 8, 6));
    let narrow = before
        .resized(load, Handle::Right, 1, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&narrow, Load), (0, 2, 6, 9));
    let from_left = before
        .resized(load, Handle::Left, 5, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&from_left, Load), (2, 2, 6, 9));
}

#[test]
fn a_card_never_grows_past_the_grid() {
    let before = Layout::repaired([place(Disks, 4, 0, 4, 6)]);
    let wide = before
        .resized(0, Handle::Right, 40, 0, Edges::Alone)
        .unwrap();
    assert_eq!(cells(&wide, Disks), (4, 0, 8, 6));
    let left = before.resized(0, Handle::Left, 0, 0, Edges::Alone).unwrap();
    assert_eq!(cells(&left, Disks), (0, 0, 8, 6));
}

#[test]
fn the_corner_resizes_both_ways_at_once() {
    let before = Layout::standard();
    let after = before
        .resized(index(&before, Disks), Handle::Corner, 12, 22, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Disks), (8, 14, 4, 8));
    assert_eq!(cells(&after, Gpu), (0, 22, 12, 4));
    assert_valid(&after);
}

#[test]
fn evening_a_shared_edge_puts_it_halfway() {
    let before = Layout::standard();
    let after = before.evened(index(&before, Load), Side::Right).unwrap();
    assert_eq!(cells(&after, Load), (0, 2, 6, 9));
    assert_eq!(cells(&after, Temperatures), (6, 2, 6, 4));
    assert_eq!(cells(&after, Pressure), (6, 6, 6, 5));
}

#[test]
fn evening_an_edge_nothing_shares_changes_nothing() {
    let before = Layout::standard();
    let glance = index(&before, Glance);
    assert_eq!(before.evened(glance, Side::Right).unwrap(), before);
    assert_eq!(before.evened(glance, Side::Left).unwrap(), before);
    assert_eq!(before.evened(before.places().len(), Side::Left), None);
}

#[test]
fn there_is_no_card_to_resize_past_the_last() {
    let layout = Layout::standard();
    let past = layout.places().len();
    assert_eq!(
        layout.resized(past, Handle::Right, 0, 0, Edges::Shared),
        None
    );
}

#[test]
fn a_shared_edge_holds_its_whole_run_and_moves_what_a_card_of_it_grows_into() {
    // Network grows left into Pressure, which is above Temperatures and
    // not part of the run: Pressure makes room, Network stays on the edge.
    let before = Layout::repaired([
        place(Temperatures, 2, 6, 6, 3),
        place(Network, 8, 4, 4, 5),
        place(Pressure, 4, 2, 3, 4),
    ]);
    let after = before
        .resized(0, Handle::Right, 6, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Temperatures), (2, 6, 4, 3));
    assert_eq!(cells(&after, Network), (6, 4, 6, 5));
    assert_eq!(cells(&after, Pressure), (4, 9, 3, 4));
    assert_valid(&after);
}

#[test]
fn a_run_reaches_through_a_card_that_spans_two_on_the_other_side() {
    // Disks, on the right, meets Temperatures; Network, also on the right,
    // spans Temperatures and Pressure. Dragging Disks' left edge takes
    // Temperatures, then Network through it, then Pressure through that.
    let before = Layout::repaired([
        place(Disks, 6, 0, 6, 3),
        place(Temperatures, 0, 0, 6, 4),
        place(Network, 6, 3, 6, 4),
        place(Pressure, 0, 4, 6, 4),
    ]);
    let after = before
        .resized(0, Handle::Left, 7, 0, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Disks), (7, 0, 5, 3));
    assert_eq!(cells(&after, Temperatures), (0, 0, 7, 4));
    assert_eq!(cells(&after, Network), (7, 3, 5, 4));
    assert_eq!(cells(&after, Pressure), (0, 4, 7, 4));
    assert_valid(&after);
}

#[test]
fn a_corner_grown_down_into_a_card_of_its_run_pushes_that_card_down() {
    // Pressure is below Temperatures in the run Network makes; the corner
    // makes Temperatures taller into it, and Pressure makes room.
    let before = Layout::repaired([
        place(Temperatures, 0, 0, 6, 3),
        place(Pressure, 0, 3, 6, 3),
        place(Network, 6, 0, 6, 6),
    ]);
    let after = before
        .resized(0, Handle::Corner, 7, 5, Edges::Shared)
        .unwrap();
    assert_eq!(cells(&after, Temperatures), (0, 0, 7, 5));
    assert_eq!(cells(&after, Pressure), (0, 5, 7, 3));
    assert_eq!(cells(&after, Network), (7, 0, 5, 6));
    assert_valid(&after);
}
