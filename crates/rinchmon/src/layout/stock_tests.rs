use super::test_support::place;
use super::{COLUMNS, CardRef, Layout, StockCard};

#[test]
fn every_stock_card_is_found_by_its_id() {
    for card in StockCard::ALL {
        assert_eq!(StockCard::from_id(card.id()), Some(card));
    }
    assert_eq!(StockCard::from_id("sparkles"), None);
    assert_eq!(StockCard::from_id("Load"), None, "ids are lower case");
}

#[test]
fn the_default_layout_is_todays_screen_and_fills_the_grid() {
    let standard = Layout::standard();
    assert_eq!(standard.rows(|_| true), 24);
    // Every cell of the 12 × 24 grid is some card's, and only one card's.
    for row in 0..24 {
        for column in 0..COLUMNS {
            let holders = standard
                .places()
                .iter()
                .filter(|place| {
                    (place.at.column()..place.at.right()).contains(&column)
                        && (place.at.row()..place.at.bottom()).contains(&row)
                })
                .count();
            assert_eq!(holders, 1, "column {column}, row {row}");
        }
    }
}

#[test]
fn every_default_place_is_at_least_its_cards_minimum() {
    for card in StockCard::ALL {
        let (at, minimum) = (card.default_place(), card.minimum());
        assert!(
            at.width() >= minimum.width && at.height() >= minimum.height,
            "{card:?}"
        );
        assert!(minimum.width <= COLUMNS, "{card:?}");
    }
}

#[test]
fn with_no_gpu_to_draw_the_grid_is_twenty_rows() {
    let standard = Layout::standard();
    let drawn = standard.rows(|place| place.card != CardRef::Stock(StockCard::Gpu));
    assert_eq!(drawn, 20);
}

#[test]
fn the_default_layout_reads_top_to_bottom_then_left_to_right() {
    let standard = Layout::standard();
    let order: Vec<CardRef> = standard
        .reading_order()
        .into_iter()
        .map(|index| standard.places()[index].card)
        .collect();
    let expected = StockCard::ALL.map(CardRef::Stock);
    assert_eq!(order, expected);
}

#[test]
fn only_the_gpu_card_repeats_per_device() {
    let per_device: Vec<StockCard> = StockCard::ALL
        .into_iter()
        .filter(|card| card.per_device())
        .collect();
    assert_eq!(per_device, [StockCard::Gpu]);
}

#[test]
fn every_row_of_the_default_is_covered_with_or_without_the_gpu() {
    let standard = Layout::standard();
    assert_eq!(standard.covered_rows(|_| true), vec![true; 24]);
    let no_gpu = standard.covered_rows(|place| place.card != CardRef::Stock(StockCard::Gpu));
    assert_eq!(no_gpu, vec![true; 20]);
}

#[test]
fn rows_only_an_undrawn_card_holds_are_not_covered_wherever_they_are() {
    // The GPU above Load, and a band between Load and Network that no
    // card holds at all.
    let layout = Layout::repaired([
        place(StockCard::Gpu, 0, 0, 12, 4),
        place(StockCard::Load, 0, 4, 12, 9),
        place(StockCard::Network, 0, 15, 4, 3),
    ]);
    let drawn = layout.covered_rows(|place| place.card != CardRef::Stock(StockCard::Gpu));
    let expected: Vec<bool> = (0..18)
        .map(|row| (4..13).contains(&row) || row >= 15)
        .collect();
    assert_eq!(drawn, expected);
    assert_eq!(layout.covered_rows(|_| false), Vec::<bool>::new());
}
