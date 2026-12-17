use std::path::Path;

use toml::{Table, Value};

use super::file::{self, LayoutFile, Read, ReadError};
use super::{CardRef, Layout, Place, Rect, StockCard, Unknown};

/// The design's example file, in version 1.
const DESIGN: &str = include_str!("../../tests/layouts/v1-design.toml");

fn parse(text: &str) -> LayoutFile {
    LayoutFile::parse(text).unwrap_or_else(|error| panic!("{error:?}\n{text}"))
}

fn stock(card: StockCard, column: u32, row: u32, width: u32, height: u32) -> Place {
    Place::new(
        CardRef::Stock(card),
        Rect::new(column, row, width, height).expect("on the grid"),
    )
}

/// `file`'s places: a custom card as `card=<id>`, an unknown one as the
/// value of its first field.
fn places(file: &LayoutFile) -> Vec<(String, [u32; 4])> {
    file.layout()
        .places()
        .iter()
        .map(|place| {
            let name = match place.card {
                CardRef::Stock(card) => card.id().to_owned(),
                CardRef::Custom(card) => format!("card={}", file.card(card).expect("defined").id),
                CardRef::Unknown(card) => {
                    let table = file.unknown(card).expect("kept");
                    let (key, item) = table.iter().next().expect("a field");
                    format!("{key}={}", item.as_str().unwrap_or("?"))
                }
            };
            let at = place.at;
            (name, [at.column(), at.row(), at.width(), at.height()])
        })
        .collect()
}

fn unreadable_line(text: &str) -> Option<usize> {
    match LayoutFile::parse(text) {
        Err(ReadError::Unreadable { line, .. }) => line,
        other => panic!("read as {other:?}"),
    }
}

#[test]
fn the_standard_layout_reads_back_as_it_was_written() {
    let file = LayoutFile::new(Layout::standard());
    let text = file.to_text();
    assert!(text.starts_with("# rinchmon's overview layout"), "{text}");
    assert!(text.contains("version = 1\ncolumns = 12\n"), "{text}");
    assert!(
        text.contains("12\n\n[[place]]\nstock = \"glance\"\nat = [0, 0, 12, 2]\n\n[[place]]\n"),
        "{text}"
    );
    assert_eq!(parse(&text), file);
}

#[test]
fn the_designs_example_reads_with_what_this_build_cannot_show_kept() {
    let file = parse(DESIGN);
    let at = |column, row, width, height| [column, row, width, height];
    assert_eq!(
        places(&file),
        [
            ("glance".to_owned(), at(0, 0, 12, 2)),
            ("load".to_owned(), at(0, 2, 8, 9)),
            ("temperatures".to_owned(), at(8, 2, 4, 4)),
            ("card=each-disk".to_owned(), at(8, 6, 4, 5)),
            ("memory".to_owned(), at(0, 11, 8, 9)),
        ]
    );
    // Written and read again, nothing is lost: the options, the place
    // of the user card and both card definitions. Nothing needed
    // mending, so it is the file to the byte, comments and all.
    let text = file.to_text();
    assert_eq!(text, DESIGN);
    assert_eq!(parse(&text), file);
    assert!(
        text.contains("stock = \"load\"\nat = [0, 2, 8, 9]\noptions = { detail = \"advanced\" }\n"),
        "{text}"
    );
    let written: Table = text.parse().unwrap();
    let place = |index: usize| written["place"][index].as_table().unwrap().clone();
    assert_eq!(
        place(1)["options"]["detail"].as_str(),
        Some("advanced"),
        "{text}"
    );
    let user_card = place(3);
    let keys: Vec<&String> = user_card.keys().collect();
    assert_eq!(keys, ["card", "at"]);
    let cards = written["card"].as_array().unwrap();
    let designed: Table = DESIGN.parse().unwrap();
    assert_eq!(cards, designed["card"].as_array().unwrap());
}

#[test]
fn a_stock_card_or_field_of_a_later_build_is_kept() {
    let file = parse(
        "version = 1\ntheme = { accent = \"teal\" }\n\
         [[place]]\nstock = \"batteries\"\nat = [0, 0, 4, 3]\nshape = \"ring\"\n\
         [[place]]\nstock = \"pressure\"\nat = [4, 0, 4, 5]\nsparkline = true\n\
         \"two words\" = 2\n",
    );
    assert_eq!(
        places(&file),
        [
            ("stock=batteries".to_owned(), [0, 0, 4, 3]),
            ("pressure".to_owned(), [4, 0, 4, 5])
        ]
    );
    let written: Table = file.to_text().parse().unwrap();
    assert_eq!(written["theme"]["accent"].as_str(), Some("teal"));
    let first = written["place"][0].as_table().unwrap();
    let keys: Vec<&String> = first.keys().collect();
    assert_eq!(keys, ["stock", "at", "shape"]);
    assert_eq!(written["place"][1]["sparkline"], Value::Boolean(true));
    assert_eq!(written["place"][1]["two words"], Value::Integer(2));
}

