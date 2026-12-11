use std::process::{Child, Command};

use super::*;

/// A process that sleeps until it is killed.
fn sleeper() -> Child {
    Command::new("sleep")
        .arg("600")
        .spawn()
        .expect("sleep runs")
}

/// The path of `child`'s `stat`.
fn stat_of(child: &Child) -> String {
    format!("/proc/{}/stat", child.id())
}

/// The pid a `stat` names, its first field.
fn pid_in(stat: &str) -> u32 {
    stat.split(' ').next().unwrap().parse().unwrap()
}

#[test]
fn the_limit_is_raised_to_the_hard_one_or_the_cap() {
    assert_eq!(budget_for(Some(1_024), Some(524_288)), (LIMIT_CAP, 15_360));
    assert_eq!(budget_for(Some(1_024), Some(4_096)), (4_096, 3_072));
    assert_eq!(budget_for(Some(1_024), None), (LIMIT_CAP, 15_360));
    // Already past the cap: left as it is, and no more kept than the cap
    // allows.
    assert_eq!(budget_for(Some(65_536), Some(65_536)), (65_536, 15_360));
    assert_eq!(budget_for(None, None), (u64::MAX, 15_360));
    // Nothing to gain: nothing kept.
    assert_eq!(budget_for(Some(1_024), Some(1_024)), (1_024, 0));
    assert_eq!(budget_for(Some(256), Some(512)), (512, 0));
}

#[test]
fn a_kept_file_reads_the_process_as_it_is_now() {
    let mut child = sleeper();
    let path = stat_of(&child);
    let mut kept = KeptFiles::new(4);
    let mut file = None;
    let mut buf = String::new();
    kept.read(&mut file, Path::new(&path), &mut buf)
        .expect("reads");
    assert!(file.is_some());
    assert_eq!(kept.open(), 1);
    let first = buf.clone();
    kept.read(&mut file, Path::new(&path), &mut buf)
        .expect("reads again");
    assert_eq!(pid_in(&buf), child.id());
    assert_eq!(buf.split(' ').nth(2), first.split(' ').nth(2), "its state");
    assert_eq!(kept.open(), 1, "the same file, read again");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_kept_file_fails_once_its_task_has_ended_and_the_pid_is_opened_afresh() {
    // `old` stands for the process that held the pid; `new` for one that
    // took the pid after it ended.
    let mut old = sleeper();
    let mut new = sleeper();
    let mut kept = KeptFiles::new(4);
    let mut file = None;
    let mut buf = String::new();
    kept.read(&mut file, Path::new(&stat_of(&old)), &mut buf)
        .expect("reads");
    old.kill().unwrap();
    old.wait().unwrap();
    let ended = file.as_ref().expect("kept");
    assert!(
        read_from_start(ended, &mut Vec::new()).is_err(),
        "a file of an ended task reads nothing"
    );
    // On the path the pid now names, the file of the ended task is closed
    // and a fresh one kept: it reads the new process, never the old.
    kept.read(&mut file, Path::new(&stat_of(&new)), &mut buf)
        .expect("reads");
    assert_eq!(pid_in(&buf), new.id());
    assert_eq!(kept.open(), 1);
    let fresh = file.as_ref().expect("kept");
    assert!(read_from_start(fresh, &mut Vec::new()).is_ok());
    new.kill().unwrap();
    new.wait().unwrap();
    // Gone with no process under the pid: nothing kept, an error.
    assert!(
        kept.read(&mut file, Path::new(&stat_of(&new)), &mut buf)
            .is_err()
    );
    assert!(file.is_none());
    assert_eq!(kept.open(), 0);
}

#[test]
fn with_no_budget_each_file_is_opened_read_and_closed() {
    let mut child = sleeper();
    let mut kept = KeptFiles::new(0);
    let mut file = None;
    let mut buf = String::new();
    for _ in 0..2 {
        kept.read(&mut file, Path::new(&stat_of(&child)), &mut buf)
            .expect("reads");
        assert_eq!(pid_in(&buf), child.id());
        assert!(file.is_none());
    }
    assert_eq!(kept.open(), 0);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn out_of_descriptors_no_more_are_kept() {
    let mut first = sleeper();
    let mut second = sleeper();
    let mut kept = KeptFiles::new(8);
    let (mut a, mut b) = (None, None);
    let mut buf = String::new();
    kept.read(&mut a, Path::new(&stat_of(&first)), &mut buf)
        .expect("reads");
    // An open refused for want of descriptors fails that read…
    kept.refuse = Some(Errno::MFILE);
    assert!(
        kept.read(&mut b, Path::new(&stat_of(&second)), &mut buf)
            .is_err()
    );
    kept.refuse = None;
    // …and from then the one kept stays, the next is read and closed.
    kept.read(&mut b, Path::new(&stat_of(&second)), &mut buf)
        .expect("reads");
    assert_eq!(pid_in(&buf), second.id());
    assert!(a.is_some() && b.is_none());
    assert_eq!(kept.open(), 1);
    // Another error leaves the budget alone.
    kept.refuse = Some(Errno::NOENT);
    assert!(
        kept.read(&mut b, Path::new(&stat_of(&second)), &mut buf)
            .is_err()
    );
    kept.refuse = None;
    kept.close(&mut a);
    kept.read(&mut b, Path::new(&stat_of(&second)), &mut buf)
        .expect("reads");
    assert!(b.is_some(), "room again once a kept one closed");
    for child in [&mut first, &mut second] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
