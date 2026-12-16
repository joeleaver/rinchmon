//! The `[[place]]` tables of a layout file's document: read into a
//! [`Layout`], and brought in line with a changed one by editing only what
//! changed, so every other byte of the file stays as it was.

use std::ops::Range;

use toml_edit::{
    Array, ArrayOfTables, Decor, DocumentMut, InlineTable, Item, RawString, Table, TableLike, Value,
};

use super::file::{ReadError, VERSION};
use super::{COLUMNS, CardRef, Layout, Place, Rect, StockCard, Unknown};

/// What each place of a document holds, in the document's order.
pub(super) type Tables = Vec<CardRef>;

/// The key the places are under.
const PLACE: &str = "place";

/// Reads the places of the document whose root is `root`, parsed from
/// `text`: the layout they make, mended as [`Layout::repaired`] mends
/// one, and what each of them holds.
///
/// A place for a stock card placed before it in the file is read as a
/// card this build cannot show ([`CardRef::Unknown`]): a layout has a card
/// once, but the place is the user's, so it is kept as it was written.
///
/// The places are `[[place]]` tables, or inline tables in a `place`
/// array as a hand-written file may have them.
pub(super) fn read(root: &Table, text: &str) -> Result<(Layout, Tables), ReadError> {
    let entries: Vec<(&dyn TableLike, Option<Range<usize>>)> = match root.get(PLACE) {
        None => Vec::new(),
        Some(Item::ArrayOfTables(tables)) => tables
            .iter()
            .map(|table| -> (&dyn TableLike, _) { (table, table.span()) })
            .collect(),
        Some(Item::Value(Value::Array(array))) => array
            .iter()
            .map(|value| match value {
                Value::InlineTable(table) => {
                    let like: &dyn TableLike = table;
                    Ok((like, table.span()))
                }
                other => Err(unreadable(text, other.span(), "a place is a table")),
            })
            .collect::<Result<_, _>>()?,
        Some(other) => {
            return Err(unreadable(
                text,
                other.span(),
                "`place` is a list of tables",
            ));
        }
    };
    let mut places = Vec::with_capacity(entries.len());
    let mut tables = Vec::with_capacity(entries.len());
    let mut unknown = 0_u32;
    for (table, span) in entries {
        let at = cells(table, span, text)?;
        let stock = table.get("stock").and_then(Item::as_str);
        let card = match stock.and_then(StockCard::from_id) {
            Some(card) if !tables.contains(&CardRef::Stock(card)) => CardRef::Stock(card),
            // Not a stock card, or one placed already.
            _ => {
                let card = CardRef::Unknown(Unknown(unknown));
                unknown = unknown.saturating_add(1);
                card
            }
        };
        places.push(Place::new(card, at));
        tables.push(card);
    }
    Ok((Layout::repaired(places), tables))
}

/// The place of `table`, from its `at`.
fn cells(table: &dyn TableLike, span: Option<Range<usize>>, text: &str) -> Result<Rect, ReadError> {
    let item = table.get("at");
    let cells = item
        .and_then(Item::as_array)
        .filter(|array| array.len() == 4)
        .and_then(|array| {
            let mut cells = [0; 4];
            for (cell, value) in cells.iter_mut().zip(array) {
                *cell = count(value.as_integer()?);
            }
            Some(cells)
        });
    let Some([column, row, width, height]) = cells else {
        return Err(unreadable(
            text,
            item.and_then(Item::span).or(span),
            "a place's `at` is four whole numbers: column, row, width, height",
        ));
    };
    Ok(Rect::fitting(column, row, width, height))
}

/// The table of the document's place `index`.
pub(super) fn place(root: &Table, index: usize) -> Option<&dyn TableLike> {
    match root.get(PLACE)? {
        Item::ArrayOfTables(tables) => tables.get(index).map(|table| -> &dyn TableLike { table }),
        Item::Value(Value::Array(array)) => array
            .get(index)?
            .as_inline_table()
            .map(|table| -> &dyn TableLike { table }),
        _ => None,
    }
}

