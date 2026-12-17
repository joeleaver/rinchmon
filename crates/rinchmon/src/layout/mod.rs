//! The main view's layout: a free grid of cards, 12 columns wide.
//!
//! Each card has a place on the grid, a [`Rect`] in whole cells. Cards
//! never overlap, and cells may be left empty. The grid is as many rows
//! tall as its lowest drawn card reaches, and the rows share the window's
//! height.
//!
//! Every way of changing a layout is a pure function from one layout to
//! the next. Moving and resizing move only the cards they land on, and
//! what those land on in turn:
//!
//! - [`Layout::moved`] drops a card at a new place. Exactly covering a
//!   card of the same size swaps the two; otherwise every card the new
//!   place overlaps moves down just far enough to clear it, and anything
//!   that then overlaps moves down in turn. Nothing moves sideways or up.
//! - [`Layout::resized`] drags one of a card's handles. Growing into a
//!   card pushes it down, by the same rule, and a left or right edge that
//!   other cards share moves with them unless the card is resized alone.
//! - [`Layout::evened`] puts a shared edge halfway.
//! - [`Layout::tidied`] moves every card up as far as it can go: there is
//!   no gravity otherwise, and a hole stays until this closes it.
//! - [`Layout::repaired`] makes a valid layout of any list of places, as
//!   a hand-edited file may hold.
//!
//! A gesture's preview is the function applied to the layout as it was
//! when the gesture began, so a drag that wanders and comes back leaves
//! everything where it was.

pub mod file;
mod file_cards;
#[cfg(test)]
mod file_cards_tests;
mod file_document;
#[cfg(test)]
mod file_edit_tests;
#[cfg(test)]
mod file_save_tests;
#[cfg(test)]
mod file_tests;
mod place;
#[cfg(test)]
mod place_tests;
mod rect;
mod repair;
#[cfg(test)]
mod repair_tests;
mod resize;
#[cfg(test)]
mod resize_tests;
mod shown;
mod stock;
#[cfg(test)]
mod stock_tests;
#[cfg(test)]
mod test_support;

pub use file::{LayoutFile, Read, ReadError, Saved};
pub use file_cards::AddError;
pub use place::Step;
pub use rect::{COLUMNS, MAX_HEIGHT, MAX_ROW, Rect, Size};
pub use resize::{Edges, Handle, Side};
pub use stock::StockCard;

/// What a place holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardRef {
    /// A card rinchmon ships.
    Stock(StockCard),
    /// One of the layout file's own cards, a `[[card]]` table
    /// ([`LayoutFile::card`]).
    Custom(Custom),
    /// A card the layout file names that this build cannot show: a kind
    /// of place or a stock card id from a later rinchmon. It keeps its
    /// place, and the file keeps everything it said about it
    /// ([`LayoutFile::unknown`]).
    Unknown(Unknown),
}

/// A card this build cannot show, by its number in the file it was read
/// from: see [`CardRef::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Unknown(u32);

/// One of a layout file's own cards: its place among the file's cards,
/// and the smallest it may be made ([`CardDef::minimum`]).
///
/// [`CardDef::minimum`]: crate::card::CardDef::minimum
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Custom {
    index: usize,
    minimum: Size,
}

impl Custom {
    /// Its place among the file's cards.
    #[must_use]
    pub const fn index(self) -> usize {
        self.index
    }

    /// The `index`th of a file's cards, which may be made no smaller than
    /// `minimum`.
    pub(super) const fn new(index: usize, minimum: Size) -> Self {
        Self { index, minimum }
    }
}

impl CardRef {
    /// The smallest it may be made, from what it holds.
    #[must_use]
    pub const fn minimum(self) -> Size {
        match self {
            Self::Stock(card) => card.minimum(),
            Self::Custom(card) => card.minimum,
            // Nothing is known of what it holds, so the place it was given
            // is kept as it is.
            Self::Unknown(_) => Size::new(1, 1),
        }
    }
}

/// A card and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Place {
    /// The card.
    pub card: CardRef,
    /// Its cells.
    pub at: Rect,
}

impl Place {
    /// `card` at `at`.
    #[must_use]
    pub const fn new(card: CardRef, at: Rect) -> Self {
        Self { card, at }
    }
}

/// The cards on the grid, none overlapping another, each at least its
/// minimum size where the grid's width allows.
///
/// A card is named by its index in [`Layout::places`], which no change
/// here reorders.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Layout {
    places: Vec<Place>,
}

impl Layout {
    /// The layout of `places`, which already hold to the layout's rules.
    fn from_places(places: Vec<Place>) -> Self {
        Self { places }
    }

    /// The cards and their places.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// How many rows the grid has: as far down as the lowest card that
    /// `drawn` says is drawn reaches. A per-device card with no device to
    /// show is not drawn, and the rows below every drawn card fall away.
    #[must_use]
    pub fn rows(&self, drawn: impl Fn(&Place) -> bool) -> u32 {
        self.places
            .iter()
            .filter(|place| drawn(place))
            .map(|place| place.at.bottom())
            .max()
            .unwrap_or(0)
    }

    /// Which of the grid's [`Layout::rows`] some card that `drawn` says is
    /// drawn covers, top to bottom. A row no drawn card covers is one an
    /// undrawn card held alone, wherever it is on the grid.
    #[must_use]
    pub fn covered_rows(&self, drawn: impl Fn(&Place) -> bool) -> Vec<bool> {
        let mut covered = vec![false; self.rows(&drawn) as usize];
        for place in self.places.iter().filter(|place| drawn(place)) {
            for row in place.at.row()..place.at.bottom() {
                covered[row as usize] = true;
            }
        }
        covered
    }

    /// The cards' indices in reading order: top to bottom, then left to
    /// right, by each card's top left cell.
    #[must_use]
    pub fn reading_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.places.len()).collect();
        order.sort_by_key(|&index| {
            let at = self.places[index].at;
            (at.row(), at.column())
        });
        order
    }

    /// The indices of the cards whose place differs in `before`, a layout
    /// of the same cards in the same order: what a change moved or
    /// resized, to slide into place and to announce. Cards are compared by
    /// index, so a card only the longer of the two has is never in it.
    pub fn changed_since<'a>(&'a self, before: &'a Self) -> impl Iterator<Item = usize> + 'a {
        self.places
            .iter()
            .zip(&before.places)
            .enumerate()
            .filter(|(_, (now, was))| now.at != was.at)
            .map(|(index, _)| index)
    }

    /// The same layout with card `index` at `at`, before anything else
    /// makes room for it.
    fn with_place(&self, index: usize, at: Rect) -> Vec<Place> {
        let mut places = self.places.clone();
        places[index].at = at;
        places
    }
}
