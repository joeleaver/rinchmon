//! Custom cards: a title and lines of widgets, as a layout file's
//! `[[card]]` tables define them (design §1.3, §5.2), and the ready-made
//! ones rinchmon offers ([`ReadyMade`]).
//!
//! ```toml
//! [[card]]
//! id = "each-disk"
//! title = "Each disk"
//!   [[card.line]]
//!   widgets = [
//!     { type = "multiples", sensors = ["disk:*/busy"], filter = "whole-disk", scale = "shared" },
//!   ]
//! ```
//!
//! A place shows one with `card = "<id>"`. A card is read only to be
//! shown: the file keeps its table as the user wrote it, fields this build
//! doesn't read included, and its widgets of a later build show "Not
//! supported by this version" ([`Kind::Unsupported`]).

mod ready;
#[cfg(test)]
mod tests;

use toml_edit::{Item, TableLike, Value};

use crate::custom::Wanted;
use crate::layout::{MAX_HEIGHT, Size};
use crate::widget::{Bound, Declared, Kind, Unsupported, Widget, widget};

pub use ready::ReadyMade;

/// A custom card: its title and its lines of widgets.
#[derive(Debug, Clone, PartialEq)]
pub struct CardDef {
    /// What places name it by, `card = "<id>"`.
    pub id: String,
    /// Its title: the file's `title`, or else its id.
    pub title: String,
    /// Its lines, top to bottom, each its widgets side by side.
    pub lines: Vec<Vec<Widget>>,
}

impl CardDef {
    /// The card `table` defines, or `None` for a table with no `id` to
    /// name it by.
    #[must_use]
    pub fn read(table: &dyn TableLike) -> Option<Self> {
        let id = table.get("id")?.as_str()?.to_owned();
        let title = table
            .get("title")
            .and_then(Item::as_str)
            .map_or_else(|| id.clone(), str::to_owned);
        let lines = tables(table.get("line"))
            .into_iter()
            .map(|line| widgets(line.get("widgets")))
            .collect();
        Some(Self { id, title, lines })
    }

    /// Every widget, line by line.
    pub fn widgets(&self) -> impl Iterator<Item = &Widget> {
        self.lines.iter().flatten()
    }

    /// The smallest it may be made: three columns, and a row for its head
    /// and for each line, two for a line with a graph or small multiples.
    #[must_use]
    pub fn minimum(&self) -> Size {
        let rows: usize = self
            .lines
            .iter()
            .map(|line| {
                let drawn = line
                    .iter()
                    .any(|widget| matches!(widget.kind, Kind::Graph(_) | Kind::Multiples(_)));
                if drawn { 2 } else { 1 }
            })
            .sum();
        let height = u32::try_from(rows.saturating_add(1)).unwrap_or(MAX_HEIGHT);
        Size::new(3, height.clamp(2, MAX_HEIGHT))
    }

    /// Adds what each of its widgets shows to `wanted`, line by line and
    /// widget by widget, and says what reads them back once `wanted` is
    /// set ([`Declared::bound`]).
    #[must_use]
    pub fn declare(&self, wanted: &mut Wanted) -> DeclaredCard {
        let lines = self
            .lines
            .iter()
            .map(|line| line.iter().map(|widget| widget.declare(wanted)).collect())
            .collect();
        DeclaredCard { lines }
    }
}

/// A card's widgets' wants in a wanted set not yet set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredCard {
    lines: Vec<Vec<Declared>>,
}

impl DeclaredCard {
    /// What reads `card`'s widgets, the card these were declared for,
    /// from the readings of the set as `version`.
    #[must_use]
    pub fn bound(self, card: &CardDef, version: u64) -> BoundCard {
        let lines = card
            .lines
            .iter()
            .zip(self.lines)
            .map(|(line, declared)| {
                line.iter()
                    .zip(declared)
                    .map(|(widget, declared)| BoundWidget {
                        widget: widget.clone(),
                        bound: declared.bound(version),
                    })
                    .collect()
            })
            .collect();
        BoundCard {
            id: card.id.clone(),
            title: card.title.clone(),
            lines,
        }
    }
}

/// A placed card, with what reads each widget's sensors: what the window
/// draws it from.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundCard {
    /// Its id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Its lines, each its widgets.
    pub lines: Vec<Vec<BoundWidget>>,
}

/// A widget, with what reads its sensors.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundWidget {
    /// The widget.
    pub widget: Widget,
    /// What reads its sensors.
    pub bound: Bound,
}

/// The widgets of a line's `widgets`: one that isn't a table can't be a
/// widget, and says so in its place.
fn widgets(item: Option<&Item>) -> Vec<Widget> {
    let not_a_table = || Widget {
        kind: Kind::Unsupported(Unsupported::Invalid("a widget is a table".to_owned())),
        sensors: Vec::new(),
    };
    match item {
        Some(Item::Value(Value::Array(array))) => array
            .iter()
            .map(|value| {
                value
                    .as_inline_table()
                    .map_or_else(not_a_table, |table| widget(table))
            })
            .collect(),
        other => tables(other).into_iter().map(widget).collect(),
    }
}

/// The tables `item` holds: an array of tables, or an array of inline
/// tables; none for anything else.
fn tables(item: Option<&Item>) -> Vec<&dyn TableLike> {
    match item {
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
    }
}