/// Brings `document` in line with `layout`, every card of which is either
/// a stock card or one of `tables`: a place whose card has moved has its
/// `at` changed, one whose card is gone is removed, and a card the
/// document has no place for gets one after the others. The file's
/// `version` and `columns` say this version's. Nothing else is touched.
pub(super) fn sync(document: &mut DocumentMut, tables: &mut Tables, layout: &Layout) {
    set_integer(document, "version", VERSION);
    set_integer(document, "columns", COLUMNS.into());
    let placed = |card: CardRef| {
        let place = layout.places().iter().find(|place| place.card == card);
        place.map(|place| place.at)
    };
    for index in (0..tables.len()).rev() {
        if let Some(at) = placed(tables[index]) {
            // `read` took only places with an `at`.
            let item = place_mut(document, index).and_then(|table| table.get_mut("at"));
            if let Some(item) = item {
                set_at(item, at);
            }
        } else {
            remove_place(document, index);
            tables.remove(index);
        }
    }
    for place in layout.places() {
        if let CardRef::Stock(card) = place.card
            && !tables.contains(&place.card)
        {
            push_place(document, card, place.at);
            tables.push(place.card);
        }
    }
}

/// The table of place `index`, to change.
fn place_mut(document: &mut DocumentMut, index: usize) -> Option<&mut dyn TableLike> {
    match document.get_mut(PLACE)? {
        Item::ArrayOfTables(tables) => tables
            .get_mut(index)
            .map(|table| -> &mut dyn TableLike { table }),
        Item::Value(Value::Array(array)) => array
            .get_mut(index)?
            .as_inline_table_mut()
            .map(|table| -> &mut dyn TableLike { table }),
        _ => None,
    }
}

/// Removes place `index`.
///
/// The comment lines directly above its header go with it. A comment set
/// off from the header by a blank line may speak of more than this place,
/// as one above the first place may speak of them all: it is kept, above
/// the header that now follows, or at the end of the file when none does.
fn remove_place(document: &mut DocumentMut, index: usize) {
    let kept = match document.get_mut(PLACE) {
        Some(Item::ArrayOfTables(tables)) if index < tables.len() => {
            let kept = tables
                .get(index)
                .and_then(|table| Some((kept_comments(table.decor())?, table.position())));
            tables.remove(index);
            kept
        }
        Some(Item::Value(Value::Array(array))) if index < array.len() => {
            array.remove(index);
            None
        }
        _ => None,
    };
    let Some((kept, position)) = kept else {
        return;
    };
    let next = position.and_then(|after| {
        let mut next = None;
        next_header(document.as_table(), after, &mut next);
        next
    });
    if let Some(table) = next.and_then(|at| header_at(document.as_table_mut(), at)) {
        let decor = table.decor_mut();
        let below = prefix_text(decor).unwrap_or(DEFAULT_PREFIX).to_owned();
        decor.set_prefix(kept + &below);
    } else {
        let below = document.trailing().as_str().unwrap_or_default().to_owned();
        document.set_trailing(kept + &below);
    }
}

/// What `toml_edit` writes above a header that has no prefix of its own,
/// after the first.
const DEFAULT_PREFIX: &str = "\n";

