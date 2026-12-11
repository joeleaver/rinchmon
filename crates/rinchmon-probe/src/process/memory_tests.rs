//! A process's memory: proportional once read, resident until then, and
//! read a part of the processes at a time.

use super::*;
use crate::test_support::desktop;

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
