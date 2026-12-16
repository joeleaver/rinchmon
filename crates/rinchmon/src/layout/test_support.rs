//! What the layout's tests share.

use super::{CardRef, Layout, Place, Rect, StockCard};

/// The index of `card` in `layout`.
pub(super) fn index(layout: &Layout, card: StockCard) -> usize {
    layout
        .places()
        .iter()
        .position(|place| place.card == CardRef::Stock(card))
        .expect("the card is placed")
}

/// Where `card` is in `layout`, as `(column, row, width, height)`.
pub(super) fn cells(layout: &Layout, card: StockCard) -> (u32, u32, u32, u32) {
    let at = layout.places()[index(layout, card)].at;
    (at.column(), at.row(), at.width(), at.height())
}

/// The place of `card` at `(column, row, width, height)`, which fits.
pub(super) fn place(card: StockCard, column: u32, row: u32, width: u32, height: u32) -> Place {
    Place::new(
        CardRef::Stock(card),
        Rect::new(column, row, width, height).expect("a place that fits"),
    )
}

/// Fails unless every card fits the columns, is at least its minimum size
/// and overlaps no other.
pub(super) fn assert_valid(layout: &Layout) {
    let places = layout.places();
    for (index, place) in places.iter().enumerate() {
        let minimum = place.card.minimum();
        assert!(
            place.at.right() <= super::COLUMNS,
            "{place:?} past the grid"
        );
        assert!(place.at.width() >= minimum.width, "{place:?} too narrow");
        assert!(place.at.height() >= minimum.height, "{place:?} too short");
        for other in &places[index + 1..] {
            assert!(!place.at.overlaps(other.at), "{place:?} overlaps {other:?}");
        }
    }
}

/// The places in `layout` other than `cards`, to show they stayed.
pub(super) fn others(layout: &Layout, cards: &[StockCard]) -> Vec<Place> {
    layout
        .places()
        .iter()
        .filter(|place| cards.iter().all(|&card| place.card != CardRef::Stock(card)))
        .copied()
        .collect()
}
