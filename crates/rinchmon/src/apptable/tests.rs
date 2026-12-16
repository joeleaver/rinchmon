use std::path::Path;
use std::time::{Duration, Instant};

use rinchmon_probe::Source;
use rinchmon_probe::sampler::{Collectors, ProcessPlan, SharedDemand};

use super::{AppTable, CARD_TEXT, ENDED_FOR, Row, Unit, VramSample};

/// Writes a process under `root`'s `proc/`, in the cgroup `cgroup`, as the
/// kernel writes its files.
pub(super) fn process(root: &Path, pid: u32, parent: u32, comm: &str, cgroup: &str) {
    let dir = root.join(format!("proc/{pid}"));
    std::fs::create_dir_all(&dir).expect("a process directory");
    let mut fields = vec![String::from("0"); 50];
    fields[0] = "S".into();
    fields[1] = parent.to_string();
    fields[6] = "4194304".into();
    fields[17] = "2".into();
    fields[19] = (1_000 + pid).to_string();
    fields[21] = "256".into();
    let write = |name: &str, text: String| std::fs::write(dir.join(name), text).expect("written");
    write("stat", format!("{pid} ({comm}) {}\n", fields.join(" ")));
    write(
        "status",
        "Uid:\t1000\t1000\t1000\t1000\nVmRSS:\t1024 kB\n".into(),
    );
    write("cmdline", format!("{comm}\0--flag\0"));
    write("cgroup", format!("0::{cgroup}\n"));
}

const FIREFOX: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";

/// Two Firefox windows, each its own scope, and a shell outside any.
pub(super) fn machine() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch directory");
    std::fs::create_dir_all(dir.path().join("proc")).expect("proc");
    process(dir.path(), 1, 0, "init", "/init.scope");
    for (pid, scope) in [(900, "900"), (950, "950")] {
        let cgroup = format!("{FIREFOX}/app-org.mozilla.firefox-{scope}.scope");
        process(dir.path(), pid, 1, "firefox", &cgroup);
        process(dir.path(), pid + 1, pid, "Isolated Web Co", &cgroup);
    }
    dir
}

/// Fills a table from `collectors` at `at`.
pub(super) fn fill(table: &mut AppTable, collectors: &mut Collectors, at: Instant) {
    let sample = collectors.take(at, false);
    let boot_time = sample.cpu.as_ref().ok().and_then(|cpu| cpu.stat.boot_time);
    let processes = sample.processes.and_then(Result::ok);
    table.fill(
        processes.as_ref(),
        VramSample::default(),
        at,
        600,
        boot_time,
    );
}

pub(super) fn collectors(root: &Path) -> Collectors {
    let source = Source::at(root.to_path_buf());
    Collectors::new(&source).with_processes(
        &source,
        ProcessPlan::default(),
        SharedDemand::default(),
    )
}

pub(super) fn app<'a>(table: &'a AppTable, name: &str) -> (u32, &'a Row) {
    table
        .apps()
        .find(|(_, row)| table.text(row.label) == name)
        .unwrap_or_else(|| panic!("an app named {name}"))
}

#[test]
fn instances_merge_by_desktop_entry_down_to_processes() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    fill(&mut table, &mut collectors, Instant::now());
    assert!(table.is_read());
    let (at, firefox) = app(&table, "firefox");
    assert_eq!(table.unit(firefox).instances, 2);
    assert_eq!(firefox.figures.processes, 4);
    assert_eq!(firefox.depth, 0);
    assert_eq!(table.text(firefox.tag), "app");
    let mut heads: Vec<u32> = table
        .children(at)
        .map(|(_, row)| row.pid().expect("a process"))
        .collect();
    heads.sort_unstable();
    assert_eq!(heads, [900, 950]);
    let (head, row) = table
        .children(at)
        .find(|(_, row)| row.pid() == Some(900))
        .expect("the first window");
    assert_eq!(row.depth, 1);
    assert_eq!(row.figures.processes, 2, "it and its child");
    assert_eq!(table.text(row.card.command), "firefox --flag");
    assert_eq!(row.card.nice, Some(0));
    assert_eq!(
        table.text(row.card.cgroup),
        "app-org.mozilla.firefox-900.scope"
    );
    let child: Vec<_> = table.children(head).map(|(_, row)| row.pid()).collect();
    assert_eq!(child, [Some(901)]);
}

