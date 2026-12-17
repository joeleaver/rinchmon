//! Reading and saving `layout.toml` on disk: what is moved aside, what is
//! left alone, and a file changed by someone else while rinchmon runs.

use std::fs;

use super::file::{LayoutFile, Read, Saved};
use super::{Layout, Rect};

const LOAD: &str = "version = 1\n[[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\n";

fn read(path: &std::path::Path) -> LayoutFile {
    match LayoutFile::read(path) {
        Read::Read(file) => *file,
        other => panic!("read as {other:?}"),
    }
}

/// `file`'s layout with its first card one row down.
fn moved(file: &LayoutFile) -> LayoutFile {
    let mut places = file.layout().places().to_vec();
    places[0].at = Rect::new(0, 1, 8, 9).expect("on the grid");
    file.with_layout(Layout::repaired(places))
}

#[test]
fn a_file_that_is_not_utf8_is_moved_aside() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    // Latin-1, as an editor set to it saves `# Café`.
    let bytes = b"version = 1\n# Caf\xe9\n[[place]]\nstock = \"load\"\nat = [0, 0, 8, 9]\n";
    fs::write(&path, bytes).unwrap();
    let Read::Unreadable {
        line: None,
        moved_to: Some(aside),
        ..
    } = LayoutFile::read(&path)
    else {
        panic!("not moved aside");
    };
    assert_eq!(aside, root.path().join("layout.toml.unreadable"));
    assert_eq!(fs::read(&aside).unwrap(), bytes);
    assert_eq!(LayoutFile::read(&path), Read::Missing);
}

#[test]
fn a_file_of_another_grid_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    let text = "version = 1\ncolumns = 16\n";
    fs::write(&path, text).unwrap();
    assert_eq!(LayoutFile::read(&path), Read::Columns { columns: 16 });
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    // Saving the standard layout over it is the user's choice.
    let mut standard = LayoutFile::new(Layout::standard());
    assert_eq!(standard.write(&path).unwrap(), Saved::ChangedOnDisk);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    standard.write_anyway(&path).unwrap();
    assert_eq!(LayoutFile::read(&path), Read::Read(Box::new(standard)));
}

#[test]
fn a_file_saved_again_is_written() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rinchmon").join("layout.toml");
    let mut file = LayoutFile::new(Layout::standard());
    assert_eq!(file.write(&path).unwrap(), Saved::Written);
    // What it wrote is what it checks for next time, in every copy.
    let mut moved = moved(&file);
    assert_eq!(moved.write(&path).unwrap(), Saved::Written);
    assert_eq!(read(&path), moved);
    let mut again = moved.with_layout(Layout::standard());
    assert_eq!(again.write(&path).unwrap(), Saved::Written);
    assert_eq!(read(&path), again);
}

#[test]
fn a_file_changed_by_hand_while_open_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    fs::write(&path, LOAD).unwrap();
    let file = read(&path);
    // One digit changed: the same length, and likely the same mtime.
    let edited = LOAD.replace("8, 9]", "8, 8]");
    fs::write(&path, &edited).unwrap();
    let mut moved = moved(&file);
    assert_eq!(moved.write(&path).unwrap(), Saved::ChangedOnDisk);
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    moved.write_anyway(&path).unwrap();
    assert_eq!(read(&path), moved);
    assert_eq!(moved.write(&path).unwrap(), Saved::Written);
}

#[test]
fn a_file_made_or_removed_by_someone_else_is_a_change() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    // There was no file, and another window has saved one since.
    let mut new = LayoutFile::new(Layout::standard());
    fs::write(&path, LOAD).unwrap();
    assert_eq!(new.write(&path).unwrap(), Saved::ChangedOnDisk);
    assert_eq!(fs::read_to_string(&path).unwrap(), LOAD);
    // It was read, and has been removed since.
    let mut file = read(&path);
    fs::remove_file(&path).unwrap();
    assert_eq!(file.write(&path).unwrap(), Saved::ChangedOnDisk);
    assert!(!path.exists());
}
