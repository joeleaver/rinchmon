//! A card's place on the grid, in whole cells.

/// How many columns the grid has.
pub const COLUMNS: u32 = 12;

/// The furthest down a card may start, and the tallest it may be, as a
/// layout is read or a card is moved. They keep every sum the placement
/// rules make far inside a `u32`, whatever a hand-edited file or a drag
/// says; no layout people make comes near them. A card pushed down to make
/// room may start past `MAX_ROW`, by no more than the heights of the cards
/// above it.
pub const MAX_ROW: u32 = 4096;
/// See [`MAX_ROW`].
pub const MAX_HEIGHT: u32 = 256;

/// A size in cells: columns wide, rows tall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Size {
    /// Columns.
    pub width: u32,
    /// Rows.
    pub height: u32,
}

impl Size {
    /// A size of `width` columns and `height` rows.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// A rectangle of cells: `width` columns from `column`, `height` rows from
/// `row`, counted from 0 at the top left.
///
/// It always holds at least one cell and fits the grid's columns:
/// `column + width <= COLUMNS`. Rows have no end; the grid is as tall as
/// its lowest card reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    column: u32,
    row: u32,
    width: u32,
    height: u32,
}

impl Rect {
    /// The rectangle `width` × `height` with its top left at `column`,
    /// `row`, or `None` when it holds no cell or reaches past the columns.
    #[must_use]
    pub const fn new(column: u32, row: u32, width: u32, height: u32) -> Option<Self> {
        if width >= 1 && height >= 1 && column <= COLUMNS && width <= COLUMNS - column {
            Some(Self {
                column,
                row,
                width,
                height,
            })
        } else {
            None
        }
    }

    /// The rectangle nearest `width` × `height` at `column`, `row` that
    /// fits the grid and the limits a layout is read with: a width of 0
    /// or past the grid is the most that fits, a column past the grid the
    /// last that fits, and a row or height past [`MAX_ROW`] or
    /// [`MAX_HEIGHT`] that limit.
    #[must_use]
    pub fn fitting(column: u32, row: u32, width: u32, height: u32) -> Self {
        let width = if width == 0 {
            COLUMNS
        } else {
            width.min(COLUMNS)
        };
        Self {
            column: column.min(COLUMNS - width),
            row: row.min(MAX_ROW),
            width,
            height: height.clamp(1, MAX_HEIGHT),
        }
    }

    /// The first column.
    #[must_use]
    pub const fn column(self) -> u32 {
        self.column
    }

    /// The first row.
    #[must_use]
    pub const fn row(self) -> u32 {
        self.row
    }

    /// How many columns wide.
    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    /// How many rows tall.
    #[must_use]
    pub const fn height(self) -> u32 {
        self.height
    }

    /// Its size.
    #[must_use]
    pub const fn size(self) -> Size {
        Size::new(self.width, self.height)
    }

    /// The grid line just right of it: its column plus its width.
    #[must_use]
    pub const fn right(self) -> u32 {
        self.column + self.width
    }

    /// The grid line just below it: its row plus its height.
    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.row.saturating_add(self.height)
    }

    /// Whether the two share a cell.
    #[must_use]
    pub const fn overlaps(self, other: Self) -> bool {
        self.columns_overlap(other) && self.rows_overlap(other)
    }

    /// Whether the two share a column.
    #[must_use]
    pub const fn columns_overlap(self, other: Self) -> bool {
        self.column < other.right() && other.column < self.right()
    }

    /// Whether the two share a row.
    #[must_use]
    pub const fn rows_overlap(self, other: Self) -> bool {
        self.row < other.bottom() && other.row < self.bottom()
    }

    /// The same size with its top left at `column`, `row`, moved left as
    /// far as it must be to fit the columns and up to [`MAX_ROW`] from
    /// below it.
    #[must_use]
    pub fn at(self, column: u32, row: u32) -> Self {
        Self {
            column: column.min(COLUMNS - self.width),
            row: row.min(MAX_ROW),
            ..self
        }
    }

    /// The same columns and height, starting at `row`.
    #[must_use]
    pub const fn with_row(self, row: u32) -> Self {
        Self { row, ..self }
    }

    /// The same rows, across the columns from `left` to the line `right`.
    /// `left < right <= COLUMNS`, which the callers' clamps hold.
    pub(super) const fn with_columns(self, left: u32, right: u32) -> Self {
        Self {
            column: left,
            width: right - left,
            ..self
        }
    }

    /// The same columns and top, down to the line `bottom`; `bottom > row`.
    pub(super) const fn with_bottom(self, bottom: u32) -> Self {
        Self {
            height: bottom - self.row,
            ..self
        }
    }
}
