//! The layout as `layout.toml` keeps it, beside the settings file.
//!
//! The file doesn't exist until the user first changes the layout: until
//! then the window shows [`Layout::standard`]. It is TOML, one `[[place]]`
//! table a card:
//!
//! ```toml
//! version = 1
//! columns = 12
//!
//! [[place]]
//! stock = "load"
//! at = [0, 2, 8, 9]
//! ```
//!
//! Reading never stops the window from opening:
//!
//! - Places a hand-edited file holds that overlap, reach past the grid or
//!   are smaller than their card's minimum are mended as
//!   [`Layout::repaired`] does. A second place for the same stock card is
//!   left out.
//! - Anything this build doesn't read is kept as it was and written back
//!   on save: fields of a place or of the file it doesn't know, the
//!   `[[card]]` definitions, and a whole place for a card it cannot show
//!   ([`CardRef::Unknown`]). Going back to a later build loses nothing.
//! - A file of an earlier version is brought up to this one in memory,
//!   step by step. It is written in this version only when it is next
//!   saved.
//! - A file of a later version is not read ([`Read::Newer`]), and one
//!   that cannot be read is moved aside to `layout.toml.unreadable`
//!   ([`Read::Unreadable`]): the window then shows the standard layout.
//!
//! Saving writes a new file and renames it over the old, as the settings
//! are saved, so a crash never leaves half a file. Comments a user wrote
//! in the file are not kept.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml::{Table, Value};

use super::{COLUMNS, CardRef, Layout, Place, Rect, StockCard, Unknown};
pub use crate::settings::SaveError;
use crate::settings::write_atomically;

/// The file format's version: raised only when a reader of an earlier
/// version would misread a file of the new one.
pub const VERSION: i64 = 1;

/// The steps from each earlier version to the next, on the file's
/// tables: the first takes version 1 to version 2, and so on. Each is
/// pure, and tested on a file captured in the version it reads.
const MIGRATIONS: [fn(Table) -> Table; 0] = [];

/// The lines a saved file starts with.
const HEADER: &str = "\
# rinchmon's overview layout, written by rinchmon when it is changed.
# Each [[place]] is a card: `at = [column, row, width, height]`, in cells
# of a grid `columns` wide, counted from 0 at the top left.

";

/// A layout, and everything its file held that this build doesn't read.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutFile {
    /// Where each card is.
    layout: Layout,
    /// What is written back as it was read.
    kept: Kept,
}

/// What a file held that this build doesn't read.
#[derive(Debug, Clone, Default, PartialEq)]
struct Kept {
    /// The file's own fields other than `version`, `columns`, `place` and
    /// `card`.
    top: Table,
    /// The `[[card]]` definitions.
    cards: Vec<Table>,
    /// Each stock card's place's fields other than `stock` and `at`.
    stock: Vec<(StockCard, Table)>,
    /// Each place this build cannot show, but for `at`, by its
    /// [`Unknown`] number.
    unknown: Vec<Table>,
}

/// Why a layout file's text was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// It was written by a later rinchmon.
    #[error("this layout is from a newer rinchmon (version {version})")]
    Newer {
        /// The file's version.
        version: i64,
    },
    /// It isn't a layout file this build can read.
    #[error("{message}")]
    Unreadable {
        /// The line, from 1, where reading stopped, when that is known.
        line: Option<usize>,
        /// What was wrong.
        message: String,
    },
}

/// What reading the layout file found.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// There is no file: the user hasn't changed the layout.
    Missing,
    /// The file's layout.
    Read(LayoutFile),
    /// The file is from a later rinchmon. It is left as it is, and isn't
    /// overwritten unless the user confirms replacing it.
    Newer {
        /// The file's version.
        version: i64,
    },
    /// The file could not be read.
    Unreadable {
        /// The line, from 1, where reading stopped, when that is known.
        line: Option<usize>,
        /// What was wrong.
        message: String,
        /// Where the file was moved aside to; `None` when it was left in
        /// place, as when it could not be opened at all.
        moved_to: Option<PathBuf>,
    },
}

/// A file as version 1 writes it.
#[derive(Debug, Deserialize)]
struct FileV1 {
    /// The places, in the file's order.
    #[serde(default)]
    place: Vec<PlaceV1>,
    /// The user's card definitions.
    #[serde(default)]
    card: Vec<Table>,
    /// Everything else, `version` and `columns` among it. A file of
    /// another width than [`COLUMNS`] is read as if it were that wide,
    /// its places clamped to fit.
    #[serde(flatten)]
    rest: Table,
}

