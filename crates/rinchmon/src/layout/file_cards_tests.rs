//! A layout file's own cards: placed by `card = "<id>"`, kept as written,
//! and the ready-made ones added at the end.

use super::file::LayoutFile;
use super::{AddError, CardRef, Layout, Place, Rect};
use crate::card::ReadyMade;

fn parse(text: &str) -> LayoutFile {
    LayoutFile::parse(text).unwrap_or_else(|error| panic!("{error:?}\n{text}"))
}

/// What each place holds: a stock card's id, `card=<id>` for one of the
/// file's own, and `unknown` for one this build can't show.
fn held(file: &LayoutFile) -> Vec<String> {
    file.layout()
        .places()
        .iter()
        .map(|place| match place.card {
            CardRef::Stock(card) => card.id().to_owned(),
            CardRef::Custom(card) => format!("card={}", file.card(card).unwrap().id),
            CardRef::Unknown(_) => "unknown".to_owned(),
        })
        .collect()
}

const FANS: &str = "version = 1\ncolumns = 12\n\n\
[[place]]\ncard = \"fans\"\nat = [0, 0, 4, 4]\n\n\
[[place]]\ncard = \"fans\"\nat = [4, 0, 4, 4]\n\n\
[[place]]\ncard = \"nowhere\"\nat = [8, 0, 4, 4]\n\n\
[[card]]\nid = \"fans\"   # mine\ntitle = \"Fans\"\nmood = \"later\"\n";

#[test]
fn a_place_shows_the_card_its_id_names_once() {
    let file = parse(FANS);
    assert_eq!(held(&file), ["card=fans", "unknown", "unknown"]);
    assert_eq!(file.cards().len(), 1);
    assert_eq!(file.to_text(), FANS, "kept to the byte");
}

#[test]
fn a_card_whose_place_is_removed_keeps_its_definition() {
    let file = parse(FANS);
    let layout = Layout::repaired(file.layout().places()[1..].iter().copied());
    let text = file.with_layout(layout).to_text();
    assert!(
        !text.contains("card = \"fans\"\nat = [0, 0, 4, 4]"),
        "{text}"
    );
    assert!(
        text.contains("[[card]]\nid = \"fans\"   # mine\ntitle = \"Fans\"\nmood = \"later\"\n"),
        "{text}"
    );
}

#[test]
fn a_ready_made_card_is_added_as_the_users_own_and_placed() {
    let file = parse(FANS);
    let (added, card) = file.with_ready_made(ReadyMade::EachDisk).unwrap();
    assert!(added.to_text().starts_with(FANS), "the user's bytes stay");
    let CardRef::Custom(custom) = card else {
        panic!("a custom card: {card:?}");
    };
    assert_eq!(added.card(custom).unwrap().id, "each-disk");
    let below = Place::new(card, Rect::new(0, 4, 4, 5).unwrap());
    let layout = Layout::repaired(added.layout().places().iter().copied().chain([below]));
    let placed = added.with_layout(layout);
    let text = placed.to_text();
    assert!(text.contains("[[place]]\ncard = \"each-disk\"\n"), "{text}");
    let again = parse(&text);
    assert_eq!(
        held(&again).last().map(String::as_str),
        Some("card=each-disk")
    );
    assert_eq!(again, placed);

    let (twice, second) = again.with_ready_made(ReadyMade::EachDisk).unwrap();
    let CardRef::Custom(second) = second else {
        panic!("a custom card");
    };
    assert_eq!(
        twice.card(second).unwrap().id,
        "each-disk-2",
        "ids stay unique"
    );
}

#[test]
fn a_ready_made_card_is_not_added_after_inline_cards() {
    let inline = "version = 1\ncolumns = 12\ncard = [{ id = \"fans\" }]\n";
    let file = parse(inline);
    assert_eq!(file.cards().len(), 1, "inline cards are read");
    assert_eq!(
        file.with_ready_made(ReadyMade::EachInterface).map(|_| ()),
        Err(AddError::NotTables)
    );
    let empty = parse("version = 1\ncolumns = 12\n");
    let (added, _) = empty.with_ready_made(ReadyMade::EachInterface).unwrap();
    assert_eq!(added.cards()[0].title, "Each interface");
}
