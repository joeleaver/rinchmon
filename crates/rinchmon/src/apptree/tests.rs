use std::time::{Duration, Instant};

use super::{EVERYTHING, Filter, Line, Order, RESORT_EVERY, SHOWN, Shown, SortBy, anchor};
use crate::apptable::{AppTable, RowId};

/// A table of apps 1, 2 and 3 using 1, 3 and 2 CPUs; app 2 has processes
/// 20 and 21, and process 20 has process 200.
fn table() -> AppTable {
    let mut table = AppTable::default();
    fill(&mut table, &[(1, 1.0), (2, 3.0), (3, 2.0)]);
    table
}

fn fill(table: &mut AppTable, apps: &[(RowId, f32)]) {
    table.clear_rows();
    for &(id, using) in apps {
        table.add_row(id, None, 0, using);
    }
    if table.find(2).is_some() {
        table.add_row(20, Some(2), 0, 1.0);
        table.add_row(21, Some(2), 0, 2.0);
        table.add_row(200, Some(20), 0, 0.5);
    }
}

fn ids(lines: &[Line]) -> Vec<(RowId, u8)> {
    lines.iter().map(|line| (line.id, line.depth)).collect()
}

#[test]
fn rows_show_largest_first_and_expanded_rows_show_their_children() {
    let table = table();
    let mut order = Order::default();
    let at = Instant::now();
    order.resort(&table, SortBy::Threads, at);
    let mut lines = Vec::new();
    let mut shown = Shown::default();
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0)]);
    shown.set_open(2, true, false);
    shown.set_open(20, true, false);
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(
        ids(&lines),
        [(2, 0), (21, 1), (20, 1), (200, 2), (3, 0), (1, 0)]
    );
    order.lines(&table, &shown, true, &Filter::default(), &mut lines);
    assert_eq!(
        ids(&lines),
        [(2, 0), (3, 0), (1, 0)],
        "Simple shows the apps only"
    );
    shown.set_open(2, false, false);
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0)], "collapsed");
}

#[test]
fn rows_keep_their_places_between_resorts_and_new_ones_join_the_bottom() {
    let mut table = table();
    let mut order = Order::default();
    let at = Instant::now();
    assert!(order.resort_if_due(&table, SortBy::Threads, at, false));
    // App 1 now uses the most, and app 4 started.
    fill(&mut table, &[(1, 9.0), (2, 3.0), (3, 2.0), (4, 8.0)]);
    let soon = at + Duration::from_secs(1);
    assert!(!order.resort_if_due(&table, SortBy::Threads, soon, false));
    let mut lines = Vec::new();
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0), (4, 0)]);
    let due = at + RESORT_EVERY;
    assert!(
        !order.resort_if_due(&table, SortBy::Threads, due, true),
        "held still"
    );
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0), (4, 0)]);
    assert!(order.resort_if_due(&table, SortBy::Threads, due, false));
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(1, 0), (4, 0), (2, 0), (3, 0)]);
}

#[test]
fn rows_that_come_and_go_while_held_are_forgotten() {
    let mut table = table();
    let mut order = Order::default();
    let at = Instant::now();
    assert!(order.resort_if_due(&table, SortBy::Threads, at, false));
    let mut lines = Vec::new();
    // Held still while a thousand short-lived apps come and go beside 1.
    for (second, id) in (1..=1000).zip(100..) {
        fill(&mut table, &[(1, 1.0), (id, 2.0)]);
        let now = at + Duration::from_secs(second);
        assert!(!order.resort_if_due(&table, SortBy::Threads, now, true));
        order.lines(
            &table,
            &Shown::default(),
            false,
            &Filter::default(),
            &mut lines,
        );
        assert_eq!(ids(&lines), [(1, 0), (id, 0)], "app 1 keeps its place");
    }
    // The rows seen since the last forgetting, not every row ever seen.
    let most = usize::try_from(RESORT_EVERY.as_secs()).unwrap_or(usize::MAX) + 2;
    assert!(order.ranked() <= most, "{} ranks", order.ranked());
}

#[test]
fn rows_resort_every_sample_until_they_have_values() {
    let mut table = table();
    fill(&mut table, &[(1, 0.0), (2, 0.0), (3, 0.0)]);
    let mut order = Order::default();
    let at = Instant::now();
    assert!(order.resort_if_due(&table, SortBy::Threads, at, false));
    // The next sample measures them: they sort at once, not in 5 s.
    fill(&mut table, &[(1, 1.0), (2, 3.0), (3, 2.0)]);
    let next = at + Duration::from_secs(1);
    assert!(order.resort_if_due(&table, SortBy::Threads, next, false));
    let mut lines = Vec::new();
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0)]);
    assert!(!order.resort_if_due(
        &table,
        SortBy::Threads,
        next + Duration::from_secs(1),
        false
    ));
}

