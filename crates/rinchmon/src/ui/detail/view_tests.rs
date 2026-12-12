use std::io::ErrorKind;
use std::time::Instant;

use rinchmon_probe::Source;
use rinchmon_probe::Unavailable;
use rinchmon_probe::detail::{Detail, DetailReader, Gap, Section};

use super::super::rows::size;
use super::{Fact, Listed, Note, View};

/// A server, a kernel thread and a zombie, built from `proc(5)`.
const DOC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/doc-detail"
);

/// The server: pid 5000, started at tick 1234.
const SERVER: (u32, u64) = (5000, 1234);

/// Every section past History.
const ALL: [Section; 5] = [
    Section::Memory,
    Section::Files,
    Section::Threads,
    Section::Environment,
    Section::Limits,
];

/// `process` as read after showing each of `sections`.
fn read(process: (u32, u64), sections: &[Section]) -> View {
    let mut reader = DetailReader::new(&Source::at(DOC));
    let mut detail = Detail::default();
    for &section in sections {
        reader.read(process, section, &mut detail, Instant::now());
    }
    View::of(&detail)
}

/// A list's rows, each as `describe` writes it.
fn rows<T>(list: &Listed<T>, describe: impl Fn(&T) -> String) -> Vec<String> {
    list.rows.iter().map(|keyed| describe(&keyed.row)).collect()
}

/// Facts as "label value".
fn facts(facts: &[Fact]) -> Vec<String> {
    facts
        .iter()
        .map(|fact| format!("{} {}", fact.label, fact.value))
        .collect()
}

#[test]
fn nothing_is_shown_until_it_is_read() {
    let view = View::default();
    assert_eq!(view.process, None);
    assert_eq!(view.files, Err(Note::Loading));
    assert_eq!(Note::Loading.to_string(), "Loading…");
    // Only the memory was read: the rest still loads.
    let view = read(SERVER, &[Section::Memory]);
    assert!(view.status.is_ok() && view.mappings.is_ok());
    assert_eq!(view.files, Err(Note::Loading));
    assert_eq!(view.limits, Err(Note::Loading));
}

#[test]
fn memory_shows_its_parts_and_its_mappings_largest_first() {
    let view = read(SERVER, &ALL);
    assert_eq!(
        view.cgroup.as_deref(),
        Ok("/system.slice/example.service (cgroup v1)")
    );
    let status = view.status.expect("status read");
    assert_eq!(
        facts(&status),
        [
            "Resident 2.0 MiB",
            "Anonymous 1.0 MiB",
            "File-backed 768.0 KiB",
            "Shared 256.0 KiB",
            "Swap 512.0 KiB"
        ]
    );
    // A rollup from before Linux 5.9 has no PSS parts: they are left out,
    // not shown as zero.
    let rollup = view.rollup.expect("rollup read");
    assert_eq!(
        facts(&rollup),
        [
            "Proportional (PSS) 1.5 MiB",
            "Unique (USS) 1.2 MiB",
            "Swap, proportional 384.0 KiB"
        ]
    );
    let mappings = view.mappings.expect("mappings read");
    assert_eq!(mappings.summary, "9 mappings of 8 names");
    assert_eq!(mappings.cut, None);
    assert_eq!(
        rows(&mappings, |row| format!(
            "{} {} ×{} {}",
            row.name, row.backing, row.count, row.pss
        )),
        [
            "[heap] heap ×1 900.0 KiB",
            "anonymous anonymous ×1 400.0 KiB",
            "/usr/bin/server file ×2 304.0 KiB",
            "/memfd:wayland-shm (deleted) shared ×1 128.0 KiB",
            "[anon:arena] anonymous ×1 100.0 KiB",
            "/usr/share/fonts/a font.ttf file ×1 30.0 KiB",
            "[stack] stack ×1 24.0 KiB",
            "[vdso] kernel ×1 0 B",
        ]
    );
}

#[test]
fn files_name_sockets_by_protocol_state_and_ends() {
    let files = read(SERVER, &ALL).files.expect("files read");
    assert_eq!(files.summary, "14 open");
    assert_eq!(
        rows(&files, |row| format!(
            "{} {} {}",
            row.fd, row.kind, row.target
        )),
        [
            "3 socket TCP listening 0.0.0.0:80",
            "4 socket TCP close wait 192.168.1.2:80 → 192.168.1.100:54321",
            "5 socket TCP6 established [2001:db8::1]:443 → [2001:db8::10]:50000",
            "6 socket raw IP, protocol 1 unconnected 0.0.0.0",
            "7 socket Unix seqpacket listening /run/server.sock",
            "8 socket Unix stream connected",
            "9 socket netlink kobject_uevent port 5000",
            "10 socket socket:[9999]",
            "11 file /var/log/server.log",
            "12 anon anon_inode:[timerfd]",
            "13 other net:[4026531840]",
            "14 file /dev/null",
            "15 socket Unix stream connected",
            "16 socket TCP close wait 192.168.1.2:80 → 192.168.1.100:54321",
        ]
    );
}

