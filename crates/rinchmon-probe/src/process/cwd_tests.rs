//! A process's working folder, and the project it is in.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;
use crate::test_support::{FakeProcess, fake_process, scratch, write};

const REFRESH: Reads<'static> = Reads {
    waiting: false,
    memory: false,
    memory_of: &[],
    refresh: true,
};

/// A scratch system with a repository at `/repo`.
fn with_repo() -> (tempfile::TempDir, Source) {
    let (dir, source) = scratch();
    write(&dir, "repo/.git/HEAD", "ref: refs/heads/main\n");
    std::fs::create_dir_all(dir.path().join("repo/src")).expect("made");
    (dir, source)
}

fn relink_cwd(dir: &tempfile::TempDir, pid: u32, target: &[u8]) {
    let link = dir.path().join(format!("proc/{pid}/cwd"));
    std::fs::remove_file(&link).expect("removed");
    std::os::unix::fs::symlink(OsStr::from_bytes(target), link).expect("linked");
}

#[test]
fn a_folder_that_is_not_utf8_is_looked_up_once() {
    let (dir, source) = with_repo();
    std::fs::create_dir_all(dir.path().join(OsStr::from_bytes(b"repo/\xff"))).expect("made");
    fake_process(
        &dir,
        &FakeProcess {
            pid: 80,
            cwd: Some("/repo"),
            ..FakeProcess::default()
        },
    );
    relink_cwd(&dir, 80, b"/repo/\xff");
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(processes[0].cwd(), Ok("/repo/\u{fffd}"));
    assert_eq!(
        processes[0].project().map(|p| p.name.as_str()),
        Some("repo")
    );

    // Unchanged, so the repository is not looked for again: removing it
    // does not show.
    std::fs::remove_dir_all(dir.path().join("repo/.git")).expect("removed");
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(
        processes[0].project().map(|p| p.name.as_str()),
        Some("repo")
    );
}

#[test]
fn a_deleted_folder_is_in_no_project() {
    let (dir, source) = with_repo();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 81,
            cwd: Some("/repo/src (deleted)"),
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(processes[0].cwd(), Ok("/repo/src (deleted)"));
    assert_eq!(processes[0].project(), None, "not the repository above it");
}

#[test]
fn a_folder_that_can_no_longer_be_read_has_no_project() {
    let (dir, source) = with_repo();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 82,
            cwd: Some("/repo/src"),
            ..FakeProcess::default()
        },
    );
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert!(processes[0].project().is_some());
    std::fs::remove_file(dir.path().join("proc/82/cwd")).expect("removed");
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert!(processes[0].cwd().is_err());
    assert_eq!(processes[0].project(), None);
}

#[test]
fn a_folder_is_looked_up_in_the_process_own_root() {
    let (dir, source) = with_repo();
    fake_process(
        &dir,
        &FakeProcess {
            pid: 83,
            cwd: Some("/repo/src"),
            ..FakeProcess::default()
        },
    );
    // In a container whose root holds no repository at `/repo`.
    let container = dir.path().join("container");
    std::fs::create_dir_all(container.join("repo/src")).expect("made");
    let root = dir.path().join("proc/83/root");
    std::fs::remove_file(&root).expect("removed");
    std::os::unix::fs::symlink(&container, root).expect("linked");
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(processes[0].project(), None, "not the host's repository");
}