#[test]
fn rows_keep_their_identity_from_one_sample_to_the_next() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    let at = Instant::now();
    fill(&mut table, &mut collectors, at);
    let ids: Vec<u64> = table.rows().iter().map(|row| row.id).collect();
    fill(&mut table, &mut collectors, at + Duration::from_secs(1));
    let mut again: Vec<u64> = table.rows().iter().map(|row| row.id).collect();
    let mut ids = ids;
    ids.sort_unstable();
    again.sort_unstable();
    assert_eq!(ids, again);
    for row in table.rows() {
        assert_eq!(table.find(row.id).map(|(_, found)| found), Some(row));
    }
}

#[test]
fn an_ended_process_stays_greyed_for_a_while() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    let at = Instant::now();
    fill(&mut table, &mut collectors, at);
    let rows = table.rows().len();
    std::fs::remove_dir_all(dir.path().join("proc/951")).expect("removed");
    let later = at + Duration::from_secs(1);
    fill(&mut table, &mut collectors, later);
    assert_eq!(table.rows().len(), rows, "kept, marked");
    let ended: Vec<_> = table
        .rows()
        .iter()
        .filter(|row| row.ended.is_some())
        .map(|row| (row.pid(), row.ended))
        .collect();
    assert_eq!(ended, [(Some(951), Some(later))]);
    let parent = table
        .rows()
        .iter()
        .find(|row| row.pid() == Some(951))
        .and_then(|row| row.parent)
        .and_then(|parent| table.row(parent))
        .expect("still under its parent");
    assert_eq!(parent.pid(), Some(950));
    assert_eq!(command_of(&table, 951), "Isolated Web Co --flag");

    fill(&mut table, &mut collectors, later + ENDED_FOR / 2);
    assert_eq!(table.rows().len(), rows, "still kept");
    assert_eq!(
        command_of(&table, 951),
        "Isolated Web Co --flag",
        "its card's text kept with it"
    );
    fill(&mut table, &mut collectors, later + ENDED_FOR);
    assert_eq!(table.rows().len(), rows - 1, "gone");
}

#[test]
fn an_ended_process_keeps_its_ended_children_under_it() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    let at = Instant::now();
    fill(&mut table, &mut collectors, at);
    let rows = table.rows().len();
    for pid in [950, 951] {
        std::fs::remove_dir_all(dir.path().join(format!("proc/{pid}"))).expect("removed");
    }
    let later = at + Duration::from_secs(1);
    fill(&mut table, &mut collectors, later);
    assert_eq!(table.rows().len(), rows, "both kept, marked");
    let find = |table: &AppTable, pid| {
        let (at, row) = table
            .rows()
            .iter()
            .enumerate()
            .find(|(_, row)| row.pid() == Some(pid))
            .expect("a row for the process");
        (u32::try_from(at).expect("a row index"), *row)
    };
    let (head, row) = find(&table, 950);
    assert_eq!(row.ended, Some(later));
    let app = table
        .row(row.parent.expect("under its app"))
        .expect("its app");
    assert_eq!((table.text(app.label), app.ended), ("firefox", None));
    let (_, child) = find(&table, 951);
    assert_eq!(child.parent, Some(head), "under its ended parent");
    assert_eq!(table.text(child.label), "Isolated Web Co");
    assert_eq!(table.children(head).count(), 1);

    // Copied, as the window copies it, the ended rows say the same.
    let mut copy = AppTable::default();
    copy.clone_from(&table);
    assert_eq!(copy, table);
    assert_eq!(command_of(&copy, 951), "Isolated Web Co --flag");

    fill(&mut table, &mut collectors, later + ENDED_FOR);
    assert_eq!(table.rows().len(), rows - 2, "both gone");
}

