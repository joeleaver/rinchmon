use super::{Biggest, ShortName};
use crate::apptable::AppTable;

fn table(apps: &[(u64, u64, f32)]) -> AppTable {
    let mut table = AppTable::default();
    for &(id, ram, using) in apps {
        table.add_row(id, None, ram, using);
    }
    table
}

fn names(
    biggest: &Biggest,
    which: &crate::history::History<super::Top>,
    at: usize,
) -> Vec<(String, f64)> {
    which
        .get(at)
        .expect("a sample")
        .iter()
        .filter_map(|entry| biggest.named(*entry))
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

#[test]
fn each_sample_keeps_its_three_biggest_apps() {
    let mut table = table(&[
        (1, 10, 0.5),
        (2, 40, 2.0),
        (3, 30, 0.0),
        (4, 20, 1.0),
        (5, 50, 0.25),
    ]);
    for (at, label) in ["one", "two", "three", "four", "five"].iter().enumerate() {
        let id = u64::try_from(at).expect("small") + 1;
        table.set_label(id, label);
    }
    let mut biggest = Biggest::new(4);
    biggest.record(&table);
    assert_eq!(
        names(&biggest, &biggest.using, 0),
        [
            ("two".into(), 2.0),
            ("four".into(), 1.0),
            ("one".into(), 0.5)
        ]
    );
    assert_eq!(
        names(&biggest, &biggest.ram, 0),
        [
            ("five".into(), 50.0),
            ("two".into(), 40.0),
            ("three".into(), 30.0)
        ]
    );
}

#[test]
fn apps_using_nothing_are_not_biggest() {
    let table = table(&[(1, 10, 0.0)]);
    let mut biggest = Biggest::new(4);
    biggest.record(&table);
    assert_eq!(names(&biggest, &biggest.using, 0), []);
    assert_eq!(names(&biggest, &biggest.ram, 0).len(), 1);
}

#[test]
fn names_are_reused_once_no_sample_holds_them() {
    let mut biggest = Biggest::new(2);
    for id in 1..=20 {
        let mut table = table(&[(id, 100, 1.0)]);
        table.set_label(id, &format!("app {id}"));
        biggest.record(&table);
    }
    assert!(
        biggest.names.len() <= 3,
        "{} names kept",
        biggest.names.len()
    );
    assert_eq!(names(&biggest, &biggest.using, 1), [("app 20".into(), 1.0)]);
    assert_eq!(names(&biggest, &biggest.using, 0), [("app 19".into(), 1.0)]);
    let mut copy = Biggest::new(2);
    copy.catch_up(&biggest);
    assert_eq!(copy, biggest);
}

#[test]
fn a_copy_catches_up_as_names_slots_are_reused() {
    let mut biggest = Biggest::new(3);
    let mut copy = biggest.clone();
    for id in 1..=30 {
        let mut table = table(&[(id, 100, 1.0), (id + 100, 200, 2.0)]);
        table.set_label(id, &format!("app {id}"));
        table.set_label(id + 100, &format!("tool {}", id % 4));
        biggest.record(&table);
        // Answered after one sample, two, or three.
        if id % 3 != 1 {
            copy.catch_up(&biggest);
            assert_eq!(copy, biggest, "after sample {id}");
        }
    }
}

#[test]
fn a_long_name_is_cut_at_a_character() {
    let long = "é".repeat(40);
    let short = ShortName::new(&long).to_string();
    assert_eq!(short, format!("{}…", "é".repeat(24)));
    assert_eq!(ShortName::new("rust-analyzer").to_string(), "rust-analyzer");
}

#[test]
fn a_copy_made_into_one_of_the_same_size_reuses_its_buffers() {
    let mut biggest = Biggest::new(3);
    let mut table = table(&[(1, 100, 1.0), (2, 200, 2.0)]);
    table.set_label(1, "editor");
    table.set_label(2, "browser");
    biggest.record(&table);
    let mut copy = biggest.clone();
    let names = copy.names.as_ptr();
    let first = copy.names[0].text.as_ptr();
    biggest.record(&table);
    copy.clone_from(&biggest);
    assert_eq!(copy, biggest);
    assert_eq!(copy.names.as_ptr(), names, "the names' table is reused");
    assert_eq!(copy.names[0].text.as_ptr(), first, "and each name's text");
}
