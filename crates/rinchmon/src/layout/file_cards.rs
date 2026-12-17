//! A layout file's own cards: its `[[card]]` tables, read to be shown and
//! added to only at the end, so the user's bytes stay as they were.

use toml_edit::{Item, Table, TableLike, Value};

use super::file::{LayoutFile, ReadError};
use super::file_document::CARD;
use super::{CardRef, Custom};
use crate::card::{CardDef, ReadyMade};

/// The cards of the document whose root is `root`, in its order: its
/// `[[card]]` tables, or the inline tables of a `card` list. A table
/// with no `id` can't be placed, so it is not read; the file keeps it.
pub(super) fn read(root: &Table) -> Vec<CardDef> {
    let tables: Vec<&dyn TableLike> = match root.get(CARD) {
        Some(Item::ArrayOfTables(tables)) => tables
            .iter()
            .map(|table| -> &dyn TableLike { table })
            .collect(),
        Some(Item::Value(Value::Array(array))) => array
            .iter()
            .filter_map(Value::as_inline_table)
            .map(|table| -> &dyn TableLike { table })
            .collect(),
        _ => Vec::new(),
    };
    tables.into_iter().filter_map(CardDef::read).collect()
}

/// Why a ready-made card could not be added to a layout file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    /// The file's `card` is not `[[card]]` tables (it lists its cards
    /// inline, `card = [..]`, or is one `[card]` table), so another
    /// `[[card]]` table can't follow them.
    #[error("the layout file's `card` is not a list of [[card]] tables")]
    NotTables,
    /// The file, with the card added, could not be read.
    #[error(transparent)]
    Unreadable(#[from] ReadError),
}

impl LayoutFile {
    /// The file's own cards, in its order.
    #[must_use]
    pub fn cards(&self) -> &[CardDef] {
        &self.cards
    }

    /// The file's card that `card` names.
    #[must_use]
    pub fn card(&self, card: Custom) -> Option<&CardDef> {
        self.cards.get(card.index())
    }

    /// The same file with `ready`'s `[[card]]` table added at its end, the
    /// user's own copy, and what a place names it by. Nothing is placed:
    /// [`LayoutFile::with_layout`] places it, as any card.
    ///
    /// It is given the ready-made card's id, or, when the file has a card
    /// of that id, the id with the first number from 2 that none has
    /// (`each-disk-2`).
    ///
    /// # Errors
    ///
    /// [`AddError::NotTables`] when the file's `card` isn't `[[card]]`
    /// tables.
    pub fn with_ready_made(&self, ready: ReadyMade) -> Result<(Self, CardRef), AddError> {
        if !matches!(self.document.get(CARD), None | Some(Item::ArrayOfTables(_))) {
            return Err(AddError::NotTables);
        }
        let id = self.free_id(ready.id());
        let mut text = self.to_text();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(&ready.text(&id));
        let mut file = Self::parse(&text)?;
        file.on_disk.clone_from(&self.on_disk);
        let index = file
            .cards
            .iter()
            .position(|card| card.id == id)
            .ok_or(AddError::NotTables)?;
        let minimum = file.cards[index].minimum();
        Ok((file, CardRef::Custom(Custom::new(index, minimum))))
    }

    /// `id`, or `id-2`, `id-3`… when the file has a card of it.
    fn free_id(&self, id: &str) -> String {
        let taken = |candidate: &str| self.cards.iter().any(|card| card.id == candidate);
        if !taken(id) {
            return id.to_owned();
        }
        // Of the file's cards' ids, none is two of these: one is free.
        let mut number = 2_usize;
        loop {
            let candidate = format!("{id}-{number}");
            if !taken(&candidate) {
                return candidate;
            }
            number += 1;
        }
    }
}
