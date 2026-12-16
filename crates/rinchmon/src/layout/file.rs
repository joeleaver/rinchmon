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
//! The file is kept as the document it was read as, and a new layout is
//! made in it by changing only what changed: the numbers of a place's
//! `at` that moved, a new card's place added after the others, a removed
//! card's place taken out (with the comments above it). Every other byte
//! stays as the user wrote it: comments, spacing, blank lines, the way a
//! number is written (a number that changes is written in decimal), the
//! order of everything. Places a file lists inline, `place = [{ .. }]`,
//! are changed where they are. A file written from nothing
//! ([`LayoutFile::new`]) has a short comment at the top, then one table a
//! card, as above.
//!
//! Saving writes a new file and renames it over the old, as the settings
//! are saved, so a crash never leaves half a file.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use toml_edit::{Document, DocumentMut, TableLike, value};

use super::file_document::{self, Tables, unreadable};
use super::{COLUMNS, CardRef, Layout, Place, Unknown};
pub use crate::settings::SaveError;
use crate::settings::write_atomically;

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
/// same.
#[derive(Debug, Clone)]
pub struct LayoutFile {
    /// Where each card is.
    layout: Layout,
    /// The file as it is written: what was read, with `layout` made in
    /// it.
    document: DocumentMut,
    /// What each of the document's places holds.
    tables: Tables,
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

impl LayoutFile {
    /// A file holding `layout` and nothing else. A card in it this build
    /// cannot show is left out: there is nothing to write for it.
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
                    || self.tables.contains(&Some(place.card)))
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
        let card = Some(CardRef::Unknown(card));
        let index = self.tables.iter().position(|held| *held == card)?;
        file_document::place(self.document.as_table(), index)
    }

    /// Reads a layout file's text.
    ///
    /// # Errors
    ///
    /// [`ReadError::Newer`] for a file of a later version, and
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
        let steps = usize::try_from(version - 1)
            .ok()
            .and_then(|from| MIGRATIONS.get(from..))
            .ok_or_else(|| unreadable(text, None, format!("{version} is not a layout version")))?;
        let (mut document, (layout, mut tables)) = if steps.is_empty() {
            // Read before the spans are let go, to say on which line a
            // place is wrong.
            let places = file_document::read(read.as_table(), text)?;
            (read.into_mut(), places)
        } else {
            let mut document = read.into_mut();
            for step in steps {
                step(&mut document);
            }
            let places = file_document::read(document.as_table(), text)?;
            (document, places)
        };
        // What was mended is mended in the file too.
        file_document::sync(&mut document, &mut tables, &layout);
        Ok(Self {
            layout,
            document,
            tables,
        })
    }

    /// The file's text.
    #[must_use]
    pub fn to_text(&self) -> String {
        self.document.to_string()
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

/// `path` with `.suffix` added to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}
