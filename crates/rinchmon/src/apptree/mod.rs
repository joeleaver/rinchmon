//! What an app tree shows, and in which order: the window's side of the
//! Load and Memory tables, kept apart from drawing so it can be tested.
//!
//! A tree lists the apps of an [`AppTable`], and under each expanded row
//! its children, as [`Line`]s. Siblings are ranked by what the tree sorts
//! on, but only now and then ([`Order::resort`]): between re-sorts each row
//! keeps its place, a row new since the last one joins the bottom of its
//! siblings, and a row that ended keeps its place, greyed, until the table
//! drops it. A group of more than [`SHOWN`] children shows its first ones
//! and a line counting the rest, until that line is opened. So do the
//! apps: past the first [`SHOWN`], a line, [`EVERYTHING`], opens and
//! closes the rest. While a [`Filter`] is on, only the rows it keeps
//! show, every one of them, and a row with a match below it opens.

mod filter;
mod order;
#[cfg(test)]
mod tests;

pub use filter::{Filter, Mark, Matches};
pub use order::{Order, RESORT_EVERY, anchor};

use crate::apptable::{AppTable, Row, RowId};

/// How many of a row's children, or of the apps, show before a line
/// counts the rest.
pub const SHOWN: usize = 10;

/// The id of the line that counts the apps past the first [`SHOWN`]
/// ("Everything else"). Row ids are hashes of what a row is, so another
/// row has this id only as rarely as two rows share one.
pub const EVERYTHING: RowId = 0x6576_6572_7974_6869;

/// What a tree sorts its rows on: the largest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    /// The threads a row occupies: using a CPU, waiting for one, and
    /// waiting for I/O together.
    Threads,
    /// The CPUs a row uses.
    Using,
    /// The memory a row holds in RAM.
    Ram,
}

impl SortBy {
    /// The value `row` is sorted on.
    #[must_use]
    pub fn value(self, row: &Row) -> f64 {
        let figures = &row.figures;
        match self {
            Self::Threads => {
                f64::from(figures.using)
                    + f64::from(figures.waiting.unwrap_or(0.0))
                    + f64::from(figures.io.unwrap_or(0.0))
            }
            Self::Using => f64::from(figures.using),
            #[expect(
                clippy::cast_precision_loss,
                reason = "bytes beyond 2^53 are past any machine's memory"
            )]
            Self::Ram => figures.ram as f64,
        }
    }
}

/// One line of a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// The row it shows, or for a [`more`](Self::more) line the row whose
    /// children it counts.
    pub id: RowId,
    /// How deep it is: 0 for an app.
    pub depth: u8,
    /// For a line counting children not shown, how many.
    pub more: Option<u32>,
    /// Whether its row is open, its children showing below it.
    pub open: bool,
}

impl Line {
    /// What the line is known by in the list: its row's identity, or for a
    /// counting line one made from its parent's.
    #[must_use]
    pub fn key(&self) -> u64 {
        match self.more {
            None => self.id,
            Some(_) => self.id.rotate_left(17) ^ 0x6d6f_7265,
        }
    }
}

/// Which rows a tree shows beyond the apps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    /// The rows expanded to show their children.
    pub expanded: Vec<RowId>,
    /// The rows whose children all show, past the first [`SHOWN`].
    pub all: Vec<RowId>,
    /// Whether the apps past the first [`SHOWN`] show, under the
    /// [`EVERYTHING`] line.
    pub everything: bool,
    /// The rows a filter opened, to show a match below them, that were
    /// closed since the filter last changed.
    pub closed: Vec<RowId>,
}

impl Shown {
    /// Whether row `id` is open: expanded, or `opened` by a filter (a match
    /// is below it) and not closed since.
    #[must_use]
    pub fn is_open(&self, id: RowId, opened: bool) -> bool {
        self.expanded.contains(&id) || (opened && !self.closed.contains(&id))
    }

    /// Opens or closes row `id`. Opened again, it shows its first children
    /// again; closed while `filtering`, a row the filter opened stays closed
    /// until the filter changes. Either way it is the reader's choice, and
    /// it outlasts the filter: a row opened while filtering stays open once
    /// the filter is cleared, and one closed stays closed.
    pub fn set_open(&mut self, id: RowId, open: bool, filtering: bool) {
        if open {
            self.closed.retain(|&closed| closed != id);
            if !self.expanded.contains(&id) {
                self.expanded.push(id);
            }
        } else {
            self.expanded.retain(|&expanded| expanded != id);
            self.all.retain(|&all| all != id);
            if filtering && !self.closed.contains(&id) {
                self.closed.push(id);
            }
        }
    }

    /// Shows all of `id`'s children.
    pub fn show_all(&mut self, id: RowId) {
        if !self.all.contains(&id) {
            self.all.push(id);
        }
    }

    /// Forgets rows `table` no longer has, so the lists stay as long as
    /// what is on screen.
    pub fn forget_gone(&mut self, table: &AppTable) {
        self.expanded.retain(|&id| table.find(id).is_some());
        self.all.retain(|&id| table.find(id).is_some());
        self.closed.retain(|&id| table.find(id).is_some());
    }
}
