use std::fmt::Write as _;

use super::*;
use crate::test_support::fixture;

/// A file of process `pid` of fixture `machine`.
fn read(machine: &str, pid: u32, name: &str) -> String {
    std::fs::read_to_string(fixture(machine).proc_path(format!("{pid}/{name}"))).unwrap()
}

const KIB: u64 = 1024;

#[test]
fn a_captured_rollup_gives_the_proportional_and_unique_figures() {
    let rollup = parse_rollup(&read("detail-own-process", 1_700_532, "smaps_rollup")).unwrap();
    assert_eq!(rollup.pss, 8_520 * KIB);
    assert_eq!(rollup.pss_anon, Some(6_000 * KIB));
    assert_eq!(rollup.pss_file, Some(2_520 * KIB));
    assert_eq!(rollup.pss_shmem, Some(0));
    // Private_Clean and Private_Dirty together.
    let text = read("detail-own-process", 1_700_532, "smaps_rollup");
    let private: u64 = text
        .lines()
        .filter(|line| line.starts_with("Private_Clean:") || line.starts_with("Private_Dirty:"))
        .map(|line| {
            line.split_ascii_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u64>()
                .unwrap()
        })
        .sum();
    assert_eq!(rollup.uss, private * KIB);
    assert_eq!(rollup.swap_pss, 0);
}

#[test]
fn a_rollup_before_linux_5_9_has_no_proportional_parts() {
    let rollup = parse_rollup(&read("doc-detail", 5_000, "smaps_rollup")).unwrap();
    assert_eq!(rollup.pss, 1_536 * KIB);
    assert_eq!(rollup.pss_anon, None);
    assert_eq!(rollup.pss_file, None);
    assert_eq!(rollup.uss, 1_280 * KIB);
    assert_eq!(rollup.swap_pss, 384 * KIB);
}

#[test]
fn an_empty_rollup_is_all_zero() {
    assert_eq!(parse_rollup(""), Ok(Rollup::default()));
}

#[test]
fn a_malformed_rollup_names_its_line() {
    let error = parse_rollup("Rss: 4 kB\nPss: lots kB\n").unwrap_err();
    assert_eq!(error.line, 2);
}

#[test]
fn captured_mappings_are_grouped_by_name_largest_first() {
    let text = read("detail-own-process", 1_700_532, "smaps");
    let mut mappings = Mappings::default();
    mappings.parse(&text).unwrap();
    let headers = text
        .lines()
        .filter(|line| !line.split_ascii_whitespace().next().unwrap().ends_with(':'))
        .count();
    assert_eq!(mappings.mapping_count, headers);
    assert_eq!(mappings.groups.len(), mappings.group_count);
    // Every mapping is in a group, and every group's sizes add up.
    let count: u32 = mappings.groups.iter().map(|group| group.count).sum();
    assert_eq!(count as usize, headers);
    let rss: u64 = text
        .lines()
        .filter_map(|line| line.strip_prefix("Rss:"))
        .map(|kib| kib.trim().trim_end_matches(" kB").parse::<u64>().unwrap() * KIB)
        .sum();
    assert_eq!(
        mappings.groups.iter().map(|group| group.rss).sum::<u64>(),
        rss
    );
    assert!(
        mappings
            .groups
            .windows(2)
            .all(|pair| pair[0].pss >= pair[1].pss)
    );
    let group = |name: &str| {
        *mappings
            .groups
            .iter()
            .find(|group| mappings.texts.get(group.name) == name)
            .unwrap()
    };
    let libc = group("/usr/lib/x86_64-linux-gnu/libc.so.6");
    assert_eq!(libc.count, 5);
    assert_eq!(libc.backing, Backing::File);
    assert_eq!(group("[heap]").backing, Backing::Heap);
    assert_eq!(group("[stack]").backing, Backing::Stack);
    assert_eq!(group("[vdso]").backing, Backing::Kernel);
    assert_eq!(group("").backing, Backing::Anonymous);
}

