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
//!   kept as a card this build cannot show, as below.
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
//!   So is one whose grid isn't 12 columns wide ([`Read::Columns`]), which
//!   is left as it is, as a later version's is: no step brings it to 12.
//!
//! The file is kept as the document it was read as, and a new layout is
//! made in it by changing only what changed: the numbers of a place's
//! `at` that moved, a new card's place added after the others, a removed
//! card's place taken out (with the comment lines directly above it).
//! Every other byte
//! stays as the user wrote it: comments, spacing, blank lines, the way a
//! number is written (a number that changes is written in decimal), the
//! order of everything. Places a file lists inline, `place = [{ .. }]`,
//! are changed where they are. A file written from nothing
//! ([`LayoutFile::new`]) has a short comment at the top, then one table a
//! card, as above.
//!
//! Saving writes a new file and renames it over the old, as the settings
//! are saved, so a crash never leaves half a file. It first checks that
//! the file still holds what it was read as: one changed by hand while
//! rinchmon ran is not overwritten unless the caller says so
//! ([`Saved::ChangedOnDisk`], [`LayoutFile::write_anyway`]).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use toml_edit::{Document, DocumentMut, TableLike, value};

use super::file_document::{self, Tables, unreadable};
use super::{COLUMNS, CardRef, Layout, Place, Unknown};
use crate::atomic_write::write_atomically;
pub use crate::settings::SaveError;

/// The file format's version: raised only when a reader of an earlier
/// version would misread a file of the new one.
pub const VERSION: i64 = 1;

/// The steps from each earlier version to the next, on the file's
/// document: the first takes version 1 to version 2, and so on. Each
/// changes only what the versions differ in, and is tested on a file
/// captured in the version it reads.
const MIGRATIONS: [fn(&mut DocumentMut); 0] = [];

/// The lines a file written from nothing starts with.
const HEADER: &str = "\
# rinchmon's overview layout, written by rinchmon when it is changed.
# Each [[place]] is a card: `at = [column, row, width, height]`, in cells
# of a grid `columns` wide, counted from 0 at the top left.

";

/// A layout, and the file's document it is kept in.
///
/// Two are equal when their layouts are and their files' text is the
/// same, whatever the files on disk hold.
#[derive(Debug, Clone)]
pub struct LayoutFile {
    /// Where each card is.
    layout: Layout,
    /// The file as it is written: what was read, with `layout` made in
    /// it.
    document: DocumentMut,
    /// What each of the document's places holds.
    tables: Tables,
    /// What the file on disk held when this was read from it, or when it
    /// last wrote it; `None` when there was no file. A save that finds
    /// anything else there finds a file someone else changed.
    ///
    /// The whole text, not its modification time and length: those miss
    /// an edit of the same length within the file system's clock tick,
    /// such as one digit of an `at` changed, and the file is a few
    /// kilobytes. Shared between the copies [`LayoutFile::with_layout`]
    /// makes.
    on_disk: Option<Arc<str>>,
}

