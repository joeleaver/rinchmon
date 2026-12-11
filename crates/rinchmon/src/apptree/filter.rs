//! Typing to filter a tree: which rows match the text, which hold a
//! match below them, and how many apps and processes match.
//!
//! An app matches on its name; a process on its name, its command line
//! (as much of it as a row keeps, [`CARD_TEXT`](crate::apptable::CARD_TEXT)
//! bytes), and, when the text is a number, its pid exactly. Letters match
//! whatever their case. A row shows while a filter is on when it matches,
//! when it is under a row that matches (an app found by its name keeps its
//! processes), or when a match is under it; a row with a match under it
//! opens to show it ([`Order::lines`](super::Order::lines)). An app found
//! by its name stays closed, so that a common name doesn't open every
//! process under it, and is counted as an app, apart from the processes
//! that match themselves: the count names only rows that show.
//!
//! The marks are made again on every sample into buffers kept from one
//! sample to the next, so a steady sample allocates nothing.

use crate::apptable::{AppTable, Row};

/// What the filter makes of one row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mark {
    /// Its own name, command line or pid matches.
    pub matches: bool,
    /// A row above it matches.
    pub under: bool,
    /// A row below it matches.
    pub above: bool,
}

impl Mark {
    /// Whether the row shows while the filter is on.
    #[must_use]
    pub fn shows(self) -> bool {
        self.matches || self.under || self.above
    }
}

/// How many running apps and processes match, each by its own name,
/// command line or pid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Matches {
    /// The apps whose name matches.
    pub apps: u32,
    /// The processes that match.
    pub processes: u32,
}

/// A tree's filter: the text, and what it makes of the rows of the last
/// table it was given.
#[derive(Debug, Default)]
pub struct Filter {
    /// The text as typed, to tell when it changes.
    text: String,
    /// The text, without the spaces around it, in lower case.
    needle: Vec<char>,
    /// The pid the text is, when it is a number.
    pid: Option<u32>,
    /// Each row's mark, by its index in the table.
    marks: Vec<Mark>,
    /// The apps and processes that match, as of the last marking.
    matching: Matches,
    /// Rows waiting to be walked, with whether a row above them matches.
    stack: Vec<(u32, bool)>,
}

impl Filter {
    /// Sets the text; whether it changed. Spaces around it are not part of
    /// it, and empty text is no filter.
    pub fn set(&mut self, text: &str) -> bool {
        if self.text == text {
            return false;
        }
        self.text.clear();
        self.text.push_str(text);
        let trimmed = text.trim();
        self.needle.clear();
        self.needle
            .extend(trimmed.chars().flat_map(char::to_lowercase));
        // A pid is digits only: `+200` is text, not pid 200.
        self.pid = if trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            trimmed.parse().ok()
        } else {
            None
        };
        true
    }

    /// Whether a filter is on: the text is not empty.
    #[must_use]
    pub fn is_on(&self) -> bool {
        !self.needle.is_empty()
    }

    /// Marks the rows of `table`: those that match, those under a row that
    /// matches, and those above one. Nothing is marked when the filter is
    /// off.
    pub fn mark(&mut self, table: &AppTable) {
        let rows = table.rows();
        self.marks.clear();
        self.matching = Matches::default();
        if !self.is_on() {
            return;
        }
        self.marks.resize(rows.len(), Mark::default());
        self.stack.clear();
        self.stack.extend(table.apps().map(|(at, _)| (at, false)));
        while let Some((at, under)) = self.stack.pop() {
            let Some(row) = table.row(at) else { continue };
            let matches = self.matches(table, row);
            if matches && row.ended.is_none() {
                // A row without a process is an app.
                if row.process.is_some() {
                    self.matching.processes += 1;
                } else {
                    self.matching.apps += 1;
                }
            }
            self.marks[at as usize] = Mark {
                matches,
                under,
                above: false,
            };
            let below = under || matches;
            self.stack
                .extend(table.children(at).map(|(child, _)| (child, below)));
        }
        // Each match marks the rows above it, up to one marked already.
        for at in 0..rows.len() {
            if !self.marks[at].matches {
                continue;
            }
            let mut parent = rows[at].parent;
            while let Some(up) = parent {
                let mark = &mut self.marks[up as usize];
                if mark.above {
                    break;
                }
                mark.above = true;
                parent = rows[up as usize].parent;
            }
        }
    }

    /// The mark of the row at `at`, as of the last marking: no mark when the
    /// filter is off.
    #[must_use]
    pub fn mark_of(&self, at: u32) -> Mark {
        self.marks.get(at as usize).copied().unwrap_or_default()
    }

    /// How many running apps and processes match, as of the last marking.
    /// `None` when the filter is off.
    #[must_use]
    pub fn matching(&self) -> Option<Matches> {
        self.is_on().then_some(self.matching)
    }

    /// Whether `row` itself matches.
    fn matches(&self, table: &AppTable, row: &Row) -> bool {
        if contains_folded(table.text(row.label), &self.needle) {
            return true;
        }
        match row.pid() {
            Some(pid) => {
                self.pid == Some(pid) || contains_folded(table.text(row.card.command), &self.needle)
            }
            None => false,
        }
    }
}

/// Whether `haystack` holds `needle` (in lower case), whatever the case of
/// its letters: compared a character at a time, so nothing is allocated.
fn contains_folded(haystack: &str, needle: &[char]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.char_indices().any(|(start, _)| {
        let mut folded = haystack[start..].chars().flat_map(char::to_lowercase);
        needle.iter().all(|&want| folded.next() == Some(want))
    })
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
