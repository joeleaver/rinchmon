//! Tests of when a held process counts as stopped.

use std::process::{Child, Command};

use rustix::process::{Pid, PidfdFlags};

use super::*;

/// A `sleep` this test started, killed and reaped when dropped.
struct Sleeper(Child);

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _killed = self.0.kill();
        let _reaped = self.0.wait();
    }
}

/// A `/proc` made by hand for one live process: one thread per state
/// letter in `threads`, the first being the main thread, whose state the
/// process's own `stat` shows.
fn fixture(pid: u32, threads: &[char]) -> tempfile::TempDir {
    let real = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("its stat");
    let root = tempfile::tempdir().expect("a temporary directory");
    let dir = root.path().join(format!("proc/{pid}"));
    std::fs::create_dir_all(&dir).unwrap();
    // The state letter follows the `)` that closes the name.
    let state = real.rfind(')').expect("a name") + 2;
    let in_state = |letter: char| {
        let mut stat = real.clone();
        stat.replace_range(state..=state, &letter.to_string());
        stat
    };
    std::fs::write(dir.join("stat"), in_state(threads[0])).unwrap();
    for (tid, &letter) in (pid..).zip(threads) {
        let thread = dir.join(format!("task/{tid}"));
        std::fs::create_dir_all(&thread).unwrap();
        // `?` stands for a stat that cannot be read as one.
        let stat = if letter == '?' {
            "garbled".to_owned()
        } else {
            in_state(letter)
        };
        std::fs::write(thread.join("stat"), stat).unwrap();
    }
    root
}

/// Whether the actor on `threads` takes the live `sleep` as stopped.
fn stopped_with(threads: &[char]) -> bool {
    let sleeper = Sleeper(Command::new("sleep").arg("600").spawn().expect("sleep"));
    let pid = sleeper.0.id();
    let raw = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
    let pidfd = rustix::process::pidfd_open(raw, PidfdFlags::empty()).expect("a pidfd");
    let real = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let (stat, _) = parse_stat(&real).unwrap();
    let root = fixture(pid, threads);
    let mut actor = Actor::new(&Source::at(root.path()));
    let held = Held {
        process: (pid, stat.start_ticks),
        pidfd,
        stopped: true,
    };
    actor.has_stopped(&held)
}

#[test]
fn a_process_is_stopped_once_every_thread_is() {
    assert!(stopped_with(&['T', 'T', 't']));
    assert!(stopped_with(&['T', 'Z']));
}

#[test]
fn a_running_thread_keeps_a_stopped_main_thread_waiting() {
    // A thread inside fork(2) stops only once the fork is done.
    assert!(!stopped_with(&['T', 'R']));
    assert!(!stopped_with(&['T', 'S']));
}

#[test]
fn a_zombie_main_thread_waits_for_the_threads_still_running() {
    // The main thread ended with pthread_exit(3); the others run on.
    assert!(!stopped_with(&['Z', 'R']));
}

#[test]
fn a_thread_whose_state_cannot_be_read_is_taken_as_running() {
    assert!(!stopped_with(&['T', '?']));
}
