//! A hand-edited layout file keeps what the user wrote when a new layout
//! is saved in it: only the lines of what changed change.

use super::file::LayoutFile;
use super::{CardRef, Layout, Place, Rect, StockCard};

/// A file as someone might write it by hand: comments of every kind, hex
/// numbers, odd spacing, blank lines, a multi-line array, a literal
/// string and a card of a later build.
const HAND: &str = "\
# My layout. I keep Load big.
version   =   1
columns=0xC   # twelve, in hex

  # the strip along the top
[[place]]
stock=\"glance\"
at = [ 0x0, 0, 12 , 2 ]   # full width


[[place]]   # the big one
  stock = 'load'
  at = [0,2,  8,9]
  options = { detail = \"advanced\" }   # keep

[[place]]
stock = \"memory\"
at = [
  0,   # column
  11,  # row
  8,
  9,
]

# a card from a later build
[[place]]
card = \"each-fan\"
at = [8, 2, 4, 5]

# the end
";

fn parse(text: &str) -> LayoutFile {
    LayoutFile::parse(text).unwrap_or_else(|error| panic!("{error:?}\n{text}"))
}

fn rect(column: u32, row: u32, width: u32, height: u32) -> Rect {
    Rect::new(column, row, width, height).expect("on the grid")
}

/// `file`'s layout with the card at `index` at `at`.
fn moved(file: &LayoutFile, index: usize, at: Rect) -> Layout {
    let mut places: Vec<Place> = file.layout().places().to_vec();
    places[index].at = at;
    Layout::repaired(places)
}

/// The lines that differ between `before` and `after`, which have as
/// many lines.
fn changed_lines<'a>(before: &'a str, after: &'a str) -> Vec<(&'a str, &'a str)> {
    assert_eq!(
        before.lines().count(),
        after.lines().count(),
        "lines added or removed:\n{after}"
    );
    before
        .lines()
        .zip(after.lines())
        .filter(|(was, now)| was != now)
        .collect()
}

#[test]
fn a_hand_formatted_file_is_written_back_with_nothing_lost() {
    let file = parse(HAND);
    let at = |place: &Place| place.at;
    let places: Vec<Rect> = file.layout().places().iter().map(at).collect();
    assert_eq!(
        places,
        [
            rect(0, 0, 12, 2),
            rect(0, 2, 8, 9),
            rect(0, 11, 8, 9),
            rect(8, 2, 4, 5)
        ]
    );
    assert_eq!(file.to_text(), HAND);
    // Saved with the layout it has, nothing changes either.
    let same = file.with_layout(file.layout().clone());
    assert_eq!(same.to_text(), HAND);
    assert_eq!(parse(&same.to_text()), file);
}

#[test]
fn moving_one_card_changes_only_that_cards_lines() {
    let file = parse(HAND);
    // Memory down a row: its multi-line `at` changes in the one number.
    let down = file.with_layout(moved(&file, 2, rect(0, 12, 8, 9)));
    let text = down.to_text();
    assert_eq!(
        changed_lines(HAND, &text),
        [("  11,  # row", "  12,  # row")]
    );
    assert_eq!(parse(&text), down);

    // Glance narrower: the hex, the spaces and the comment stay.
    let narrow = file.with_layout(moved(&file, 0, rect(0, 0, 10, 2)));
    assert_eq!(
        changed_lines(HAND, &narrow.to_text()),
        [(
            "at = [ 0x0, 0, 12 , 2 ]   # full width",
            "at = [ 0x0, 0, 10 , 2 ]   # full width"
        )]
    );

    // A card this build cannot show is moved as a stock card is.
    let fan = file.with_layout(moved(&file, 3, rect(8, 6, 4, 5)));
    assert_eq!(
        changed_lines(HAND, &fan.to_text()),
        [("at = [8, 2, 4, 5]", "at = [8, 6, 4, 5]")]
    );
}

#[test]
fn a_card_added_comes_after_the_others_and_one_removed_takes_its_table() {
    let file = parse(HAND);
    let mut places: Vec<Place> = file.layout().places()[1..].to_vec();
    places.push(Place::new(
        CardRef::Stock(StockCard::Network),
        rect(8, 7, 4, 3),
    ));
    let changed = file.with_layout(Layout::repaired(places));
    // Glance's table goes from the blank line and comment above it to
    // its last line; the blank lines after it are the next table's.
    let glance = "
  # the strip along the top
[[place]]
stock=\"glance\"
at = [ 0x0, 0, 12 , 2 ]   # full width
";
    let network = "at = [8, 2, 4, 5]

[[place]]
stock = \"network\"
at = [8, 7, 4, 3]
";
    let expected = HAND
        .replace(glance, "")
        .replace("at = [8, 2, 4, 5]\n", network);
    assert_eq!(changed.to_text(), expected);
    assert_eq!(parse(&expected), changed);
}

#[test]
fn places_in_an_inline_array_are_changed_where_they_are() {
    let text = "version = 1
place = [
  { stock = \"load\", at = [0, 0, 8, 9] },     # big
  { stock = \"memory\", at = [0, 9, 8, 9] },
]
";
    let file = parse(text);
    assert_eq!(file.to_text(), text);
    let down = file.with_layout(moved(&file, 1, rect(0, 10, 8, 9)));
    assert_eq!(
        changed_lines(text, &down.to_text()),
        [(
            "  { stock = \"memory\", at = [0, 9, 8, 9] },",
            "  { stock = \"memory\", at = [0, 10, 8, 9] },"
        )]
    );
    let mut places = file.layout().places().to_vec();
    places.push(Place::new(
        CardRef::Stock(StockCard::Disks),
        rect(8, 0, 4, 6),
    ));
    let added = parse(&file.with_layout(Layout::repaired(places.clone())).to_text());
    assert_eq!(added.layout().places(), places);
}

#[test]
fn a_place_mended_on_reading_is_mended_in_the_file() {
    // Past the grid's right edge: moved in to fit.
    let text =
        "version = 1\ncolumns = 10\n[[place]]\nstock = \"network\"\nat = [10, 0, 9, 3] # wide\n";
    let file = parse(text);
    assert_eq!(
        file.to_text(),
        "version = 1\ncolumns = 12\n[[place]]\nstock = \"network\"\nat = [3, 0, 9, 3] # wide\n"
    );
}