#[test]
fn threads_environment_and_limits_are_listed() {
    let view = read(SERVER, &ALL);
    let threads = view.threads.expect("threads read");
    assert_eq!(threads.summary, "2 threads");
    // One read has nothing to measure CPU against.
    assert_eq!(
        rows(&threads, |row| format!(
            "{} {} {} {}",
            row.tid, row.name, row.state, row.cpu
        )),
        ["5000 server sleeping –", "5001 worker one running –"]
    );
    let environment = view.environment.expect("environment read");
    assert_eq!(
        rows(&environment, |row| format!("{}={}", row.name, row.value)),
        ["HOME=/var/lib/server", "NOEQUALS=", "RUST_LOG=info"]
    );
    let limits = view.limits.expect("limits read");
    assert_eq!(limits.summary, "16 limits");
    let limits = rows(&limits, |row| {
        format!("{}: {} / {}", row.name, row.soft, row.hard)
    });
    assert!(
        limits.contains(&"Max open files: 1024 files / 4096 files".to_owned()),
        "{limits:?}"
    );
    assert!(
        limits.contains(&"Max stack size: 8.0 MiB / unlimited".to_owned()),
        "{limits:?}"
    );
    assert!(
        limits.contains(&"Max nice priority: 0 / 0".to_owned()),
        "{limits:?}"
    );
}

#[test]
fn a_kernel_threads_refused_reads_say_it_is_a_kernel_thread() {
    // Its rollup failed to read (the fixture's stand-in for ESRCH); as a
    // user, its fd/ and environ refuse too. Neither is the reason to show.
    let mut reader = DetailReader::new(&Source::at(DOC));
    let mut detail = Detail::default();
    for section in [Section::Memory, Section::Files, Section::Environment] {
        reader.read((4242, 50), section, &mut detail, Instant::now());
    }
    assert!(
        detail.rollup.gap.is_some(),
        "the fixture refuses the rollup"
    );
    let refused = Gap::Unavailable(Unavailable::Unreadable(ErrorKind::PermissionDenied));
    detail.files.gap = Some(refused);
    detail.environment.gap = Some(refused);
    let view = View::of(&detail);
    assert_eq!(view.rollup.map(|_| ()), Err(Note::KernelThread));
    assert_eq!(view.files.map(|_| ()), Err(Note::KernelThread));
    assert_eq!(view.environment.map(|_| ()), Err(Note::KernelThread));
    // Still loading, or ended, is said as it is.
    detail.files.gap = Some(Gap::NotRead);
    detail.environment.gap = Some(Gap::Ended);
    let view = View::of(&detail);
    assert_eq!(view.files.map(|_| ()), Err(Note::Loading));
    assert_eq!(view.environment.map(|_| ()), Err(Note::Ended));
}

#[test]
fn a_kernel_thread_has_no_memory_files_or_environment_of_its_own() {
    let view = read((4242, 50), &ALL);
    for part in [
        &view.status.clone().map(|_| ()),
        &view.rollup.clone().map(|_| ()),
    ] {
        assert_eq!(*part, Err(Note::KernelThread));
    }
    assert_eq!(view.mappings.map(|_| ()), Err(Note::KernelThread));
    assert_eq!(view.files.map(|_| ()), Err(Note::KernelThread));
    assert_eq!(view.environment.map(|_| ()), Err(Note::KernelThread));
    // Its threads and limits are its own: one thread, itself.
    assert_eq!(
        view.threads.map(|threads| threads.summary),
        Ok("1 thread".into())
    );
    assert!(view.limits.is_ok());
    assert!(
        Note::KernelThread
            .to_string()
            .starts_with("A kernel thread has no memory")
    );
}

#[test]
fn an_ended_process_says_so_everywhere() {
    // A zombie has ended; so has a pid now another process's.
    for process in [(6000, 2000), (5000, 999)] {
        let view = read(process, &ALL);
        assert!(view.ended, "{process:?}");
        assert_eq!(view.cgroup, Err(Note::Ended));
        assert_eq!(view.files.map(|_| ()), Err(Note::Ended));
        assert_eq!(view.limits.map(|_| ()), Err(Note::Ended));
    }
    assert_eq!(Note::Ended.to_string(), "The process has ended.");
}

#[test]
fn what_cannot_be_read_says_why() {
    let denied = Note::Unavailable(Unavailable::Unreadable(ErrorKind::PermissionDenied));
    assert!(
        denied.to_string().starts_with("Not available: "),
        "{denied}"
    );
    assert!(denied.to_string().contains("permission"), "{denied}");
}

#[test]
fn rows_are_keyed_by_their_place_and_content() {
    let first = read(SERVER, &ALL).files.expect("files read");
    let again = read(SERVER, &ALL).files.expect("files read");
    let keys = |list: &Listed<_>| list.rows.iter().map(|row| row.key).collect::<Vec<u64>>();
    assert_eq!(keys(&first), keys(&again), "the same rows keep their keys");
    let mut unique = keys(&first);
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), first.rows.len(), "no two rows share a key");
}

#[test]
fn sizes_are_written_in_binary_units() {
    assert_eq!(size(0), "0 B");
    assert_eq!(size(1536), "1.5 KiB");
    assert_eq!(size(3 << 30), "3.0 GiB");
}
