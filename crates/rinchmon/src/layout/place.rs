//! Moving a card: swap with a card of the same size, or push down what the
//! new place overlaps.

use super::{COLUMNS, Layout, Place, Rect};

/// A one-cell move, as the arrow keys make it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    /// One column left.
    Left,
    /// One column right.
    Right,
    /// One row up.
    Up,
    /// One row down.
    Down,
}

impl Layout {
    /// The layout with card `index` dropped with its top left at `column`,
    /// `row`, moved left as far as it must be to fit the columns; `None`
    /// when there is no card `index`.
    ///
    /// If the new place exactly covers one card of the same size, the two
    /// swap places. Otherwise each card the new place overlaps moves down
    /// just far enough to clear it, and so does anything that then
    /// overlaps, on down the grid. The cells the card leaves stay empty.
    #[must_use]
    pub fn moved(&self, index: usize, column: u32, row: u32) -> Option<Self> {
        let from = self.places.get(index)?.at;
        let to = from.at(column, row);
        if to == from {
            return Some(self.clone());
        }
        let mut places = self.with_place(index, to);
        if let Some(other) = swapped_with(&self.places, index, to) {
            places[other].at = from;
            return Some(Self::from_places(places));
        }
        push_down(&mut places, &[index]);
        Some(Self::from_places(places))
    }

    /// The layout with card `index` moved one cell as `step` says, pushing
    /// as a drop does; `None` when there is no card `index`. A card at the
    /// edge of the grid, moved towards it, stays.
    #[must_use]
    pub fn stepped(&self, index: usize, step: Step) -> Option<Self> {
        let at = self.places.get(index)?.at;
        let (column, row) = match step {
            Step::Left => (at.column().saturating_sub(1), at.row()),
            Step::Right => ((at.column() + 1).min(COLUMNS - at.width()), at.row()),
            Step::Up => (at.column(), at.row().saturating_sub(1)),
            Step::Down => (at.column(), at.row() + 1),
        };
        self.moved(index, column, row)
    }
}

/// The card that `to` swaps card `index` with: the card whose place is
/// exactly `to`, which is card `index`'s size. Cards never overlap, so it
/// is the only card `to` covers.
fn swapped_with(places: &[Place], index: usize, to: Rect) -> Option<usize> {
    (0..places.len()).find(|&other| other != index && places[other].at == to)
}

/// Moves cards down until none overlaps another, leaving the `fixed` cards
/// where they are.
///
/// The others are taken from the top down (then left to right), each moved
/// down just far enough to clear every card already settled, and settled
/// in turn: so a card moves only when something lands on it, by no more
/// than it must, and never sideways or up. A card above another never ends
/// below it in the same columns, so cards apart to begin with never come to
/// overlap.
///
/// Two cards outside `fixed` may also overlap to begin with: when a corner
/// resize widens a card of a shared-edge run that isn't held into a card
/// outside the run. Then whichever of the two is lower (the later in the
/// order above) is moved down to clear the other, and the result is still
/// a layout where no card overlaps another.
pub(super) fn push_down(places: &mut [Place], fixed: &[usize]) {
    let mut settled: Vec<Rect> = fixed.iter().map(|&index| places[index].at).collect();
    let mut rest: Vec<usize> = (0..places.len())
        .filter(|index| !fixed.contains(index))
        .collect();
    rest.sort_by_key(|&index| (places[index].at.row(), places[index].at.column()));
    for index in rest {
        let at = clear_below(places[index].at, &settled);
        places[index].at = at;
        settled.push(at);
    }
}

/// `at`, moved down until it overlaps none of `settled`: each time to the
/// bottom of the lowest card it overlaps.
pub(super) fn clear_below(mut at: Rect, settled: &[Rect]) -> Rect {
    while let Some(bottom) = settled
        .iter()
        .filter(|other| other.overlaps(at))
        .map(|other| other.bottom())
        .max()
    {
        at = at.with_row(bottom);
    }
    at
}