/// A place as version 1 writes it.
#[derive(Debug, Deserialize)]
struct PlaceV1 {
    /// Its cells: column, row, width and height.
    at: [i64; 4],
    /// Everything else: `stock`, `card`, options.
    #[serde(flatten)]
    rest: Table,
}

/// The one field every version has.
#[derive(Debug, Deserialize)]
struct Head {
    /// The file's version.
    version: i64,
}

impl LayoutFile {
    /// A file holding `layout` and nothing else.
    #[must_use]
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            kept: Kept::default(),
        }
    }

    /// Where each card is.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The same file with its cards at `layout`'s places. What was kept
    /// for a card is kept while the card is placed.
    #[must_use]
    pub fn with_layout(&self, layout: Layout) -> Self {
        Self {
            layout,
            kept: self.kept.clone(),
        }
    }

    /// Everything the file said about a card this build cannot show but
    /// its place, to say what it was.
    #[must_use]
    pub fn unknown(&self, card: Unknown) -> Option<&Table> {
        self.kept.unknown.get(card.0 as usize)
    }

    /// Reads a layout file's text.
    ///
    /// # Errors
    ///
    /// [`ReadError::Newer`] for a file of a later version, and
    /// [`ReadError::Unreadable`] for one that isn't a layout file.
    pub fn parse(text: &str) -> Result<Self, ReadError> {
        let unreadable = |error: &toml::de::Error| ReadError::Unreadable {
            line: error
                .span()
                .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1),
            message: error.message().to_owned(),
        };
        let version = toml::from_str::<Head>(text)
            .map_err(|error| unreadable(&error))?
            .version;
        if version > VERSION {
            return Err(ReadError::Newer { version });
        }
        let steps = usize::try_from(version - 1)
            .ok()
            .and_then(|from| MIGRATIONS.get(from..))
            .ok_or_else(|| ReadError::Unreadable {
                line: None,
                message: format!("{version} is not a layout version"),
            })?;
        let file = if steps.is_empty() {
            toml::from_str::<FileV1>(text).map_err(|error| unreadable(&error))?
        } else {
            let table = text.parse::<Table>().map_err(|error| unreadable(&error))?;
            let table = steps.iter().fold(table, |table, step| step(table));
            Value::Table(table)
                .try_into::<FileV1>()
                .map_err(|error| unreadable(&error))?
        };
        Ok(Self::from_v1(file))
    }

    /// The layout and what is kept, from a file of this version.
    fn from_v1(file: FileV1) -> Self {
        let mut rest = file.rest;
        rest.remove("version");
        rest.remove("columns");
        let mut kept = Kept {
            top: rest,
            cards: file.card,
            ..Kept::default()
        };
        let mut places = Vec::with_capacity(file.place.len());
        let mut stock_placed = Vec::with_capacity(file.place.len());
        for PlaceV1 { at, rest } in file.place {
            let [column, row, width, height] = at.map(cells);
            let at = Rect::fitting(column, row, width, height);
            let stock = rest.get("stock").and_then(Value::as_str);
            match stock.and_then(StockCard::from_id) {
                Some(card) if !stock_placed.contains(&card) => {
                    let mut options = rest;
                    options.remove("stock");
                    if !options.is_empty() {
                        kept.stock.push((card, options));
                    }
                    stock_placed.push(card);
                    places.push(Place::new(CardRef::Stock(card), at));
                }
                // The same stock card placed again: one place is kept.
                Some(_) => {}
                None => {
                    let number = u32::try_from(kept.unknown.len()).unwrap_or(u32::MAX);
                    kept.unknown.push(rest);
                    places.push(Place::new(CardRef::Unknown(Unknown(number)), at));
                }
            }
        }
        Self {
            layout: Layout::repaired(places),
            kept,
        }
    }

    /// The file's text, in this version.
    ///
    /// Each field of the file and of a place is one `key = value` line, a
    /// table in it written inline, as a hand-written file would be. The
    /// `[[card]]` definitions are written as tables.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = String::from(HEADER);
        let mut top = Table::new();
        top.insert("version".into(), Value::Integer(VERSION));
        top.insert("columns".into(), Value::Integer(COLUMNS.into()));
        top.extend(self.kept.top.clone());
        write_fields(&mut text, &top);
        for place in self.layout.places() {
            text.push_str("\n[[place]]\n");
            write_fields(&mut text, &self.place_fields(place));
        }
        if !self.kept.cards.is_empty() {
            let cards = self.kept.cards.iter().cloned().map(Value::Table);
            let mut definitions = Table::new();
            definitions.insert("card".into(), Value::Array(cards.collect()));
            // An array of tables always writes.
            text.push('\n');
            text.push_str(&toml::to_string(&definitions).unwrap_or_default());
        }
        text
    }

    /// The fields `place` is written with: what it is, where, then the
    /// rest kept for it.
    fn place_fields(&self, place: &Place) -> Table {
        let at = place.at;
        let at = [at.column(), at.row(), at.width(), at.height()];
        let at = Value::Array(at.map(|cells| Value::Integer(cells.into())).into());
        let mut fields = Table::new();
        match place.card {
            CardRef::Stock(card) => {
                fields.insert("stock".into(), Value::String(card.id().into()));
                fields.insert("at".into(), at);
                let options = self.kept.stock.iter().find(|(kept, _)| *kept == card);
                if let Some((_, options)) = options {
                    fields.extend(options.clone());
                }
            }
            CardRef::Unknown(card) => {
                let mut kept = self.unknown(card).into_iter().flatten();
                let copy = |(key, value): (&String, &Value)| (key.clone(), value.clone());
                fields.extend(kept.next().map(copy));
                fields.insert("at".into(), at);
                fields.extend(kept.map(copy));
            }
        }
        fields
    }

    /// Reads the layout file at `path`. One that cannot be read is moved
    /// aside to `<path>.unreadable`, replacing any moved there before.
    #[must_use]
    pub fn read(path: &Path) -> Read {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Read::Missing,
            Err(error) => {
                return Read::Unreadable {
                    line: None,
                    message: error.to_string(),
                    moved_to: None,
                };
            }
        };
        match Self::parse(&text) {
            Ok(file) => Read::Read(file),
            Err(ReadError::Newer { version }) => Read::Newer { version },
            Err(ReadError::Unreadable { line, message }) => {
                let aside = beside(path, "unreadable");
                let moved_to = std::fs::rename(path, &aside).is_ok().then_some(aside);
                Read::Unreadable {
                    line,
                    message,
                    moved_to,
                }
            }
        }
    }

    /// Writes it to `path`, replacing what was there in one step.
    ///
    /// # Errors
    ///
    /// [`SaveError::Write`] when the directory, the new file or the rename
    /// fails.
    pub fn write(&self, path: &Path) -> Result<(), SaveError> {
        write_atomically(path, &self.to_text()).map_err(|source| SaveError::Write {
            path: path.to_owned(),
            source,
        })
    }
}