#[test]
fn a_hand_edited_layout_is_mended() {
    let file = parse(
        "version = 1\n\
         [[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\n\
         [[place]]\nstock = \"memory\"\nat = [2, 4, 8, 9]\n\
         [[place]]\nstock = \"network\"\nat = [10, -3, 9, 1]\n\
         [[place]]\nstock = \"load\"\nat = [0, 30, 6, 6]\n",
    );
    let layout = Layout::repaired([
        stock(StockCard::Load, 0, 0, 8, 9),
        stock(StockCard::Memory, 2, 9, 8, 9),
        // Past the grid, above it and too short: moved in, down to the top
        // row, grown, then pushed below Memory.
        stock(StockCard::Network, 3, 18, 9, 3),
        // The second Load is kept, as a card this build cannot show.
        Place::new(CardRef::Unknown(Unknown(0)), Rect::fitting(0, 30, 6, 6)),
    ]);
    assert_eq!(file.layout(), &layout);
    assert_eq!(places(&file)[3].0, "stock=load");
    assert_eq!(file.to_text().matches("stock = \"load\"").count(), 2);
}

#[test]
fn a_later_or_unknown_version_is_not_read() {
    assert_eq!(
        LayoutFile::parse("version = 2\n[[place]]\nhologram = true\n"),
        Err(ReadError::Newer { version: 2 })
    );
    for version in [0, -1, i64::MIN] {
        assert!(
            matches!(
                LayoutFile::parse(&format!("version = {version}\n")),
                Err(ReadError::Unreadable { line: None, .. })
            ),
            "{version}"
        );
    }
    assert!(matches!(
        LayoutFile::parse("[[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\n"),
        Err(ReadError::Unreadable { .. })
    ));
}

#[test]
fn what_cannot_be_read_says_on_which_line() {
    assert_eq!(unreadable_line("version = 1\n\n[[place]\n"), Some(3));
    assert_eq!(unreadable_line("version = \"one\"\n"), Some(1));
    let line = unreadable_line("version = 1\n[[place]]\nstock = \"load\"\nat = \"top\"\n");
    assert!(matches!(line, Some(2..=4)), "{line:?}");
}

#[test]
fn a_file_written_is_read_back_and_leaves_nothing_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rinchmon").join("layout.toml");
    assert_eq!(LayoutFile::read(&path), Read::Missing);
    let mut file = parse(DESIGN);
    file.write_anyway(&path).unwrap();
    assert_eq!(LayoutFile::read(&path), Read::Read(Box::new(file)));
    assert_eq!(names(path.parent().unwrap()), ["layout.toml"]);
}

#[test]
fn an_unreadable_file_is_moved_aside_and_a_newer_one_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    std::fs::write(&path, "version = 1\n[[place]]\nat = [0, 0\n").unwrap();
    let Read::Unreadable {
        line: Some(3),
        moved_to: Some(aside),
        ..
    } = LayoutFile::read(&path)
    else {
        panic!("not moved aside");
    };
    assert_eq!(aside, root.path().join("layout.toml.unreadable"));
    assert_eq!(LayoutFile::read(&path), Read::Missing);
    assert_eq!(names(root.path()), ["layout.toml.unreadable"]);

    std::fs::write(&path, "version = 7\n").unwrap();
    assert_eq!(LayoutFile::read(&path), Read::Newer { version: 7 });
    assert_eq!(
        names(root.path()),
        ["layout.toml", "layout.toml.unreadable"]
    );

    // One that cannot be opened is left where it is.
    let folder = root.path().join("folder.toml");
    std::fs::create_dir(&folder).unwrap();
    assert!(matches!(
        LayoutFile::read(&folder),
        Read::Unreadable { moved_to: None, .. }
    ));
    assert!(folder.is_dir());
}

#[test]
fn reset_keeps_one_copy_of_the_layout_it_replaces() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    file::keep_before_reset(&path).unwrap();
    assert!(names(root.path()).is_empty(), "nothing to keep");
    std::fs::write(&path, "version = 1\n# first\n").unwrap();
    file::keep_before_reset(&path).unwrap();
    std::fs::write(&path, "version = 1\n# second\n").unwrap();
    file::keep_before_reset(&path).unwrap();
    let kept = std::fs::read_to_string(root.path().join("layout.toml.before-reset")).unwrap();
    assert_eq!(kept, "version = 1\n# second\n");
}

