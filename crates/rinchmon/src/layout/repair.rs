//! Tidy up, and making a valid layout of any places a file holds.

use super::place::clear_below;
use super::{Layout, Place, Rect};

impl Layout {
    /// The layout with every card moved up as far as it can go, from the
    /// top card down, so the holes above cards close. Nothing moves
    /// sideways, and cards keep their order down each column.
    #[must_use]
    pub fn tidied(&self) -> Self {
        let mut places = self.places.clone();
        let mut settled: Vec<Rect> = Vec::with_capacity(places.len());
        for index in self.reading_order() {
            let at = places[index].at;
            // The lowest card already settled in its columns is where it
            // stops; with none, the top of the grid. Settled cards are
            // all above it, so nothing below can stop it first.
            let top = settled
                .iter()
                .filter(|other| other.columns_overlap(at))
                .map(|other| other.bottom())
                .max()
                .unwrap_or(0);
            let up = at.with_row(top.min(at.row()));
            places[index].at = up;
            settled.push(up);
        }
        Self::from_places(places)
    }

    /// The layout of `places` as a file lists them, made valid: each made
    /// to fit the grid ([`Rect::fitting`]) and grown to at least its
    /// minimum size, then each, in the file's order, moved down just far
    /// enough to clear the ones before it. So a hand-edited file can't
    /// break the window, and a valid one is read as it is.
    #[must_use]
    pub fn repaired(places: impl IntoIterator<Item = Place>) -> Self {
        let mut settled: Vec<Place> = Vec::new();
        let mut rects: Vec<Rect> = Vec::new();
        for Place { card, at } in places {
            let minimum = card.minimum();
            let at = Rect::fitting(
                at.column(),
                at.row(),
                at.width().max(minimum.width),
                at.height().max(minimum.height),
            );
            let at = clear_below(at, &rects);
            rects.push(at);
            settled.push(Place::new(card, at));
        }
        Self::from_places(settled)
    }
}