#[test]
fn names_from_the_documentation_are_kept_whole_and_classed() {
    let mut mappings = Mappings::default();
    mappings.parse(&read("doc-detail", 5_000, "smaps")).unwrap();
    assert_eq!(mappings.mapping_count, 9);
    assert_eq!(mappings.group_count, 8);
    let named: Vec<(&str, Backing, u32, u64)> = mappings
        .groups
        .iter()
        .map(|group| {
            (
                mappings.texts.get(group.name),
                group.backing,
                group.count,
                group.pss / KIB,
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            ("[heap]", Backing::Heap, 1, 900),
            ("", Backing::Anonymous, 1, 400),
            ("/usr/bin/server", Backing::File, 2, 304),
            ("/memfd:wayland-shm (deleted)", Backing::Shared, 1, 128),
            ("[anon:arena]", Backing::Anonymous, 1, 100),
            ("/usr/share/fonts/a font.ttf", Backing::File, 1, 30),
            ("[stack]", Backing::Stack, 1, 24),
            ("[vdso]", Backing::Kernel, 1, 0),
        ]
    );
    let server = mappings.groups[2];
    assert_eq!(server.size, 0x80_000);
    assert_eq!(mappings.groups[0].swap, 256 * KIB);
}

#[test]
fn what_backs_a_mapping_follows_its_name() {
    assert_eq!(Backing::of("/dev/shm/pulse-shm-1"), Backing::Shared);
    assert_eq!(Backing::of("/SYSV00000000 (deleted)"), Backing::Shared);
    assert_eq!(Backing::of("[anon_shmem:gpu]"), Backing::Shared);
    assert_eq!(Backing::of("/dev/zero (deleted)"), Backing::Shared);
    assert_eq!(Backing::of("/dev/zero"), Backing::File);
    assert_eq!(Backing::of("[stack:1234]"), Backing::Stack);
    assert_eq!(Backing::of("[vvar]"), Backing::Kernel);
    assert_eq!(Backing::of("[uprobes]"), Backing::Kernel);
}

#[test]
fn only_the_largest_groups_are_kept_and_all_are_counted() {
    let mut text = String::new();
    for index in 0..MAPPING_GROUPS_KEPT + 50 {
        let start = 0x1000_0000 + index * 0x1000;
        let _written = write!(
            text,
            "{start:x}-{:x} r--p 00000000 08:01 {index} /lib/{index}.so\nRss: 4 kB\nPss: {index} kB\n",
            start + 0x1000
        );
    }
    let mut mappings = Mappings::default();
    mappings.parse(&text).unwrap();
    assert_eq!(mappings.group_count, MAPPING_GROUPS_KEPT + 50);
    assert_eq!(mappings.groups.len(), MAPPING_GROUPS_KEPT);
    let last = MAPPING_GROUPS_KEPT + 49;
    assert_eq!(
        mappings.texts.get(mappings.groups[0].name),
        format!("/lib/{last}.so")
    );
    assert_eq!(mappings.groups[MAPPING_GROUPS_KEPT - 1].pss, 50 * KIB);
}

#[test]
fn malformed_mappings_name_their_line_and_leave_nothing() {
    let mut mappings = Mappings::default();
    mappings
        .parse("00400000-00401000 r--p 00000000 08:01 7 /bin/a\nRss: 4 kB\n")
        .unwrap();
    assert_eq!(mappings.groups.len(), 1);
    assert_eq!(
        mappings.parse("Rss: 4 kB\n").unwrap_err().line,
        1,
        "a field before any mapping"
    );
    assert_eq!(mappings.groups, []);
    assert_eq!(
        mappings
            .parse("00400000-00401000 r--p 00000000 08:01 7 /bin/a\nRss: x kB\n")
            .unwrap_err()
            .line,
        2
    );
    assert_eq!(
        mappings.parse("zz-00401000 r--p 0 0 0\n").unwrap_err().line,
        1
    );
    assert_eq!(mappings.group_count, 0);
}
