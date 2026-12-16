//! Which apps were the biggest at each sample: the three using the most
//! CPU, and the three holding the most RAM, for the Load and Memory
//! graphs' hover readouts.
//!
//! Each sample's three go in a fixed ring beside the graphs' histories,
//! by a number into a table of names. A name stays in the table while a
//! sample in the rings can name it, and its slot is reused after, so the
//! table is as long as the names the rings' span has seen, and a steady
//! sample allocates nothing.

use std::fmt;

use crate::apptable::{AppTable, RowId};
use crate::apptree::SortBy;
use crate::history::History;

/// How many apps a sample keeps.
pub const KEPT: usize = 3;

/// One of a sample's biggest apps: its name's slot and its figure.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Entry {
    /// Its name's slot in the table; `u32::MAX` for none.
    name: u32,
    /// Its figure: CPUs used, or bytes of RAM.
    value: f64,
}

/// A sample's biggest apps, the biggest first.
pub type Top = [Entry; KEPT];

/// A name in the table, and the last sample that named it.
#[derive(Debug, Default, PartialEq)]
struct Name {
    id: RowId,
    text: String,
    used: u64,
}

impl Clone for Name {
    fn clone(&self) -> Self {
        let mut name = Self::default();
        name.clone_from(self);
        name
    }

    fn clone_from(&mut self, source: &Self) {
        self.id = source.id;
        self.text.clone_from(&source.text);
        self.used = source.used;
    }
}

/// The biggest apps at every sample the graphs hold.
#[derive(Debug, PartialEq)]
pub struct Biggest {
    /// By the CPU they used.
    pub using: History<Top>,
    /// By the RAM they held.
    pub ram: History<Top>,
    names: Vec<Name>,
}

impl Clone for Biggest {
    fn clone(&self) -> Self {
        Self {
            using: self.using.clone(),
            ram: self.ram.clone(),
            names: self.names.clone(),
        }
    }

    /// Copies `source` into this one's buffers: the rings' and each name's
    /// are reused, so a copy of the same capacity allocates nothing once
    /// its names are long enough.
    fn clone_from(&mut self, source: &Self) {
        self.using.clone_from(&source.using);
        self.ram.clone_from(&source.ram);
        self.names.clone_from(&source.names);
    }
}

impl Biggest {
    /// Empty rings of `capacity` samples.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            using: History::new(capacity),
            ram: History::new(capacity),
            names: Vec::new(),
        }
    }

    /// Records `table`'s biggest running apps; a gap where it could not
    /// be read.
    pub fn record(&mut self, table: &AppTable) {
        let sample = self.using.pushed();
        let using = self.top(table, SortBy::Using, sample);
        let ram = self.top(table, SortBy::Ram, sample);
        self.using.push(using);
        self.ram.push(ram);
    }

    /// `table`'s biggest apps by `by`, their names in the table.
    fn top(&mut self, table: &AppTable, by: SortBy, sample: u64) -> Top {
        let mut top = [(f64::NEG_INFINITY, None); KEPT];
        for (_, row) in table.apps().filter(|(_, row)| row.ended.is_none()) {
            let value = by.value(row);
            if value <= 0.0 || value <= top[KEPT - 1].0 {
                continue;
            }
            let at = top
                .iter()
                .position(|(kept, _)| value > *kept)
                .unwrap_or(KEPT - 1);
            top.copy_within(at..KEPT - 1, at + 1);
            top[at] = (value, Some(row));
        }
        top.map(|(value, row)| match row {
            Some(row) => Entry {
                name: self.name(row.id, table.text(row.label), sample),
                value,
            },
            None => Entry {
                name: u32::MAX,
                value: 0.0,
            },
        })
    }

    /// The slot of the name `text` of app `id`, named at `sample`.
    fn name(&mut self, id: RowId, text: &str, sample: u64) -> u32 {
        // A slot no sample in the rings names any more can be reused.
        let held = self.using.capacity() as u64;
        let known = self.names.iter().position(|name| name.id == id);
        let free = || {
            self.names
                .iter()
                .position(|name| name.used.saturating_add(held) <= sample)
        };
        let at = if let Some(at) = known.or_else(free) {
            at
        } else {
            self.names.push(Name::default());
            self.names.len() - 1
        };
        let name = &mut self.names[at];
        if name.id != id || name.text != text {
            name.id = id;
            name.text.clear();
            name.text.push_str(text);
        }
        name.used = sample;
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    /// The name and figure of `entry`; `None` for an empty one.
    #[must_use]
    pub fn named(&self, entry: Entry) -> Option<(&str, f64)> {
        let name = self.names.get(entry.name as usize)?;
        Some((name.text.as_str(), entry.value))
    }

    /// Brings this copy of `source` up to date, reusing its buffers.
    ///
    /// The rings copy only the samples pushed since
    /// ([`History::catch_up`]), and the table only the names a sample
    /// named since: a name's slot is written only when a sample names it.
    pub fn catch_up(&mut self, source: &Self) {
        // Every name a sample this copy lacks named was written at or after
        // that sample; a copy made whole takes every name. `using` stands
        // for both rings: `record` pushes `ram` in step with it, so what
        // `using` lacks is what `ram` lacks.
        let since = if self.using.follows(&source.using) {
            self.using.pushed()
        } else {
            0
        };
        self.using.catch_up(&source.using);
        self.ram.catch_up(&source.ram);
        self.names.truncate(source.names.len());
        for (at, name) in source.names.iter().enumerate() {
            match self.names.get_mut(at) {
                Some(slot) if name.used >= since => slot.clone_from(name),
                Some(_) => {}
                None => self.names.push(name.clone()),
            }
        }
    }
}

/// An app's name, up to a length a readout shows, copied so a readout
/// can write it without allocating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortName {
    bytes: [u8; Self::MOST],
    len: u8,
    /// Whether the name was longer, and is written ending in "…".
    cut: bool,
}

impl ShortName {
    /// The most bytes kept; a longer name is cut at a character's start.
    pub const MOST: usize = 48;

    /// `text`, cut to fit.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut end = text.len().min(Self::MOST);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0; Self::MOST];
        bytes[..end].copy_from_slice(&text.as_bytes()[..end]);
        Self {
            bytes,
            len: u8::try_from(end).unwrap_or(0),
            cut: end < text.len(),
        }
    }

    /// Whether it is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl fmt::Display for ShortName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The bytes were copied from a `str` up to a character's start.
        let text = std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("");
        f.write_str(text)?;
        if self.cut {
            f.write_str("…")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "biggest_tests.rs"]
mod tests;
