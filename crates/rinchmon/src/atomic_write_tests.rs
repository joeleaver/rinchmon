use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use crate::atomic_write::{new_beside, write_atomically};

/// The names in `folder`, sorted.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn a_file_is_written_and_nothing_is_left_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("rinchmon").join("layout.toml");
    write_atomically(&path, "first\n").unwrap();
    write_atomically(&path, "second\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "second\n");
    assert_eq!(names(path.parent().unwrap()), ["layout.toml"]);
}

#[test]
fn the_mode_of_the_file_replaced_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings");
    fs::write(&path, "old\n").unwrap();
    for kept in [0o600, 0o640, 0o664] {
        fs::set_permissions(&path, fs::Permissions::from_mode(kept)).unwrap();
        write_atomically(&path, "new\n").unwrap();
        assert_eq!(mode(&path), kept, "{kept:o}");
    }
}

#[test]
fn a_new_file_gets_the_mode_any_new_file_would() {
    let root = tempfile::tempdir().unwrap();
    let made = root.path().join("made");
    fs::write(&made, "").unwrap();
    let path = root.path().join("settings");
    write_atomically(&path, "new\n").unwrap();
    assert_eq!(mode(&path), mode(&made));
}

#[test]
fn a_symbolic_link_is_kept_and_the_file_it_leads_to_written() {
    let root = tempfile::tempdir().unwrap();
    let dotfiles = root.path().join("dotfiles");
    fs::create_dir(&dotfiles).unwrap();
    let real = dotfiles.join("layout.toml");
    fs::write(&real, "old\n").unwrap();
    let config = root.path().join("config");
    fs::create_dir(&config).unwrap();
    let link = config.join("layout.toml");
    // Relative, as a dotfile manager makes them; and through a second link.
    symlink("../dotfiles/layout.toml", config.join("hop")).unwrap();
    symlink("hop", &link).unwrap();

    write_atomically(&link, "new\n").unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::symlink_metadata(config.join("hop"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "new\n");
    assert_eq!(names(&dotfiles), ["layout.toml"]);
    assert_eq!(names(&config), ["hop", "layout.toml"]);
}

#[test]
fn a_link_that_leads_nowhere_makes_the_file_it_names() {
    let root = tempfile::tempdir().unwrap();
    let link = root.path().join("layout.toml");
    symlink("elsewhere.toml", &link).unwrap();
    write_atomically(&link, "new\n").unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_to_string(root.path().join("elsewhere.toml")).unwrap(),
        "new\n"
    );
}

#[test]
fn a_loop_of_links_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    symlink("layout.toml", &path).unwrap();
    assert!(write_atomically(&path, "new\n").is_err());
}

#[test]
fn each_save_writes_a_new_file_of_its_own() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    // Two saves under way at once each have their own file.
    let one = new_beside(&path).unwrap();
    let two = new_beside(&path).unwrap();
    assert_ne!(one.path(), two.path());
    for new in [one.path(), two.path()] {
        assert_eq!(new.parent(), Some(root.path()));
        let name = new.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("layout.toml."), "{name}");
    }
    drop((one, two));
    // Nor is a fixed name used: what is left at one doesn't stop a save.
    fs::create_dir(root.path().join("layout.toml.new")).unwrap();
    write_atomically(&path, "new\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
}

#[test]
fn saves_at_once_each_leave_a_whole_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("layout.toml");
    let texts: Vec<String> = (0..4)
        .map(|writer| format!("{writer}").repeat(64 * 1024))
        .collect();
    std::thread::scope(|scope| {
        for text in &texts {
            let path = &path;
            scope.spawn(move || {
                for _ in 0..20 {
                    write_atomically(path, text).unwrap();
                }
            });
        }
    });
    let written = fs::read_to_string(&path).unwrap();
    assert!(texts.contains(&written), "a mix of saves");
    assert_eq!(names(root.path()), ["layout.toml"]);
}