impl PartialEq for LayoutFile {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout
            && self.tables == other.tables
            && self.document.to_string() == other.document.to_string()
    }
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
    /// Its grid isn't [`COLUMNS`] wide, and no step brings it to that.
    #[error("this layout's grid is {columns} columns wide; rinchmon's is 12")]
    Columns {
        /// The file's `columns`.
        columns: i64,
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
    /// The file's grid isn't [`COLUMNS`] wide: another number of columns
    /// is for a later rinchmon, or a hand edit, and there is no step from
    /// it to this build's grid. It is left as it is, as a later version's
    /// is, and isn't overwritten unless the user confirms replacing it.
    Columns {
        /// The file's `columns`.
        columns: i64,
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

/// What a save did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Saved {
    /// The file holds the layout.
    Written,
    /// The file was not written: it no longer holds what it was read as,
    /// so someone changed it, or made or removed it, since. It is as they
    /// left it. [`LayoutFile::write_anyway`] replaces it.
    ChangedOnDisk,
}

impl Read {
    /// The layout to show for what was read, and the one-line notice to
    /// show with it: the default layout, with a notice, when the file is
    /// from a later rinchmon or could not be read.
    #[must_use]
    pub fn shown(self) -> (LayoutFile, Option<String>) {
        let standard = || LayoutFile::new(Layout::standard());
        match self {
            Self::Missing => (standard(), None),
            Self::Read(file) => (file, None),
            Self::Newer { .. } => (
                standard(),
                Some(
                    "This layout is from a newer rinchmon: the default is shown, \
                     and the file is left as it is."
                        .to_owned(),
                ),
            ),
            Self::Columns { columns } => (
                standard(),
                Some(format!(
                    "This layout is {columns} columns wide, and this rinchmon's grid is \
                     {COLUMNS}: the default is shown, and the file is left as it is."
                )),
            ),
            Self::Unreadable {
                line,
                message,
                moved_to,
            } => {
                let at = line
                    .map(|line| format!(" at line {line}"))
                    .unwrap_or_default();
                let moved = moved_to
                    .map(|path| format!(" It was moved to {}.", path.display()))
                    .unwrap_or_default();
                (
                    standard(),
                    Some(format!(
                        "The layout file could not be read{at} ({message}): the default is shown.{moved}"
                    )),
                )
            }
        }
    }
}

impl LayoutFile {
    /// A file holding `layout` and nothing else, for where there is no
    /// file yet. A card in it this build cannot show is left out: there is
    /// nothing to write for it.
    #[must_use]
    pub fn new(layout: Layout) -> Self {
        let mut document = DocumentMut::new();
        document.decor_mut().set_prefix(HEADER);
        document.insert("version", value(VERSION));
        document.insert("columns", value(i64::from(COLUMNS)));
        Self {
            layout: Layout::from_places(Vec::new()),
            document,
            tables: Tables::new(),
            on_disk: None,
        }
        .with_layout(layout)
    }

    /// Where each card is.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The same file with its cards at `layout`'s places: a moved card's
    /// `at` changed, a new card's place added after the others, a removed
    /// card's place taken out, and nothing else changed. What the file
    /// says of a card is kept while the card is placed.
    ///
    /// A card of `layout` this build cannot show is kept only if it is one
    /// of this file's ([`CardRef::Unknown`] numbers a file's own), and a
    /// card placed twice only where it is first: the file has nothing to
    /// write for the rest.
    #[must_use]
    pub fn with_layout(&self, layout: Layout) -> Self {
        let mut document = self.document.clone();
        let mut tables = self.tables.clone();
        let layout = self.writable(layout);
        file_document::sync(&mut document, &mut tables, &layout);
        Self {
            layout,
            document,
            tables,
            on_disk: self.on_disk.clone(),
        }
    }

    /// `layout` without the places this file cannot write.
    fn writable(&self, layout: Layout) -> Layout {
        let mut seen = Vec::with_capacity(layout.places().len());
        let places: Vec<Place> = layout
            .places()
            .iter()
            .filter(|place| {
                let new = !seen.contains(&place.card);
                seen.push(place.card);
                new && (matches!(place.card, CardRef::Stock(_))
                    || self.tables.contains(&place.card))
            })
            .copied()
            .collect();
        if places.len() == layout.places().len() {
            layout
        } else {
            Layout::from_places(places)
        }
    }

    /// The table the file places a card this build cannot show with,
    /// which says what the card is.
    #[must_use]
    pub fn unknown(&self, card: Unknown) -> Option<&dyn TableLike> {
        let card = CardRef::Unknown(card);
        let index = self.tables.iter().position(|held| *held == card)?;
        file_document::place(self.document.as_table(), index)
    }

    /// Reads a layout file's text, as if read from a file that holds it.
    ///
    /// # Errors
    ///
    /// [`ReadError::Newer`] for a file of a later version,
    /// [`ReadError::Columns`] for one whose grid isn't this build's, and
    /// [`ReadError::Unreadable`] for one that isn't a layout file.
    pub fn parse(text: &str) -> Result<Self, ReadError> {
        let read = Document::parse(text)
            .map_err(|error| unreadable(text, error.span(), error.message()))?;
        let version = match read.get("version") {
            Some(item) => item
                .as_integer()
                .ok_or_else(|| unreadable(text, item.span(), "`version` is a whole number"))?,
            None => return Err(unreadable(text, None, "the file has no `version`")),
        };
        if version > VERSION {
            return Err(ReadError::Newer { version });
        }
        let steps = version
            .checked_sub(1)
            .and_then(|from| usize::try_from(from).ok())
            .and_then(|from| MIGRATIONS.get(from..))
            .ok_or_else(|| unreadable(text, None, format!("{version} is not a layout version")))?;
        let (mut document, (layout, mut tables)) = if steps.is_empty() {
            // Read before the spans are let go, to say on which line a
            // place is wrong.
            columns(read.as_table(), text)?;
            let places = file_document::read(read.as_table(), text)?;
            (read.into_mut(), places)
        } else {
            let mut document = read.into_mut();
            for step in steps {
                step(&mut document);
            }
            columns(document.as_table(), text)?;
            let places = file_document::read(document.as_table(), text)?;
            (document, places)
        };
        // What was mended is mended in the file too.
        file_document::sync(&mut document, &mut tables, &layout);
        Ok(Self {
            layout,
            document,
            tables,
            on_disk: Some(text.into()),
        })
    }

    /// The file's text.
    #[must_use]
    pub fn to_text(&self) -> String {
        self.document.to_string()
    }

    /// Reads the layout file at `path`. One that cannot be read, its text
    /// not UTF-8 or not a layout, is moved aside to `<path>.unreadable`,
    /// replacing any moved there before.
    #[must_use]
    pub fn read(path: &Path) -> Read {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Read::Missing,
            Err(error) => {
                return Read::Unreadable {
                    line: None,
                    message: error.to_string(),
                    moved_to: None,
                };
            }
        };
        let parsed = String::from_utf8(bytes)
            .map_err(|error| ReadError::Unreadable {
                line: None,
                message: format!("the file isn't UTF-8 text: {}", error.utf8_error()),
            })
            .and_then(|text| Self::parse(&text));
        match parsed {
            Ok(file) => Read::Read(file),
            Err(ReadError::Newer { version }) => Read::Newer { version },
            Err(ReadError::Columns { columns }) => Read::Columns { columns },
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

    /// Writes it to `path`, replacing what was there in one step, when
    /// `path` still holds what this was read from, or last wrote: nothing,
    /// for a file made with [`LayoutFile::new`]. When it holds anything
    /// else, it is left as it is and the save says so.
    ///
    /// Someone could still change the file between the check and the
    /// write; that is a moment, not the whole time the window is open.
    ///
    /// # Errors
    ///
    /// [`SaveError::Write`] when the file there could not be read to
    /// check it, and what [`LayoutFile::write_anyway`] returns.
    pub fn write(&mut self, path: &Path) -> Result<Saved, SaveError> {
        let held = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(source) => {
                return Err(SaveError::Write {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        if held.as_deref() != self.on_disk.as_deref().map(str::as_bytes) {
            return Ok(Saved::ChangedOnDisk);
        }
        self.write_anyway(path)?;
        Ok(Saved::Written)
    }

    /// Writes it to `path`, replacing whatever is there in one step.
    ///
    /// # Errors
    ///
    /// [`SaveError::Write`] when the directory, the new file or the rename
    /// fails.
    pub fn write_anyway(&mut self, path: &Path) -> Result<(), SaveError> {
        let text = self.to_text();
        write_atomically(path, &text).map_err(|source| SaveError::Write {
            path: path.to_owned(),
            source,
        })?;
        self.on_disk = Some(text.into());
        Ok(())
    }
}

/// Checks the grid of the document whose root is `root`, parsed from
/// `text`, is this build's: a file without `columns` is.
fn columns(root: &toml_edit::Table, text: &str) -> Result<(), ReadError> {
    let Some(item) = root.get("columns") else {
        return Ok(());
    };
    let columns = item
        .as_integer()
        .ok_or_else(|| unreadable(text, item.span(), "`columns` is a whole number"))?;
    if columns == i64::from(COLUMNS) {
        Ok(())
    } else {
        Err(ReadError::Columns { columns })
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
    crate::settings::file().as_deref().map(beside_settings)
}

/// Where the layout is kept for the settings file at `settings`:
/// `layout.toml` in the same directory.
#[must_use]
pub fn beside_settings(settings: &Path) -> PathBuf {
    settings.with_file_name("layout.toml")
}

/// `path` with `.suffix` added to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}
