//! A process's memory: resident on every sample, proportional once read
//! and for the processes asked for, read a part of the processes at a
//! time, and its swap kept fresh when the proportional figure cannot be
//! read.

use super::*;
use crate::test_support::{FakeProcess, desktop, fake_process, scratch, write};

/// A process with a captured `smaps_rollup`.
const SESSION: u32 = 2_537_086;

fn find(processes: &[Box<Process>], pid: u32) -> &Process {
    processes
        .iter()
        .find(|process| process.pid() == pid)
        .expect("in the fixture")
}

#[test]
fn ram_is_proportional_once_read() {
    let mut reader = ProcessReader::new(&desktop());
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let session = find(processes, SESSION);
    assert!(!session.proportional(), "not read yet");
    assert_eq!(
        session.ram(),
        47_343 * rustix::param::page_size() as u64,
        "the resident memory in `stat` stands in"
    );
    assert_eq!(session.swap(), 11_152 * 1_024, "VmSwap stands in");

    let reads = Reads {
        memory: Some(Part {
            index: SESSION % 3,
            of: 3,
        }),
        ..Reads::default()
    };
    reader.sample(Instant::now(), &reads).expect("lists");
    // Kept on the samples that read other parts.
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let session = find(processes, SESSION);
    assert!(session.proportional());
    assert_eq!(session.ram(), 62_672 * 1_024, "Pss");
    assert_eq!(session.swap(), 11_152 * 1_024, "SwapPss");
    let other = processes
        .iter()
        .find(|process| process.pid() % 3 != SESSION % 3 && !process.stat().kernel_thread)
        .expect("one in another part");
    assert!(!other.proportional(), "in another part");
}

#[test]
fn parts_cover_every_process_once() {
    let parts: Vec<_> = (7..12).map(|sample| Part::of_sample(sample, 5)).collect();
    for pid in 0..100 {
        assert_eq!(
            parts.iter().filter(|part| part.holds(pid)).count(),
            1,
            "pid {pid}"
        );
    }
    assert!(Part::ALL.holds(12_345));
    assert_eq!(Part::of_sample(3, 0), Part::ALL, "no parts is one");
}

#[test]
fn memory_is_read_only_for_the_rows_asked_for() {
    let mut reader = ProcessReader::new(&desktop());
    let at = Instant::now();
    let reads = Reads {
        memory_of: &[SESSION],
        ..Reads::default()
    };
    let processes = reader.sample(at, &reads).expect("lists");
    let (read_at, detail) = find(processes, SESSION).memory().expect("asked for");
    assert_eq!(read_at, at);
    assert_eq!(detail.map(|detail| detail.pss), Ok(62_672 * 1_024));
    assert!(
        processes
            .iter()
            .filter(|process| process.pid() != SESSION)
            .all(|process| process.memory().is_none())
    );
}

#[test]
fn resident_memory_every_sample_and_status_with_proportional_memory() {
    let (dir, source) = scratch();
    let shell = FakeProcess {
        pid: 50,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    fake_process(&dir, &shell);
    let rollup = "Rss: 4096 kB\nPss: 2048 kB\n";
    write(&dir, "proc/50/smaps_rollup", rollup);
    let mut reader = ProcessReader::new(&source);
    let memory = Reads {
        memory_of: &[50],
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert_eq!(processes[0].resident(), 4 << 20);
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(4 << 20));
    let grown = |rss_kib| {
        fake_process(&dir, &FakeProcess { rss_kib, ..shell });
        write(&dir, "proc/50/smaps_rollup", rollup);
    };
    grown(8_192);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].resident(), 8 << 20, "from `stat`");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(4 << 20),
        "`status` is not read again on every sample"
    );
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(4 << 20),
        "nor when the folders are, for a process measured"
    );
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(8 << 20),
        "but with its proportional memory"
    );
}

#[test]
fn a_process_whose_proportional_memory_cannot_be_read_has_its_swap_refreshed() {
    let (dir, source) = scratch();
    // No `smaps_rollup`: another user's process, without privilege.
    let daemon = FakeProcess {
        pid: 60,
        rss_kib: 4_096,
        ..FakeProcess::default()
    };
    fake_process(&dir, &daemon);
    let mut reader = ProcessReader::new(&source);
    let memory = Reads {
        memory_of: &[60],
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &memory).expect("lists");
    assert!(
        processes[0]
            .memory()
            .is_some_and(|(_, detail)| detail.is_err())
    );
    fake_process(
        &dir,
        &FakeProcess {
            rss_kib: 8_192,
            ..daemon
        },
    );
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(processes[0].status().map(|status| status.rss), Ok(4 << 20));
    let refresh = Reads {
        refresh: true,
        ..Reads::default()
    };
    let processes = reader.sample(Instant::now(), &refresh).expect("lists");
    assert_eq!(
        processes[0].status().map(|status| status.rss),
        Ok(8 << 20),
        "its swap and memory parts come from `status` alone, so a refresh reads it"
    );
}