/// Copies the layout file at `path` to `<path>.before-reset`, replacing
/// any copy made before, ahead of **Reset layout**. Without a file there
/// is nothing to keep.
///
/// # Errors
///
/// [`SaveError::Write`] when the file is there but could not be copied.
pub fn keep_before_reset(path: &Path) -> Result<(), SaveError> {
    let copy = beside(path, "before-reset");
    match std::fs::copy(path, &copy) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SaveError::Write { path: copy, source }),
    }
}

/// Where this user's layout is kept: `layout.toml` beside the settings
/// file, in `$XDG_CONFIG_HOME/rinchmon` or `~/.config/rinchmon`.
#[must_use]
pub fn file() -> Option<PathBuf> {
    crate::settings::file().map(|settings| settings.with_file_name("layout.toml"))
}

/// Writes each of `fields` as a `key = value` line, its value inline.
fn write_fields(text: &mut String, fields: &Table) {
    for (key, value) in fields {
        let bare = !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if bare {
            text.push_str(key);
        } else {
            text.push_str(&Value::String(key.clone()).to_string());
        }
        text.push_str(" = ");
        text.push_str(&value.to_string());
        text.push('\n');
    }
}

/// `path` with `.suffix` added to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// A file's count of cells, clamped to what a [`Rect`] can hold.
fn cells(count: i64) -> u32 {
    u32::try_from(count.max(0)).unwrap_or(u32::MAX)
}