#[test]
fn an_ended_row_keeps_its_place() {
    let mut table = table();
    let mut order = Order::default();
    let at = Instant::now();
    order.resort(&table, SortBy::Threads, at);
    table.end_row(3, at);
    let mut lines = Vec::new();
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(2, 0), (3, 0), (1, 0)]);
}

#[test]
fn memory_trees_sort_by_ram() {
    let mut table = AppTable::default();
    table.add_row(1, None, 300, 9.0);
    table.add_row(2, None, 900, 0.0);
    let mut order = Order::default();
    order.resort(&table, SortBy::Ram, Instant::now());
    let mut lines = Vec::new();
    order.lines(
        &table,
        &Shown::default(),
        false,
        &Filter::default(),
        &mut lines,
    );
    assert_eq!(ids(&lines), [(2, 0), (1, 0)]);
}

#[test]
fn a_long_group_shows_its_first_rows_and_counts_the_rest() {
    let mut table = AppTable::default();
    table.add_row(1, None, 0, 1.0);
    let children = 25;
    for child in 0..children {
        table.add_row(
            100 + child,
            Some(1),
            0,
            f32::from(u8::try_from(child).expect("small")),
        );
    }
    let mut order = Order::default();
    order.resort(&table, SortBy::Threads, Instant::now());
    let mut shown = Shown::default();
    shown.set_open(1, true, false);
    let mut lines = Vec::new();
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(lines.len(), 1 + SHOWN + 1);
    assert_eq!(lines[1].id, 124, "the largest first");
    let more = lines.last().expect("a counting line");
    assert_eq!((more.id, more.depth, more.more), (1, 1, Some(15)));
    assert_ne!(more.key(), lines[0].key());
    shown.show_all(1);
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(lines.len(), 1 + 25);
    assert!(lines.iter().all(|line| line.more.is_none()));
    // Closed and opened again: the first ones again.
    shown.set_open(1, false, false);
    shown.set_open(1, true, false);
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(lines.len(), 1 + SHOWN + 1);
}

#[test]
fn the_top_line_stays_at_the_top() {
    let line = |id| Line {
        id,
        depth: 0,
        more: None,
        open: false,
    };
    let old = [line(1), line(2), line(3), line(4)];
    // A line came in above the top one.
    assert_eq!(
        anchor(&old, 2, &[line(1), line(9), line(2), line(3), line(4)]),
        Some(3)
    );
    // The top line went: the next one takes its place.
    assert_eq!(anchor(&old, 1, &[line(1), line(3), line(4)]), Some(1));
    assert_eq!(anchor(&old, 3, &[line(1)]), None);
    assert_eq!(anchor(&old, 9, &old), None);
}

#[test]
fn shown_forgets_rows_that_are_gone() {
    let table = table();
    let mut shown = Shown::default();
    shown.set_open(2, true, false);
    shown.set_open(77, true, false);
    shown.show_all(78);
    shown.forget_gone(&table);
    assert_eq!(shown.expanded, [2]);
    assert_eq!(shown.all, [0_u64; 0]);
}

#[test]
fn the_apps_past_the_first_are_everything_else() {
    // 15 apps, the most first: app 1 uses 15 CPUs, app 15 one.
    let mut table = AppTable::default();
    let apps: Vec<(RowId, f32)> = (1..=15u8)
        .map(|id| (RowId::from(id), 16.0 - f32::from(id)))
        .collect();
    fill(&mut table, &apps);
    let mut order = Order::default();
    order.resort(&table, SortBy::Using, Instant::now());
    let mut lines = Vec::new();
    let mut shown = Shown::default();

    for apps_only in [false, true] {
        order.lines(&table, &shown, apps_only, &Filter::default(), &mut lines);
        let first: Vec<_> = (1..=10).map(|id| (id, 0)).collect();
        assert_eq!(ids(&lines[..SHOWN]), first);
        assert_eq!(lines.len(), SHOWN + 1, "Everything else, closed");
        assert_eq!((lines[SHOWN].id, lines[SHOWN].more), (EVERYTHING, Some(5)));
    }

    // Opened, the rest show below it; closed again, they go.
    shown.everything = true;
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(lines.len(), 16);
    assert_eq!(lines[SHOWN].id, EVERYTHING);
    let rest: Vec<_> = (11..=15).map(|id| (id, 0)).collect();
    assert_eq!(ids(&lines[SHOWN + 1..]), rest);
    shown.everything = false;
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert_eq!(lines.len(), SHOWN + 1);

    // Ten apps or fewer: no such line.
    fill(&mut table, &apps[..SHOWN]);
    order.resort(&table, SortBy::Using, Instant::now());
    order.lines(&table, &shown, false, &Filter::default(), &mut lines);
    assert!(lines.iter().all(|line| line.id != EVERYTHING));
}
