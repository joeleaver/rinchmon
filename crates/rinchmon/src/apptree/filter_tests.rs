use std::time::Instant;

use super::{Filter, contains_folded};
use crate::apptable::{AppTable, RowId};
use crate::apptree::{Line, Order, SHOWN, Shown, SortBy};

/// Apps, their processes (id, parent, pid, name, command line), as a
/// sample gives them: Firefox with two processes; a terminal running bash,
/// and python under it; Docker, whose one process is named otherwise.
const PROCESSES: &[(RowId, RowId, u32, &str, &str)] = &[
    (10, 1, 100, "firefox", "/usr/lib/firefox/firefox"),
    (
        11,
        10,
        101,
        "Web Content",
        "/usr/lib/firefox/firefox -contentproc",
    ),
    (20, 2, 200, "bash", "/bin/bash"),
    (21, 20, 2001, "python3", "python3 -m http.server 8080"),
    (30, 3, 300, "containerd", "/usr/bin/containerd"),
];

/// The table: the apps using 3, 2 and 1 CPUs, so that they rank in this
/// order, and the processes in `order` (the indexes of [`PROCESSES`]).
fn table(order: &[usize]) -> AppTable {
    let mut table = AppTable::default();
    for (id, name, using) in [
        (1, "Firefox", 3.0),
        (2, "Terminal", 2.0),
        (3, "Docker", 1.0),
    ] {
        table.add_row(id, None, 1 << 30, using);
        table.set_label(id, name);
    }
    for &at in order {
        let (id, parent, pid, name, command) = PROCESSES[at];
        table.add_row(id, Some(parent), 1 << 20, 0.5);
        table.set_label(id, name);
        table.set_process(id, pid, command);
    }
    table
}

/// A line, as (row, depth, open).
type Seen = (RowId, u8, bool);

/// The lines `text` filters `table` to, and how many (apps, processes)
/// match.
fn filtered(table: &AppTable, shown: &Shown, text: &str) -> (Vec<Seen>, Option<(u32, u32)>) {
    let mut order = Order::default();
    order.resort(table, SortBy::Threads, Instant::now());
    let mut filter = Filter::default();
    filter.set(text);
    filter.mark(table);
    let mut lines = Vec::new();
    order.lines(table, shown, false, &filter, &mut lines);
    (ids(&lines), counts(&filter))
}

fn counts(filter: &Filter) -> Option<(u32, u32)> {
    filter
        .matching()
        .map(|matches| (matches.apps, matches.processes))
}

fn ids(lines: &[Line]) -> Vec<Seen> {
    lines
        .iter()
        .map(|line| (line.id, line.depth, line.open))
        .collect()
}

#[test]
fn a_match_shows_with_the_rows_above_it_opened() {
    let table = table(&[0, 1, 2, 3, 4]);
    let shown = Shown::default();
    // A command line, in another case: python, and bash and the terminal
    // above it, opened to show it.
    assert_eq!(
        filtered(&table, &shown, "  HTTP.Server "),
        (
            vec![(2, 0, true), (20, 1, true), (21, 2, false)],
            Some((0, 1))
        )
    );
    // A process's name: the one that matches, not its parent.
    assert_eq!(
        filtered(&table, &shown, "web content"),
        (
            vec![(1, 0, true), (10, 1, true), (11, 2, false)],
            Some((0, 1))
        )
    );
    // Both of Firefox's processes, by their command lines, counted apart
    // from the app, by its name. Matches above matches stay open.
    assert_eq!(
        filtered(&table, &shown, "firefox"),
        (
            vec![(1, 0, true), (10, 1, true), (11, 2, false)],
            Some((1, 2))
        )
    );
    assert_eq!(
        filtered(&table, &shown, "nothing like it"),
        (vec![], Some((0, 0)))
    );
}

#[test]
fn a_number_matches_its_pid_exactly() {
    let table = table(&[0, 1, 2, 3, 4]);
    // Process 200, not process 2001 (whose pid starts with it), and bash
    // closed: python is under it, but does not match.
    assert_eq!(
        filtered(&table, &Shown::default(), "200"),
        (vec![(2, 0, true), (20, 1, false)], Some((0, 1)))
    );
    // A number in a command line matches as text does.
    assert_eq!(
        filtered(&table, &Shown::default(), "8080"),
        (
            vec![(2, 0, true), (20, 1, true), (21, 2, false)],
            Some((0, 1))
        )
    );
    // A sign makes it text: no name or command line holds `+200`.
    assert_eq!(
        filtered(&table, &Shown::default(), "+200"),
        (vec![], Some((0, 0)))
    );
}

#[test]
fn an_app_found_by_its_name_keeps_its_processes() {
    let table = table(&[0, 1, 2, 3, 4]);
    let mut shown = Shown::default();
    // containerd is not named Docker, but is in it: shown when the app
    // is opened. Closed, the app is what is counted, not its process.
    assert_eq!(
        filtered(&table, &shown, "docker"),
        (vec![(3, 0, false)], Some((1, 0)))
    );
    shown.set_open(3, true, true);
    assert_eq!(
        filtered(&table, &shown, "docker"),
        (vec![(3, 0, true), (30, 1, false)], Some((1, 0)))
    );
}

