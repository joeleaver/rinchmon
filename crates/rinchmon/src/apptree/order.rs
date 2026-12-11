//! The order a tree's rows show in, re-sorted now and then, and the line
//! its scroll stays on when lines come and go above it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{EVERYTHING, Filter, Line, SHOWN, Shown, SortBy};
use crate::apptable::{AppTable, RowId};

/// How often a tree re-sorts its rows, unless it is held still.
pub const RESORT_EVERY: Duration = Duration::from_secs(5);

/// The order of one tree's rows: each row's rank among its siblings, as
/// the last re-sort left it.
#[derive(Debug, Default)]
pub struct Order {
    /// Each row's rank among its siblings: from the last re-sort, or for a
    /// row new since then, after every rank before it.
    ranks: HashMap<RowId, u32>,
    /// The rank the next new row gets.
    next: u32,
    /// When the rows were last re-sorted.
    sorted: Option<Instant>,
    /// When the ranks of rows gone were last forgotten, while held.
    pruned: Option<Instant>,
    /// Whether any app had a value at the last re-sort: until one has
    /// (the first samples, before rates are known), every sample re-sorts.
    measured: bool,
    /// Siblings being ordered, by rank, with their index: one run a level.
    scratch: Vec<(u32, u32)>,
}

impl Order {
    /// Re-sorts `table`'s rows by `by` if a re-sort is due at `at` and
    /// `held` (the pointer is over the tree, or a menu of it is open) is
    /// false; whether it did. One is due every [`RESORT_EVERY`], and on
    /// every sample until the apps have values to sort by. While held, the
    /// rows `table` no longer have are forgotten as often, every other row
    /// keeping its place, so the ranks stay as many as the rows.
    pub fn resort_if_due(&mut self, table: &AppTable, by: SortBy, at: Instant, held: bool) -> bool {
        let due = !self.measured
            || self
                .sorted
                .is_none_or(|sorted| at.saturating_duration_since(sorted) >= RESORT_EVERY);
        if !due {
            return false;
        }
        if held {
            let prune = self
                .pruned
                .is_none_or(|pruned| at.saturating_duration_since(pruned) >= RESORT_EVERY);
            if prune {
                self.ranks.retain(|&id, _| table.find(id).is_some());
                self.pruned = Some(at);
            }
            return false;
        }
        self.resort(table, by, at);
        true
    }

    /// Ranks every row of `table` among its siblings by `by`, the largest
    /// first, at `at`.
    pub fn resort(&mut self, table: &AppTable, by: SortBy, at: Instant) {
        self.ranks.clear();
        self.next = 0;
        self.sorted = Some(at);
        self.measured = table.apps().any(|(_, row)| by.value(row) > 0.0);
        self.rank(table, None, by);
        for (at, row) in (0..).zip(table.rows()) {
            if row.children > 0 {
                self.rank(table, Some(at), by);
            }
        }
    }

