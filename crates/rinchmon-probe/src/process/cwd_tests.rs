//! A process's working folder, and the project it is in.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;
use crate::test_support::{FakeProcess, fake_process, scratch, write};

const REFRESH: Reads<'static> = Reads {
    waiting_of: &[],
    waiting: Part::ALL,
    memory: None,
    memory_of: &[],
    refresh: true,
    io: false,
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
fn a_folder_that_is_not_utf8_changing_to_its_lossy_spelling_is_a_change() {
    let (dir, source) = with_repo();
    for folder in [&b"repo/\xff"[..], "repo/\u{fffd}".as_bytes()] {
        std::fs::create_dir_all(dir.path().join(OsStr::from_bytes(folder))).expect("made");
    }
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

    // Read as text the two are the same, but the folder changed: the
    // repository is looked for again, and is gone.
    std::fs::remove_dir_all(dir.path().join("repo/.git")).expect("removed");
    relink_cwd(&dir, 80, "/repo/\u{fffd}".as_bytes());
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(processes[0].cwd(), Ok("/repo/\u{fffd}"));
    assert_eq!(processes[0].project(), None);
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

#[test]
fn a_repository_whose_folder_is_not_utf8_is_found() {
    let (dir, source) = scratch();
    write(&dir, "repo/x/.git/HEAD", "ref: refs/heads/main\n");
    std::fs::rename(
        dir.path().join("repo/x"),
        dir.path().join(OsStr::from_bytes(b"repo/\xff")),
    )
    .expect("renamed");
    fake_process(
        &dir,
        &FakeProcess {
            pid: 84,
            cwd: Some("/repo"),
            ..FakeProcess::default()
        },
    );
    relink_cwd(&dir, 84, b"/repo/\xff");
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(
        processes[0].project().map(|p| p.name.as_str()),
        Some("\u{fffd}"),
        "the folder itself, not the one above"
    );
}

#[test]
fn a_chrooted_folder_is_looked_up_below_its_root() {
    let (dir, source) = scratch();
    write(
        &dir,
        "srv/jail/src/tool/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    chrooted(&dir, 85, "srv/jail/src/tool");
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(
        processes[0].project().map(|p| p.name.as_str()),
        Some("tool")
    );
}

#[test]
fn a_sample_that_fails_has_seen_nothing_end() {
    let (dir, source) = scratch();
    fake_process(&dir, &FakeProcess::default());
    let mut reader = ProcessReader::new(&source);
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    std::fs::remove_dir_all(dir.path().join("proc/100")).expect("removed");
    reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    assert_eq!(reader.ended(), [(100, 1_000)]);
    std::fs::remove_dir_all(dir.path().join("proc")).expect("removed");
    assert!(reader.sample(Instant::now(), &Reads::default()).is_err());
    assert_eq!(reader.ended(), [], "not the sample before's");
}

/// A process chrooted at `<scratch>/srv/jail`, working in `<scratch>/cwd`.
fn chrooted(dir: &tempfile::TempDir, pid: u32, cwd: &str) {
    let cwd = dir.path().join(cwd);
    fake_process(
        dir,
        &FakeProcess {
            pid,
            cwd: Some(cwd.to_str().expect("a UTF-8 scratch path")),
            ..FakeProcess::default()
        },
    );
    let root = dir.path().join(format!("proc/{pid}/root"));
    std::fs::remove_file(&root).expect("removed");
    std::os::unix::fs::symlink(dir.path().join("srv/jail"), root).expect("linked");
}

#[test]
fn a_chroot_root_only_matches_whole_folders() {
    let (dir, source) = scratch();
    // `/srv/jailx/src` is outside the root `/srv/jail`: taking `/srv/jail`
    // off it would wrongly look in the root's `x/src`.
    write(&dir, "srv/jail/x/src/.git/HEAD", "ref: refs/heads/main\n");
    std::fs::create_dir_all(dir.path().join("srv/jailx/src")).expect("made");
    chrooted(&dir, 87, "srv/jailx/src");
    let mut reader = ProcessReader::new(&source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    assert_eq!(processes[0].project(), None);
}

/// The project of a process with `HOME` set to `home`, working in `cwd`.
fn project_with_home(
    dir: &tempfile::TempDir,
    source: &Source,
    home: &str,
    cwd: &str,
) -> Option<String> {
    fake_process(
        dir,
        &FakeProcess {
            pid: 90,
            cwd: Some(cwd),
            ..FakeProcess::default()
        },
    );
    write(
        dir,
        "proc/90/environ",
        &format!("LANG=C\0HOME={home}\0PATH=/bin\0"),
    );
    let mut reader = ProcessReader::new(source);
    let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
    processes[0].project().map(|project| project.name.clone())
}

#[test]
fn a_repository_at_or_above_home_is_no_project() {
    let (dir, source) = scratch();
    write(&dir, "home/kim/.git/HEAD", "ref: refs/heads/main\n");
    write(
        &dir,
        "home/kim/dev/tool/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    std::fs::create_dir_all(dir.path().join("home/kim/notes")).expect("made");
    assert_eq!(
        project_with_home(&dir, &source, "/home/kim", "/home/kim/notes"),
        None,
        "a home folder kept in git"
    );
    assert_eq!(
        project_with_home(&dir, &source, "/home/kim", "/home/kim/dev/tool"),
        Some("tool".to_owned()),
        "a repository inside it still is one"
    );
    assert_eq!(
        project_with_home(&dir, &source, "/home/kim/", "/home/kim"),
        None,
        "however HOME is written"
    );
    assert_eq!(
        project_with_home(&dir, &source, "/home/kimberly", "/home/kim/notes"),
        Some("kim".to_owned()),
        "another user's home is not above this one"
    );
}

#[test]
fn a_repository_holding_home_or_at_the_root_is_no_project() {
    let (dir, source) = scratch();
    write(&dir, ".git/HEAD", "ref: refs/heads/main\n");
    std::fs::create_dir_all(dir.path().join("srv/data")).expect("made");
    write(&dir, "home/.git/HEAD", "ref: refs/heads/main\n");
    std::fs::create_dir_all(dir.path().join("home/kim")).expect("made");
    assert_eq!(
        project_with_home(&dir, &source, "/home/kim", "/home/kim"),
        None,
        "above home"
    );
    assert_eq!(
        project_with_home(&dir, &source, "/home/kim", "/srv/data"),
        None,
        "the root, even without a home below it"
    );
}

#[test]
fn a_chroot_home_is_its_own() {
    let (dir, source) = scratch();
    write(
        &dir,
        "srv/jail/home/kim/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    write(&dir, "srv/jail/.git/HEAD", "ref: refs/heads/main\n");
    std::fs::create_dir_all(dir.path().join("srv/jail/opt")).expect("made");
    let mut reader = ProcessReader::new(&source);
    for (pid, cwd, why) in [
        (
            91,
            "srv/jail/home/kim",
            "its home, as seen inside the chroot",
        ),
        (92, "srv/jail/opt", "the chroot's own root"),
    ] {
        chrooted(&dir, pid, cwd);
        write(&dir, &format!("proc/{pid}/environ"), "HOME=/home/kim\0");
        let processes = reader.sample(Instant::now(), &REFRESH).expect("lists");
        let process = processes.iter().find(|p| p.pid() == pid).expect("listed");
        assert_eq!(process.project(), None, "{why}");
    }
}
