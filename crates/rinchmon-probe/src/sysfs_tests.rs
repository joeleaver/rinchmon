use super::*;

/// What a directory read as a file gives: the kernel refuses it.
const A_DIRECTORY: Unavailable = Unavailable::Unreadable(ErrorKind::IsADirectory);
const MISSING: Unavailable = Unavailable::Unreadable(ErrorKind::NotFound);

#[test]
fn natural_order_compares_trailing_numbers() {
    let mut names = vec!["hwmon10", "hwmon2", "card1", "hwmon1", "version"];
    names.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(names, ["card1", "hwmon1", "hwmon2", "hwmon10", "version"]);
}

#[test]
fn a_value_is_read_trimmed_and_parsed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("size");
    std::fs::write(&path, "1024\n").unwrap();
    let mut buf = String::from("stale");
    assert_eq!(read_value::<u64>(&path, &mut buf), Ok(1024));
    assert_eq!(read_optional::<u64>(&path, &mut buf), Some(Ok(1024)));
}

#[test]
fn a_missing_file_is_unavailable_unless_optional() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent");
    let mut buf = String::new();
    assert_eq!(read_value::<u64>(&path, &mut buf), Err(MISSING));
    assert_eq!(read_optional::<u64>(&path, &mut buf), None);
}

#[test]
fn an_unreadable_file_is_unavailable_even_if_optional() {
    let dir = tempfile::tempdir().unwrap();
    let mut buf = String::new();
    assert_eq!(read_value::<u64>(dir.path(), &mut buf), Err(A_DIRECTORY));
    assert_eq!(
        read_optional::<u64>(dir.path(), &mut buf),
        Some(Err(A_DIRECTORY))
    );
}

#[test]
fn a_garbled_value_is_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("size");
    std::fs::write(&path, "twelve\n").unwrap();
    let mut buf = String::new();
    assert_eq!(read_value::<u64>(&path, &mut buf), Err(MALFORMED));
    assert_eq!(read_optional::<u64>(&path, &mut buf), Some(Err(MALFORMED)));
}

#[test]
fn contents_that_are_not_utf8_are_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("size");
    std::fs::write(&path, b"\xff\xfe\n").unwrap();
    assert_eq!(read_value::<u64>(&path, &mut String::new()), Err(MALFORMED));
}

#[test]
fn text_is_trimmed_and_empty_text_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model");
    std::fs::write(&path, "Disk A   \n").unwrap();
    assert_eq!(read_text(&path), Some(Ok("Disk A".to_owned())));
    std::fs::write(&path, "  \n").unwrap();
    assert_eq!(read_text(&path), None);
    assert_eq!(read_text(&dir.path().join("absent")), None);
    assert_eq!(read_text(dir.path()), Some(Err(A_DIRECTORY)));
}

#[test]
fn existence_is_told() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(exists(dir.path()), Ok(true));
    assert_eq!(exists(&dir.path().join("absent")), Ok(false));
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert_eq!(
        exists(&file.join("below")),
        Err(Unavailable::Unreadable(ErrorKind::NotADirectory)),
        "a path through a file cannot be looked at"
    );
}

#[test]
fn a_missing_directory_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        list_dir(&dir.path().join("absent")).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn runtime_status_says_whether_a_device_sleeps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runtime_status");
    let mut buf = String::new();
    assert_eq!(is_suspended(&path, &mut buf), Ok(false), "no file");
    std::fs::write(&path, "suspended\n").unwrap();
    assert_eq!(is_suspended(&path, &mut buf), Ok(true));
    std::fs::write(&path, "active\n").unwrap();
    assert_eq!(is_suspended(&path, &mut buf), Ok(false));
    assert_eq!(
        is_suspended(dir.path(), &mut buf),
        Err(A_DIRECTORY),
        "cannot tell"
    );
}