/// What is kept of the lines above a header whose table is removed: all
/// but the comment lines directly above it, and the blank lines between
/// them and the rest. `None` when what is left holds no comment.
fn kept_comments(decor: &Decor) -> Option<String> {
    let prefix = prefix_text(decor)?;
    // The header's own indent, after the last line break.
    let mut lines: Vec<&str> = prefix
        .trim_end_matches([' ', '\t'])
        .split_inclusive('\n')
        .collect();
    let comment = |line: &&str| line.trim_start().starts_with('#');
    while lines.last().is_some_and(comment) {
        lines.pop();
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.iter().any(comment).then(|| lines.concat())
}

/// The text of `decor`'s prefix, when it has one.
fn prefix_text(decor: &Decor) -> Option<&str> {
    decor.prefix().and_then(RawString::as_str)
}

/// The first position after `after` of any header under `table`, into
/// `next` when it is before what is there.
fn next_header(table: &Table, after: isize, next: &mut Option<isize>) {
    let under = table.iter().flat_map(|(_, item)| -> Vec<&Table> {
        match item {
            Item::Table(table) => vec![table],
            Item::ArrayOfTables(tables) => tables.iter().collect(),
            _ => Vec::new(),
        }
    });
    for table in under {
        if let Some(at) = header_position(table)
            && at > after
            && next.is_none_or(|next| at < next)
        {
            *next = Some(at);
        }
        next_header(table, after, next);
    }
}

/// The table under `table` whose header is at `position`.
fn header_at(table: &mut Table, position: isize) -> Option<&mut Table> {
    for (_, item) in table.iter_mut() {
        let tables: Vec<&mut Table> = match item {
            Item::Table(table) => vec![table],
            Item::ArrayOfTables(tables) => tables.iter_mut().collect(),
            _ => continue,
        };
        for table in tables {
            if header_position(table) == Some(position) {
                return Some(table);
            }
            if let Some(found) = header_at(table, position) {
                return Some(found);
            }
        }
    }
    None
}

/// Where `table`'s header is in the document, when it has one written
/// there: an implicit or dotted table has none.
fn header_position(table: &Table) -> Option<isize> {
    (!table.is_implicit() && !table.is_dotted())
        .then(|| table.position())
        .flatten()
}

/// Adds a place for `card` at `at`, after the others.
fn push_place(document: &mut DocumentMut, card: StockCard, at: Rect) {
    let item = document
        .entry(PLACE)
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    match item {
        Item::Value(Value::Array(array)) => {
            let mut table = InlineTable::new();
            table.insert("stock", card.id().into());
            table.insert("at", at_value(at));
            array.push(table);
        }
        Item::ArrayOfTables(tables) => {
            let mut table = Table::new();
            table.insert("stock", Item::Value(card.id().into()));
            table.insert("at", Item::Value(at_value(at)));
            tables.push(table);
        }
        // `read` takes no other kind of `place`, and `new` writes none.
        _ => {}
    }
}

/// Sets the `at` in `item` to `at`, rewriting only the numbers that
/// changed, each where it was.
fn set_at(item: &mut Item, at: Rect) {
    let cells = at_cells(at);
    match item
        .as_array_mut()
        .filter(|array| array.len() == cells.len())
    {
        Some(array) => {
            for (index, cell) in cells.into_iter().enumerate() {
                let Some(old) = array.get(index) else {
                    continue;
                };
                if old.as_integer() != Some(cell) {
                    let new = decorated_like(Value::from(cell), old);
                    array.replace_formatted(index, new);
                }
            }
        }
        None => set_value(item, at_value(at)),
    }
}

/// Sets the integer at `key` to `to` when it is there and isn't already.
fn set_integer(root: &mut Table, key: &str, to: i64) {
    if let Some(item) = root.get_mut(key)
        && item.as_integer() != Some(to)
    {
        set_value(item, Value::from(to));
    }
}

/// Replaces the value in `item` with `value`, keeping the spaces and
/// comment around it.
fn set_value(item: &mut Item, value: Value) {
    let value = match item.as_value() {
        Some(old) => decorated_like(value, old),
        None => value,
    };
    *item = Item::Value(value);
}

/// `value`, with the spaces and comment around `old`.
fn decorated_like(mut value: Value, old: &Value) -> Value {
    old.decor().clone_into(value.decor_mut());
    value
}

/// `at` as a file writes it.
fn at_value(at: Rect) -> Value {
    Value::Array(at_cells(at).into_iter().collect::<Array>())
}

/// `at`'s column, row, width and height.
fn at_cells(at: Rect) -> [i64; 4] {
    [at.column(), at.row(), at.width(), at.height()].map(i64::from)
}

/// A file's count of cells, clamped to what a [`Rect`] can hold.
fn count(count: i64) -> u32 {
    u32::try_from(count.max(0)).unwrap_or(u32::MAX)
}

/// Why `text` is unreadable, at `span` when that is known.
pub(super) fn unreadable(
    text: &str,
    span: Option<Range<usize>>,
    message: impl Into<String>,
) -> ReadError {
    ReadError::Unreadable {
        line: span.map(|span| {
            let before = text.get(..span.start).unwrap_or(text);
            before.matches('\n').count() + 1
        }),
        message: message.into(),
    }
}
