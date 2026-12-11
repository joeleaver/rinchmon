//! Command lines: kept to their first [`CMDLINE_KEPT`] bytes, the cut
//! said, and a buffer reused by process after process kept near what it
//! holds.

use std::time::Instant;

use super::super::files::fit;
use super::super::{CMDLINE_KEPT, Process, ProcessReader, Reads};
use crate::test_support::{FakeProcess, fake_process, scratch, write};

fn sample(reader: &mut ProcessReader) -> &[Box<Process>] {
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists")
}

fn find(processes: &[Box<Process>], pid: u32) -> &Process {
    processes
        .iter()
        .find(|process| process.pid() == pid)
        .expect("listed")
}

#[test]
fn a_command_line_that_fits_is_kept_whole() {
    let (dir, source) = scratch();
    let args = ["/usr/bin/python3", "-m", "http.server"];
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            args: &args,
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let process = find(sample(&mut reader), 10);
    assert_eq!(process.cmdline(), Ok("/usr/bin/python3\0-m\0http.server"));
    assert!(!process.cmdline_cut());
    assert_eq!(process.args().collect::<Vec<_>>(), args);
}

#[test]
fn a_long_command_line_is_cut_between_characters_and_says_so() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    // A Java program's class path: 48 KiB of two-byte characters, so the
    // cut falls inside one unless it is made between them.
    let path = "é".repeat(24 * 1_024);
    let text = format!("java\0-cp\0{path}\0Main\0");
    write(&dir, "proc/10/cmdline", &text);
    let mut reader = ProcessReader::new(&source);
    let process = find(sample(&mut reader), 10);
    let kept = process.cmdline().expect("read");
    assert!(kept.len() <= CMDLINE_KEPT && kept.len() >= CMDLINE_KEPT - 1);
    assert!(kept.starts_with("java\0-cp\0éé"));
    assert!(process.cmdline_cut());
    assert!(
        process.cmdline.capacity() <= CMDLINE_KEPT,
        "the buffer is the cut's size"
    );
    // The argument the cut fell in is left out of the arguments.
    assert_eq!(process.args().collect::<Vec<_>>(), ["java", "-cp"]);
}

#[test]
fn a_rewritten_title_cut_keeps_its_whole_words() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    let flags = " --enable-features=Feature".repeat(400);
    write(
        &dir,
        "proc/10/cmdline",
        &format!("/opt/chrome/chrome --type=renderer{flags}"),
    );
    let mut reader = ProcessReader::new(&source);
    let process = find(sample(&mut reader), 10);
    assert!(process.cmdline_cut());
    let args: Vec<&str> = process.args().collect();
    assert_eq!(args.len(), 1, "one argument, as the kernel gave it");
    assert!(args[0].starts_with("/opt/chrome/chrome --type=renderer "));
    assert!(
        args[0].ends_with(" --enable-features=Feature"),
        "whole words only"
    );
}

#[test]
fn exactly_the_kept_length_is_not_cut() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    let arg = "a".repeat(CMDLINE_KEPT);
    write(&dir, "proc/10/cmdline", &format!("{arg}\0"));
    let mut reader = ProcessReader::new(&source);
    let process = find(sample(&mut reader), 10);
    assert_eq!(process.cmdline().map(str::len), Ok(CMDLINE_KEPT));
    assert!(!process.cmdline_cut());
}

#[test]
fn a_process_kept_for_reuse_holds_no_more_than_its_next_command_line() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    write(
        &dir,
        "proc/10/cmdline",
        &format!("{}\0", "x".repeat(10_000)),
    );
    let mut reader = ProcessReader::new(&source);
    sample(&mut reader);
    // It ends, and a new process takes the one kept for reuse.
    std::fs::remove_dir_all(dir.path().join("proc/10")).expect("ended");
    sample(&mut reader);
    let args = ["/bin/sh"];
    fake_process(
        &dir,
        &FakeProcess {
            pid: 20,
            args: &args,
            start_ticks: 2_000,
            ..FakeProcess::default()
        },
    );
    let process = find(sample(&mut reader), 20);
    assert_eq!(process.cmdline(), Ok("/bin/sh"));
    assert!(
        process.cmdline.capacity() <= 64,
        "{}",
        process.cmdline.capacity()
    );
}

#[test]
fn a_buffer_is_fitted_to_what_it_takes() {
    let mut buffer = String::with_capacity(4_096);
    fit(&mut buffer, 100);
    assert!((100..=200).contains(&buffer.capacity()), "shrunk");
    fit(&mut buffer, 90);
    let fitted = buffer.capacity();
    assert!(fitted >= 90, "a buffer that fits is left alone");
    fit(&mut buffer, 1_000);
    assert!(buffer.capacity() >= 1_000, "grown");
    let mut small = String::with_capacity(40);
    fit(&mut small, 1);
    assert_eq!(small.capacity(), 40, "too small to be worth shrinking");
}

#[test]
fn a_cut_just_before_a_separator_keeps_the_last_argument() {
    let (dir, source) = scratch();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 10,
            ..FakeProcess::default()
        },
    );
    // "java\0" and an argument that ends exactly where the cut falls.
    let last = "x".repeat(CMDLINE_KEPT - "java\0".len());
    write(&dir, "proc/10/cmdline", &format!("java\0{last}\0Main\0"));
    let mut reader = ProcessReader::new(&source);
    let process = find(sample(&mut reader), 10);
    assert!(process.cmdline_cut());
    assert_eq!(process.args().collect::<Vec<_>>(), ["java", last.as_str()]);
}