#[test]
fn a_copy_is_the_same_table() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    fill(&mut table, &mut collectors, Instant::now());
    let mut copy = AppTable::default();
    copy.clone_from(&table);
    assert_eq!(copy, table);
    assert_eq!(copy.apps().count(), table.apps().count());
    for pid in [900, 951] {
        assert_eq!(command_of(&copy, pid), command_of(&table, pid));
    }
    assert_eq!(command_of(&copy, 900), "firefox --flag");
}

/// The command line the card of process `pid`'s row shows.
fn command_of(table: &AppTable, pid: u32) -> &str {
    let row = table
        .rows()
        .iter()
        .find(|row| row.pid() == Some(pid))
        .expect("a row for the process");
    table.text(row.card.command)
}

#[test]
fn processes_that_cannot_be_read_leave_no_rows() {
    let mut table = AppTable::default();
    table.fill(None, VramSample::default(), Instant::now(), 600, None);
    assert!(!table.is_read());
    assert_eq!(table.rows().len(), 0);
}

#[test]
fn a_process_row_shows_its_memory_change_marked_while_young() {
    let dir = machine();
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    let start = Instant::now();
    let row_of = |table: &AppTable| {
        let (at, _) = app(table, "firefox");
        table
            .children(at)
            .find(|(_, row)| row.pid() == Some(900))
            .map(|(_, row)| (row.change, row.figures.ram))
            .expect("the first window")
    };
    fill(&mut table, &mut collectors, start);
    let (first, before) = row_of(&table);
    let first = first.expect("known from its first sample");
    assert_eq!((first.bytes, first.full), (0, false));

    // Its resident pages double, from 256 to 512.
    let stat_file = dir.path().join("proc/900/stat");
    let text = std::fs::read_to_string(&stat_file).expect("stat");
    std::fs::write(&stat_file, text.replace(" 256 ", " 512 ")).expect("written");
    fill(&mut table, &mut collectors, start + Duration::from_secs(30));
    let (young, after) = row_of(&table);
    let grown = i64::try_from(after - before).expect("a small change");
    assert!(grown > 0);
    let young = young.expect("known");
    assert_eq!(
        (young.bytes, young.full),
        (grown, false),
        "since it was seen"
    );
    for minute in 1..=10 {
        fill(
            &mut table,
            &mut collectors,
            start + Duration::from_secs(60 * minute),
        );
    }
    let full = row_of(&table).0.expect("known");
    assert_eq!((full.bytes, full.full), (grown, true), "over ten minutes");
}

#[test]
fn a_long_command_line_is_kept_to_what_a_card_shows() {
    let dir = machine();
    // Two-byte characters, so the cut falls inside one unless it is made
    // between them; 8,000 bytes, past what the probe keeps too.
    let long = format!("/opt/app/bin/app\0--x={}\0", "é".repeat(4_000));
    std::fs::write(dir.path().join("proc/900/cmdline"), &long).expect("written");
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    fill(&mut table, &mut collectors, Instant::now());
    let (firefox, _) = app(&table, "firefox");
    let (_, row) = table
        .children(firefox)
        .find(|(_, row)| row.pid() == Some(900))
        .expect("the long process");
    let command = table.text(row.card.command);
    assert!(command.len() <= CARD_TEXT && command.len() > CARD_TEXT - 4);
    assert!(command.starts_with("/opt/app/bin/app --x=éé"));
    assert!(command.ends_with("é…"), "the cut is marked: {command}");
    assert_eq!(
        table.text(row.card.cgroup),
        "app-org.mozilla.firefox-900.scope"
    );
    assert_eq!(
        table.text.len(),
        shown_text(&table),
        "the table's text is what its rows show, and nothing more"
    );
}

