//! The rows that ended: before a fill writes the new sample's rows over
//! the old, the old rows the new sample has no row for are kept aside,
//! with their text and units, and after it they are added back, marked, until
//! [`ENDED_FOR`] after they ended.
//!
//! Only those rows are kept aside, rather than the whole last sample's: on
//! a busy machine a few rows end on each sample, of thousands.

use std::time::Instant;

use rinchmon_probe::room::make_room;

use super::{AppTable, ENDED_FOR, Row, RowId, Text, Unit};

/// What became of each of the last sample's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// The new sample has a row of its identity.
    GoesOn,
    /// It is gone, and kept aside, greyed, for a while.
    Kept,
    /// It is gone, and dropped: it ended long enough ago, or its parent
    /// was dropped.
    Dropped,
}

/// The rows kept aside while a fill writes over the table's.
#[derive(Debug, Default)]
pub(super) struct Ended {
    /// The rows, parents before their children, each with its parent's
    /// identity and, for an app, its unit; their text is in
    /// [`text`](Self::text).
    rows: Vec<(Row, Option<RowId>, Option<Unit>)>,
    /// The rows' text.
    text: String,
    /// What became of each of the last sample's rows, by its index.
    fates: Vec<Fate>,
}

impl AppTable {
    /// Keeps aside the rows that `going_on`, the identities of the new
    /// sample's rows, leaves out and that ended less than [`ENDED_FOR`]
    /// before `at`: a row ends at the first sample without it. Run before
    /// the rows are written over.
    pub(super) fn set_ended_aside(&mut self, going_on: &[RowId], at: Instant) {
        let ended = &mut self.ended;
        ended.rows.clear();
        ended.text.clear();
        ended.fates.clear();
        make_room(&mut ended.fates, self.rows.len());
        ended.fates.resize(self.rows.len(), Fate::Dropped);
        for id in going_on {
            if let Some(&row) = self.index.get(id) {
                ended.fates[row as usize] = Fate::GoesOn;
            }
        }
        for (index, row) in self.rows.iter().enumerate() {
            if ended.fates[index] == Fate::GoesOn {
                continue;
            }
            let ended_at = row.ended.unwrap_or(at);
            if at.saturating_duration_since(ended_at) >= ENDED_FOR {
                continue;
            }
            // Its parent goes on or is kept, or it goes too: rows come
            // parents first, so a parent's fate is known by now.
            let parent = match row.parent {
                None => None,
                Some(parent) if ended.fates[parent as usize] == Fate::Dropped => continue,
                Some(parent) => Some(self.rows[parent as usize].id),
            };
            ended.fates[index] = Fate::Kept;
            let mut kept = *row;
            kept.ended = Some(ended_at);
            move_text(&mut kept, &self.text, &mut ended.text);
            let unit = kept
                .unit
                .take()
                .and_then(|at| self.units.get(at as usize))
                .copied();
            let len = ended.rows.len();
            make_room(&mut ended.rows, len + 1);
            ended.rows.push((kept, parent, unit));
        }
    }

    /// Adds the rows kept aside after the new sample's, under their
    /// parents.
    pub(super) fn add_ended(&mut self) {
        for at in 0..self.ended.rows.len() {
            let (row, parent, unit) = self.ended.rows[at];
            let parent = match parent {
                None => None,
                Some(id) => match self.index.get(&id) {
                    Some(&parent) => Some(parent),
                    None => continue,
                },
            };
            let new = self.slot(row.id, parent);
            let unit = unit.map(|unit| {
                let units = self.units.len();
                make_room(&mut self.units, units + 1);
                self.units.push(unit);
                u32::try_from(units).unwrap_or(u32::MAX)
            });
            let slot = &mut self.rows[new as usize];
            slot.unit = unit;
            slot.process = row.process;
            slot.label = row.label;
            slot.tag = row.tag;
            slot.figures = row.figures;
            slot.change = row.change;
            slot.memory_age = row.memory_age;
            slot.card = row.card;
            slot.ended = row.ended;
            move_text(slot, &self.ended.text, &mut self.text);
        }
    }
}

/// Copies `row`'s text from `from`, the text it is in, to the end of
/// `into`, pointing the row at it there.
fn move_text(row: &mut Row, from: &str, into: &mut String) {
    let mut copy = |text: &mut Text| *text = text.copy(from, into);
    copy(&mut row.label);
    copy(&mut row.tag);
    copy(&mut row.card.folder);
    copy(&mut row.card.command);
    copy(&mut row.card.cgroup);
}
