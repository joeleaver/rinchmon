//! Reading custom cards, and the ready-made ones.

use toml_edit::DocumentMut;

use super::{CardDef, ReadyMade};
use crate::custom::Wanted;
use crate::layout::Size;
use crate::widget::{Kind, MultiplesScale, Unsupported};

/// The first `[[card]]` table of `text`, read.
fn read(text: &str) -> Option<CardDef> {
    let document: DocumentMut = text.parse().unwrap();
    CardDef::read(
        document["card"]
            .as_array_of_tables()
            .unwrap()
            .get(0)
            .unwrap(),
    )
}

#[test]
fn each_disk_is_the_designs_example_card() {
    let card = ReadyMade::EachDisk.definition().unwrap();
    assert_eq!(card.id, "each-disk");
    assert_eq!(card.title, "Each disk");
    let [busy, ranked] = card.lines.as_slice() else {
        panic!("two lines: {:?}", card.lines);
    };
    assert!(matches!(
        busy.as_slice(),
        [multiples] if matches!(multiples.kind, Kind::Multiples(options) if options.scale == MultiplesScale::Shared)
    ));
    assert!(
        ranked
            .iter()
            .all(|widget| matches!(widget.kind, Kind::Ranked(_)))
    );
    assert_eq!(ranked.len(), 2);
    let design: DocumentMut = include_str!("../../tests/layouts/v1-design.toml")
        .parse()
        .unwrap();
    let designed = CardDef::read(design["card"].as_array_of_tables().unwrap().get(0).unwrap());
    assert_eq!(designed.as_ref(), Some(&card), "as §5.2 writes it");
}

#[test]
fn each_interface_has_each_disks_shape() {
    let card = ReadyMade::EachInterface.definition().unwrap();
    assert_eq!(
        (card.id.as_str(), card.title.as_str()),
        ("each-interface", "Each interface")
    );
    let shape = |card: &CardDef| card.lines.iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(
        shape(&card),
        shape(&ReadyMade::EachDisk.definition().unwrap())
    );
    assert!(
        card.widgets()
            .all(|widget| !matches!(widget.kind, Kind::Unsupported(_)))
    );
    for ready in ReadyMade::ALL {
        let mut wanted = Wanted::new();
        let _declared = ready.definition().unwrap().declare(&mut wanted);
        assert_eq!(wanted.len(), 3, "{ready:?}: one want per widget");
    }
}

#[test]
fn a_card_is_named_by_its_id_and_titled_by_it_when_it_has_no_title() {
    let card = read("[[card]]\nid = \"fans\"\n").unwrap();
    assert_eq!((card.title.as_str(), card.lines.len()), ("fans", 0));
    assert_eq!(read("[[card]]\ntitle = \"No id\"\n"), None);
}

#[test]
fn a_widget_that_is_not_a_table_says_so_in_its_place() {
    let card = read("[[card]]\nid = \"odd\"\n[[card.line]]\nwidgets = [\"graph\"]\n").unwrap();
    assert!(matches!(
        card.lines[0][0].kind,
        Kind::Unsupported(Unsupported::Invalid(_))
    ));
}

#[test]
fn a_card_is_never_smaller_than_its_lines() {
    assert_eq!(
        ReadyMade::EachDisk.definition().unwrap().minimum(),
        Size::new(3, 4)
    );
    assert_eq!(
        read("[[card]]\nid = \"empty\"\n").unwrap().minimum(),
        Size::new(3, 2)
    );
    let text = read(
        "[[card]]\nid = \"t\"\n[[card.line]]\nwidgets = [{ type = \"text\", sensors = [\"disk:total/read-rate\"] }]\n",
    )
    .unwrap();
    assert_eq!(text.minimum(), Size::new(3, 2));
}