#[test]
fn the_text_a_table_keeps_follows_its_rows() {
    let dir = machine();
    let long = format!("/opt/app/bin/app\0--x={}\0", "x".repeat(200));
    std::fs::write(dir.path().join("proc/900/cmdline"), &long).expect("written");
    let mut collectors = collectors(dir.path());
    let mut table = AppTable::default();
    let at = Instant::now();
    fill(&mut table, &mut collectors, at);
    let with_long = table.text.len();
    assert_eq!(with_long, shown_text(&table));
    // The long one ends: once its row is gone, the text is the rest's.
    std::fs::remove_dir_all(dir.path().join("proc/900")).expect("ended");
    fill(&mut table, &mut collectors, at + ENDED_FOR * 2);
    fill(&mut table, &mut collectors, at + ENDED_FOR * 4);
    assert!(
        !table.rows().iter().any(|row| row.pid() == Some(900)),
        "gone"
    );
    assert_eq!(table.text.len(), shown_text(&table));
    assert!(table.text.len() + 200 < with_long);
}

/// The bytes of text `table`'s rows show: their labels, tags and cards.
fn shown_text(table: &AppTable) -> usize {
    table
        .rows()
        .iter()
        .map(|row| table.says(row).into_iter().map(str::len).sum::<usize>())
        .sum()
}

#[test]
fn an_apps_unit_memory_is_kept_apart_and_stays_with_its_row_when_it_ends() {
    let dir = machine();
    let root = dir.path();
    std::fs::write(
        root.join("proc/mounts"),
        "cgroup2 /sys/fs/cgroup cgroup2 rw 0 0\n",
    )
    .expect("written");
    let init = root.join("sys/fs/cgroup/init.scope");
    std::fs::create_dir_all(&init).expect("a cgroup");
    std::fs::write(init.join("memory.current"), "7000\n").expect("written");
    for (scope, bytes) in [("900", "1000"), ("950", "2000")] {
        let cgroup = root.join(format!(
            "sys/fs/cgroup{FIREFOX}/app-org.mozilla.firefox-{scope}.scope"
        ));
        std::fs::create_dir_all(&cgroup).expect("a cgroup");
        std::fs::write(cgroup.join("memory.current"), format!("{bytes}\n")).expect("written");
    }
    let mut collectors = collectors(root);
    let mut table = AppTable::default();
    let start = Instant::now();
    fill(&mut table, &mut collectors, start);
    let unit = table.unit(app(&table, "firefox").1);
    assert_eq!(
        (unit.instances, unit.charged),
        (2, Some(3_000)),
        "both scopes' memory, summed"
    );
    for row in table.rows().iter().filter(|row| row.pid().is_some()) {
        assert_eq!(table.unit(row), Unit::default(), "a process has no unit");
    }
    let other = |table: &AppTable| {
        table
            .apps()
            .find(|(_, row)| table.unit(row).charged == Some(7_000))
            .map(|(_, row)| (row.id, table.unit(row)))
            .expect("init's unit")
    };
    let init = other(&table);
    let mut copy = AppTable::default();
    copy.clone_from(&table);
    assert_eq!(copy.unit(app(&copy, "firefox").1), unit);
    assert_eq!(other(&copy), init);

    for pid in [900, 901, 950, 951] {
        std::fs::remove_dir_all(root.join(format!("proc/{pid}"))).expect("ended");
    }
    // Twice while it stays: an ended row is set aside again on each fill.
    for second in 1..=2 {
        let later = start + Duration::from_secs(second);
        fill(&mut table, &mut collectors, later);
        let (_, ended) = app(&table, "firefox");
        assert!(ended.ended.is_some(), "greyed for a while");
        assert_eq!(table.unit(ended), unit, "its unit's memory as last read");
        assert_eq!(other(&table), init, "another app keeps its own");
    }
    let later = start + Duration::from_secs(1);
    fill(&mut table, &mut collectors, later + ENDED_FOR);
    assert!(
        table
            .apps()
            .all(|(_, row)| table.text(row.label) != "firefox")
    );
}