#[test]
fn a_row_the_filter_opened_can_be_closed_and_opened_again() {
    let table = table(&[0, 1, 2, 3, 4]);
    let mut shown = Shown::default();
    shown.set_open(2, false, true);
    assert_eq!(filtered(&table, &shown, "http").0, [(2, 0, false)]);
    shown.set_open(2, true, true);
    assert_eq!(filtered(&table, &shown, "http").0.len(), 3);
    // Closed while no filter is on, it is not kept closed for one.
    let mut shown = Shown::default();
    shown.set_open(2, false, false);
    assert_eq!(shown.closed, [0_u64; 0]);
    assert_eq!(filtered(&table, &shown, "http").0.len(), 3);
}

#[test]
fn cleared_the_tree_shows_as_before() {
    let table = table(&[0, 1, 2, 3, 4]);
    let mut shown = Shown::default();
    shown.set_open(2, true, false);
    let (before, _) = filtered(&table, &shown, "");
    assert_eq!(
        before,
        [(1, 0, false), (2, 0, true), (20, 1, false), (3, 0, false)]
    );
    let mut filter = Filter::default();
    assert!(filter.set("http"));
    assert!(!filter.set("http"), "the same text is no change");
    filter.mark(&table);
    assert!(filter.is_on());
    assert!(filter.set(" "));
    filter.mark(&table);
    assert!(!filter.is_on(), "spaces are no filter");
    assert_eq!(filter.matching(), None);
    assert_eq!(filtered(&table, &shown, " ").0, before);
}

#[test]
fn simple_mode_shows_the_apps_a_filter_keeps() {
    let table = table(&[0, 1, 2, 3, 4]);
    let mut order = Order::default();
    order.resort(&table, SortBy::Threads, Instant::now());
    let mut filter = Filter::default();
    filter.set("http");
    filter.mark(&table);
    let mut lines = Vec::new();
    order.lines(&table, &Shown::default(), true, &filter, &mut lines);
    assert_eq!(ids(&lines), [(2, 0, false)]);
}

#[test]
fn a_filter_shows_every_row_it_keeps() {
    // More apps than show before "Everything else", and more processes in
    // one than show before a count: all of them show.
    let mut table = AppTable::default();
    for app in 0..2 * SHOWN as RowId {
        table.add_row(app + 1, None, 0, 1.0);
        table.set_label(app + 1, "app");
    }
    let apps = u32::try_from(2 * SHOWN).expect("a few");
    // As many processes in app 1 as there are apps.
    let processes = apps;
    for child in 0..processes {
        let id = 1000 + RowId::from(child);
        table.add_row(id, Some(1), 0, 1.0);
        table.set_label(id, "worker");
        table.set_process(id, child + 2, "worker --serve");
    }
    let (lines, matching) = filtered(&table, &Shown::default(), "app");
    assert_eq!(lines.len(), 2 * SHOWN);
    assert_eq!(
        matching,
        Some((apps, 0)),
        "the apps, and none of app 1's processes"
    );
    let (_, matching) = filtered(&table, &Shown::default(), "worker");
    assert_eq!(matching, Some((0, processes)));
    let (lines, _) = filtered(&table, &Shown::default(), "worker");
    assert_eq!(lines.len(), 1 + 2 * SHOWN, "app 1, open, and its processes");
}

#[test]
fn rows_keep_their_identity_and_place_over_samples() {
    let mut order = Order::default();
    let mut filter = Filter::default();
    filter.set("fire");
    let shown = Shown::default();
    let mut lines = Vec::new();
    let mut next = Vec::new();
    let mut table = table(&[0, 1, 2, 3, 4]);
    order.resort(&table, SortBy::Threads, Instant::now());
    filter.mark(&table);
    order.lines(&table, &shown, false, &filter, &mut lines);
    // The next sample lists the processes in another order, so each row is
    // at another index; one has ended.
    table = table_ended(&[4, 2, 3, 0, 1]);
    filter.mark(&table);
    order.lines(&table, &shown, false, &filter, &mut next);
    assert_eq!(lines, next, "the same rows, in the same places");
    assert_eq!(
        counts(&filter),
        Some((1, 1)),
        "Firefox, and firefox: an ended process is not counted"
    );
}

/// [`table`], with Firefox's content process ended.
fn table_ended(order: &[usize]) -> AppTable {
    let mut table = table(order);
    table.end_row(11, Instant::now());
    table
}

fn folded(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

#[test]
fn matching_ignores_case_in_any_script() {
    assert!(contains_folded("Firefox", &folded("FOX")));
    assert!(contains_folded(
        "/usr/bin/Python3 -m http.server",
        &folded("python3 -M")
    ));
    assert!(contains_folded("ÉCOLE", &folded("école")));
    assert!(contains_folded("Größe", &folded("GRÖ")));
    assert!(!contains_folded("fire", &folded("firefox")));
    assert!(contains_folded("anything", &[]));
    assert!(!contains_folded("", &folded("a")));
}
