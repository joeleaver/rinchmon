//! The ready-made cards of the card library: **Each disk** and **Each
//! interface** (design §2.2, phase 1).
//!
//! Each is written into the layout file as the user's own card, its
//! `[[card]]` table in full, so it is the user's to change. It is defined
//! here as that table's text and read as any card is, so what is written
//! is exactly what is shown.

use super::CardDef;

/// A card the library offers ready-made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadyMade {
    /// How busy each whole disk is over time, on one scale, and which
    /// disks read and write most now.
    EachDisk,
    /// What each physical interface receives over time, on one scale, and
    /// which interfaces receive and send most now.
    EachInterface,
}

impl ReadyMade {
    /// Every ready-made card, in the library's order.
    pub const ALL: [Self; 2] = [Self::EachDisk, Self::EachInterface];

    /// The id it is given in a file, when the file has no card of that id
    /// yet.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::EachDisk => "each-disk",
            Self::EachInterface => "each-interface",
        }
    }

    /// Its `[[card]]` table, as a file holds it, with the id `id`.
    #[must_use]
    pub fn text(self, id: &str) -> String {
        let (title, lines) = match self {
            Self::EachDisk => ("Each disk", EACH_DISK),
            Self::EachInterface => ("Each interface", EACH_INTERFACE),
        };
        format!("[[card]]\nid = \"{id}\"\ntitle = \"{title}\"\n{lines}")
    }

    /// Its definition, with its own id: what a file it was added to
    /// reads. `None` never: a test reads each.
    #[must_use]
    pub fn definition(self) -> Option<CardDef> {
        let document: toml_edit::DocumentMut = self.text(self.id()).parse().ok()?;
        let cards = document.get("card")?.as_array_of_tables()?;
        CardDef::read(cards.get(0)?)
    }
}

/// Each disk's lines: the design's example card (§5.2), as it is written
/// there.
const EACH_DISK: &str = r#"  [[card.line]]
  widgets = [
    { type = "multiples", sensors = ["disk:*/busy"], filter = "whole-disk", scale = "shared" },
  ]
  [[card.line]]
  widgets = [
    { type = "ranked", sensors = ["disk:*/read-rate"] },
    { type = "ranked", sensors = ["disk:*/write-rate"] },
  ]
"#;

/// Each interface's lines, the same shape: what each physical interface
/// receives, and which interfaces receive and send most.
const EACH_INTERFACE: &str = r#"  [[card.line]]
  widgets = [
    { type = "multiples", sensors = ["net:*/rx-rate"], filter = "physical", scale = "shared" },
  ]
  [[card.line]]
  widgets = [
    { type = "ranked", sensors = ["net:*/rx-rate"] },
    { type = "ranked", sensors = ["net:*/tx-rate"] },
  ]
"#;
