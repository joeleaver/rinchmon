//! Resizing a card by its handles, and the edges cards share.
//!
//! A left or right edge is *shared* when cards on the other side of its
//! grid line meet it: Load's right edge and the left edges of Temperatures
//! and Pressure. Dragging it moves the whole run of edges on that line
//! that meet one another, so one side grows as the other shrinks. A card
//! whose edge is on the same line but meets none of them (Memory, below
//! Load) is not part of it. Top and bottom edges are never shared: making
//! a card taller pushes down what is below, which is how the rows that
//! fill the window grow.

use super::place::push_down;
use super::{COLUMNS, Layout, MAX_HEIGHT, Place};

/// The handle a resize drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// The left edge.
    Left,
    /// The right edge.
    Right,
    /// The bottom edge.
    Bottom,
    /// The bottom-right corner: the right and bottom edges together.
    Corner,
}

/// Whether a resized edge takes the edges it shares with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edges {
    /// The run of edges it shares moves with it: the mouse's default, and
    /// Alt+Shift with the arrow keys.
    Shared,
    /// Only the card being resized changes: Alt with the mouse, and Shift
    /// with the arrow keys.
    Alone,
}

/// A card's left or right edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Its left edge.
    Left,
    /// Its right edge.
    Right,
}

impl Layout {
    /// The layout with card `index` resized by dragging `handle` to the
    /// grid lines `column` (for a left or right edge) and `row` (for the
    /// bottom edge); `None` when there is no card `index`.
    ///
    /// The size snaps to whole cells, is never less than the card's
    /// minimum and never reaches past the grid. A card it grows into moves
    /// down, as for a move ([`Layout::moved`]). With [`Edges::Shared`], a
    /// left or right edge moves the edges it shares with it, each card
    /// kept at least its minimum width.
    #[must_use]
    pub fn resized(
        &self,
        index: usize,
        handle: Handle,
        column: u32,
        row: u32,
        edges: Edges,
    ) -> Option<Self> {
        let at = self.places.get(index)?.at;
        let mut places = self.places.clone();
        match handle {
            Handle::Left => move_edge(&mut places, index, at.column(), column, edges),
            Handle::Right | Handle::Corner => {
                move_edge(&mut places, index, at.right(), column, edges);
            }
            Handle::Bottom => {}
        }
        if matches!(handle, Handle::Bottom | Handle::Corner) {
            let shortest = at.row() + places[index].card.minimum().height.clamp(1, MAX_HEIGHT);
            let bottom = row.clamp(shortest, at.row() + MAX_HEIGHT);
            places[index].at = places[index].at.with_bottom(bottom);
        }
        push_down(&mut places, &[index]);
        Some(Self::from_places(places))
    }

    /// The layout with card `index`'s edge on `side`, if it is shared, put
    /// halfway across the room the run of edges has (the double-click on a
    /// shared edge); `None` when there is no card `index`. An edge that is
    /// not shared stays.
    #[must_use]
    pub fn evened(&self, index: usize, side: Side) -> Option<Self> {
        let at = self.places.get(index)?.at;
        let line = match side {
            Side::Left => at.column(),
            Side::Right => at.right(),
        };
        let run = Run::of(&self.places, index, line);
        if run.left.is_empty() || run.right.is_empty() {
            return Some(self.clone());
        }
        let from = run.left.iter().map(|&i| self.places[i].at.column()).max();
        let to = run.right.iter().map(|&i| self.places[i].at.right()).min();
        let halfway = from.unwrap_or(0).midpoint(to.unwrap_or(COLUMNS));
        let mut places = self.places.clone();
        run.move_to(&mut places, halfway);
        Some(Self::from_places(places))
    }
}

/// Moves card `index`'s edge on the grid line `line` towards `to`, with the
/// edges it shares or alone.
fn move_edge(places: &mut [Place], index: usize, line: u32, to: u32, edges: Edges) {
    let run = match edges {
        Edges::Shared => Run::of(places, index, line),
        Edges::Alone => Run::alone(places, index, line),
    };
    run.move_to(places, to);
}

/// A run of left and right edges on one grid line.
#[derive(Debug)]
struct Run {
    /// The line.
    line: u32,
    /// The cards whose right edge is on it, to the line's left.
    left: Vec<usize>,
    /// The cards whose left edge is on it, to the line's right.
    right: Vec<usize>,
}

impl Run {
    /// Card `index`'s edge on `line` alone.
    fn alone(places: &[Place], index: usize, line: u32) -> Self {
        let mut run = Self {
            line,
            left: Vec::new(),
            right: Vec::new(),
        };
        if places[index].at.right() == line {
            run.left.push(index);
        } else {
            run.right.push(index);
        }
        run
    }

    /// Card `index`'s edge on `line` and every edge that meets it there,
    /// and every edge that meets those: two edges meet when they face each
    /// other across the line and share a row.
    fn of(places: &[Place], index: usize, line: u32) -> Self {
        let mut run = Self::alone(places, index, line);
        let meets = |cards: &[usize], other: &Place| {
            cards
                .iter()
                .any(|&card| places[card].at.rows_overlap(other.at))
        };
        loop {
            let mut grew = false;
            for (other, place) in places.iter().enumerate() {
                if run.left.contains(&other) || run.right.contains(&other) {
                    continue;
                }
                if place.at.right() == line && meets(&run.right, place) {
                    run.left.push(other);
                    grew = true;
                } else if place.at.column() == line && meets(&run.left, place) {
                    run.right.push(other);
                    grew = true;
                }
            }
            if !grew {
                return run;
            }
        }
    }

    /// Moves the run as near `to` as it can go with every card on either
    /// side at least its minimum width, and within the grid.
    ///
    /// A card left of the line can only meet one right of it where the two
    /// already touch, so moving the run never makes two of them overlap;
    /// and a card that covers a cell next to the line, in one of the run's
    /// rows, is in the run.
    fn move_to(&self, places: &mut [Place], to: u32) {
        let narrowest = |index: usize| places[index].card.minimum().width.clamp(1, COLUMNS);
        let lowest = self
            .left
            .iter()
            .map(|&index| places[index].at.column() + narrowest(index))
            .max()
            .unwrap_or(0);
        let highest = self
            .right
            .iter()
            .map(|&index| places[index].at.right().saturating_sub(narrowest(index)))
            .min()
            .unwrap_or(COLUMNS);
        if lowest > highest {
            return;
        }
        let line = to.clamp(lowest, highest);
        if line == self.line {
            return;
        }
        for &index in &self.left {
            let at = places[index].at;
            places[index].at = at.with_columns(at.column(), line);
        }
        for &index in &self.right {
            let at = places[index].at;
            places[index].at = at.with_columns(line, at.right());
        }
    }
}