    /// Ranks the children of `parent` (or the apps).
    fn rank(&mut self, table: &AppTable, parent: Option<u32>, by: SortBy) {
        let start = self.scratch.len();
        let siblings = match parent {
            Some(parent) => table.children(parent),
            None => table.apps(),
        };
        for (at, row) in siblings {
            // Ordered by the value, largest first: its bits, flipped, sort
            // the same way for every value that is not negative.
            let value = by.value(row).max(0.0);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an f32's precision is enough to order rows"
            )]
            let key = u32::MAX - (value as f32).to_bits();
            self.scratch.push((key, at));
        }
        self.scratch[start..].sort_unstable();
        for (rank, &(_, at)) in self.scratch[start..].iter().enumerate() {
            if let Some(row) = table.row(at) {
                self.ranks
                    .insert(row.id, u32::try_from(rank).unwrap_or(u32::MAX));
            }
        }
        self.next = self
            .next
            .max(u32::try_from(self.scratch.len() - start).unwrap_or(u32::MAX));
        self.scratch.truncate(start);
    }

    /// How many rows have a rank.
    #[cfg(test)]
    pub(super) fn ranked(&self) -> usize {
        self.ranks.len()
    }

    /// The rank of the row `id`: a new row is given one after every other.
    fn rank_of(&mut self, id: RowId) -> u32 {
        let next = &mut self.next;
        *self.ranks.entry(id).or_insert_with(|| {
            let rank = *next;
            *next = next.saturating_add(1);
            rank
        })
    }

    /// Writes into `lines` what the tree shows of `table`: the apps, and
    /// under each row `shown` expands its children, in their order; only
    /// the apps when `apps_only` (the tree's Simple mode). While `filter`
    /// is on, as it marked `table`, only the rows it keeps show, all of
    /// them, and a row with a match below it opens unless closed since.
    pub fn lines(
        &mut self,
        table: &AppTable,
        shown: &Shown,
        apps_only: bool,
        filter: &Filter,
        lines: &mut Vec<Line>,
    ) {
        lines.clear();
        let view = View {
            table,
            shown,
            apps_only,
            filter,
        };
        self.level(&view, None, lines);
    }

    /// Writes the lines of the children of `parent` (or the apps), and of
    /// those below them that show.
    fn level(&mut self, view: &View<'_>, parent: Option<u32>, lines: &mut Vec<Line>) {
        let (table, shown) = (view.table, view.shown);
        let filtering = view.filter.is_on();
        let start = self.scratch.len();
        let siblings = match parent {
            Some(parent) => table.children(parent),
            None => table.apps(),
        };
        for (at, row) in siblings {
            if filtering && !view.filter.mark_of(at).shows() {
                continue;
            }
            let rank = self.rank_of(row.id);
            self.scratch.push((rank, at));
        }
        self.scratch[start..].sort_unstable();
        let count = self.scratch.len() - start;
        // A filter shows every row it keeps: they are few, and what was
        // looked for is not hidden behind a count.
        let first = if filtering { count } else { count.min(SHOWN) };
        let parent_row = parent.and_then(|parent| table.row(parent));
        let rest = u32::try_from(count - first).unwrap_or(u32::MAX);
        if let Some(parent) = parent_row {
            // A group past its first children: a line counting the rest,
            // which opens them for good.
            let showing = if shown.all.contains(&parent.id) {
                count
            } else {
                first
            };
            self.rows(view, start..start + showing, lines);
            if showing < count {
                lines.push(Line {
                    id: parent.id,
                    depth: parent.depth.saturating_add(1),
                    more: Some(rest),
                    open: false,
                });
            }
        } else {
            // The apps past the first: "Everything else", which opens and
            // closes them below it.
            self.rows(view, start..start + first, lines);
            if first < count {
                lines.push(Line {
                    id: EVERYTHING,
                    depth: 0,
                    more: Some(rest),
                    open: shown.everything,
                });
                if shown.everything {
                    self.rows(view, start + first..start + count, lines);
                }
            }
        }
        self.scratch.truncate(start);
    }

    /// Writes the lines of the ranked rows at `ranked` in the scratch, and
    /// of those below each that show.
    fn rows(&mut self, view: &View<'_>, ranked: std::ops::Range<usize>, lines: &mut Vec<Line>) {
        for at in ranked {
            let (_, index) = self.scratch[at];
            let Some(row) = view.table.row(index) else {
                continue;
            };
            let opened = view.filter.is_on() && view.filter.mark_of(index).above;
            let open = !view.apps_only && row.children > 0 && view.shown.is_open(row.id, opened);
            lines.push(Line {
                id: row.id,
                depth: row.depth,
                more: None,
                open,
            });
            if open {
                self.level(view, Some(index), lines);
            }
        }
    }
}

/// What a tree's lines are made from.
struct View<'a> {
    table: &'a AppTable,
    shown: &'a Shown,
    apps_only: bool,
    filter: &'a Filter,
}

/// Where the top of a list scrolled to `top` (a line's index in `old`)
/// should be once its lines became `new`, so that what is at the top stays
/// there: the same line's index in `new`, or if it went, the next one
/// after it that is still there. `None` when none is.
#[must_use]
pub fn anchor(old: &[Line], top: usize, new: &[Line]) -> Option<usize> {
    old.get(top..)?.iter().find_map(|line| {
        let key = line.key();
        new.iter().position(|new| new.key() == key)
    })
}
