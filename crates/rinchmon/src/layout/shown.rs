//! What the window shows for what reading the layout file found: the file's
//! layout, or the default with a one-line notice saying why.

use super::{COLUMNS, Layout, LayoutFile, Read};

impl Read {
    /// The layout to show for what was read, and the one-line notice to
    /// show with it: the default layout, with a notice, when the file is
    /// from a later rinchmon or could not be read.
    #[must_use]
    pub fn shown(self) -> (LayoutFile, Option<String>) {
        let standard = || LayoutFile::new(Layout::standard());
        match self {
            Self::Missing => (standard(), None),
            Self::Read(file) => (*file, None),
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