#[test]
fn a_new_layout_keeps_what_was_kept_for_its_cards() {
    let file = parse(DESIGN);
    let moved = file.with_layout(file.layout().tidied());
    let written: Table = moved.to_text().parse().unwrap();
    assert_eq!(
        written["place"][1]["options"]["detail"].as_str(),
        Some("advanced")
    );
}

#[test]
fn the_layout_file_is_beside_the_settings() {
    assert_eq!(
        file::beside_settings(Path::new("/home/someone/.config/rinchmon/settings")),
        Path::new("/home/someone/.config/rinchmon/layout.toml")
    );
    assert_eq!(
        file::beside_settings(Path::new("/etc/xdg/rinchmon/settings")),
        Path::new("/etc/xdg/rinchmon/layout.toml")
    );
}

#[test]
fn a_grid_of_other_than_twelve_columns_is_not_read() {
    for columns in [16, 6, 0, -12] {
        let text = format!(
            "version = 1\ncolumns = {columns}\n[[place]]\nstock = \"load\"\nat = [0, 0, 16, 9]\n"
        );
        assert_eq!(
            LayoutFile::parse(&text),
            Err(ReadError::Columns { columns }),
            "{columns}"
        );
    }
    assert_eq!(
        unreadable_line("version = 1\ncolumns = \"twelve\"\n"),
        Some(2)
    );
    // Twelve however it is written, or not written at all, is read.
    for twelve in ["columns = 12\n", "columns = 0xC\n", ""] {
        let file = parse(&format!(
            "version = 1\n{twelve}[[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\n"
        ));
        assert_eq!(file.layout().places().len(), 1);
    }
}

#[test]
fn what_cannot_be_shown_shows_the_default_and_says_why() {
    let standard = Layout::standard();
    let (shown, notice) = Read::Missing.shown();
    assert_eq!((shown.layout(), notice), (&standard, None));

    let file = parse(DESIGN);
    let (shown, notice) = Read::Read(Box::new(file.clone())).shown();
    assert_eq!((shown, notice), (file, None));

    let (shown, notice) = Read::Newer { version: 3 }.shown();
    assert_eq!(shown.layout(), &standard);
    assert!(notice.unwrap().contains("from a newer rinchmon"));

    let (shown, notice) = Read::Unreadable {
        line: Some(4),
        message: "expected `]`".to_owned(),
        moved_to: Some("/a/layout.toml.unreadable".into()),
    }
    .shown();
    assert_eq!(shown.layout(), &standard);
    assert_eq!(
        notice.as_deref(),
        Some(
            "The layout file could not be read at line 4 (expected `]`): the default is shown. \
             It was moved to /a/layout.toml.unreadable."
        )
    );
    let (_, notice) = Read::Unreadable {
        line: None,
        message: "denied".to_owned(),
        moved_to: None,
    }
    .shown();
    assert_eq!(
        notice.as_deref(),
        Some("The layout file could not be read (denied): the default is shown.")
    );

    let (shown, notice) = Read::Columns { columns: 16 }.shown();
    assert_eq!(shown.layout(), &standard);
    assert_eq!(
        notice.as_deref(),
        Some(
            "This layout is 16 columns wide, and this rinchmon's grid is 12: \
             the default is shown, and the file is left as it is."
        )
    );
}

/// The names in `folder`, sorted.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_later_builds_file_saved_here_loses_nothing() {
    // What a later rinchmon might write: cards, fields and values of
    // every kind this build has no use for.
    let later = "version = 1\ncolumns = 12\ntheme = { accent = \"teal\", glow = 0.25 }\n\
        \n[[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\nfuture = [1, 2.5, \"three\"]\n\
        \n[[place]]\ncard = \"each-fan\"\nat = [8, 0, 4, 6]\n\
        options = { since = 1979-05-27T07:32:00Z, \"a key\" = \"tab\\there\", deep = { list = [[1], []] } }\n\
        \n[[place]]\nstock = \"sensors-2\"\nat = [8, 6, 4, 3]\nsparkline = false\n\
        \n[[card]]\nid = \"each-fan\"\ntitle = \"Fans\"\n\
        \n[[card.widgets]]\nkind = \"graph\"\nseries = [\"hwmon:fan/rpm\"]\n";
    let original: Table = later.parse().unwrap();
    let written = parse(later).to_text();
    assert_eq!(
        written, later,
        "saved here, it is what the later build wrote"
    );
    // Saved again, it is the same to the byte.
    assert_eq!(parse(&written).to_text(), written);
    // And everything the later build wrote is there, as it wrote it.
    let saved: Table = written.parse().unwrap();
    for key in ["version", "columns", "theme", "place", "card"] {
        assert_eq!(saved[key], original[key], "{key}\n{written}");
    }
    assert_eq!(saved.len(), original.len(), "{written}");
}
