//! The actor on this system's own processes: children each test starts
//! and ends itself, and never any other process.

use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::*;

/// A child that sleeps until it is signalled, with its pid and start time.
struct Sleeper {
    child: Child,
    process: (u32, u64),
}

impl Sleeper {
    fn start() -> Self {
        let child = Command::new("sleep")
            .arg("600")
            .spawn()
            .expect("sleep starts");
        let pid = child.id();
        let process = (pid, stat_of(pid).start_ticks);
        Self { child, process }
    }

    /// The signal that ended it, waiting for it to end.
    fn ended_by(&mut self) -> Option<i32> {
        self.child.wait().expect("waits").signal()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        // Only this test's own child, by its handle.
        let _ended = self.child.kill();
        let _reaped = self.child.wait();
    }
}

fn stat_of(pid: u32) -> crate::process::ProcStat {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("a stat");
    parse_stat(&text).expect("a valid stat").0
}

/// Waits up to a few seconds for `pid`'s state to satisfy `wanted`.
fn wait_for_state(pid: u32, wanted: impl Fn(ProcessState) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if wanted(stat_of(pid).state) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn actor() -> Actor {
    Actor::new(&Source::live())
}

#[test]
fn my_own_child_is_mine_to_signal_and_lower() {
    let sleeper = Sleeper::start();
    let mut actor = actor();
    let me = actor.credentials().expect("my credentials");
    let target = actor
        .target(sleeper.process)
        .expect("readable")
        .expect("running");
    assert_eq!(target.uids.real, me.uids.real);
    assert!(!target.kernel_thread);
    for sig in Sig::ALL {
        assert_eq!(may_send(&me, &target, sig), Ok(()));
    }
    let priority = priority(&me, &target).expect("mine");
    assert_eq!(priority.current, stat_of(sleeper.process.0).nice);
}

#[test]
fn end_and_kill_reach_the_process() {
    let mut sleeper = Sleeper::start();
    actor().send(sleeper.process, Sig::Term).expect("sent");
    assert_eq!(sleeper.ended_by(), Some(Sig::Term.number()));
    let mut sleeper = Sleeper::start();
    actor().send(sleeper.process, Sig::Kill).expect("sent");
    assert_eq!(sleeper.ended_by(), Some(Sig::Kill.number()));
}

#[test]
fn stop_and_continue_reach_the_process() {
    let sleeper = Sleeper::start();
    let pid = sleeper.process.0;
    let mut actor = actor();
    actor.send(sleeper.process, Sig::Stop).expect("sent");
    assert!(wait_for_state(pid, |state| state == ProcessState::Stopped));
    actor.send(sleeper.process, Sig::Cont).expect("sent");
    assert!(wait_for_state(pid, |state| state != ProcessState::Stopped));
}

#[test]
fn a_pid_that_stands_for_another_process_is_left_alone() {
    let mut sleeper = Sleeper::start();
    // The same pid with another start time: a process that had the pid
    // before.
    let earlier = (sleeper.process.0, sleeper.process.1 - 1);
    let mut actor = actor();
    assert_eq!(actor.send(earlier, Sig::Kill), Err(ActError::Ended));
    assert_eq!(actor.renice(earlier, 19), Err(ActError::Ended));
    assert_eq!(actor.target(earlier), Ok(None));
    assert!(sleeper.child.try_wait().expect("waits").is_none());
}

#[test]
fn an_ended_process_says_so() {
    let mut sleeper = Sleeper::start();
    sleeper.child.kill().expect("killed");
    sleeper.child.wait().expect("reaped");
    let mut actor = actor();
    assert_eq!(actor.target(sleeper.process), Ok(None));
    assert_eq!(actor.send(sleeper.process, Sig::Term), Err(ActError::Ended));
}

#[test]
fn lowering_works_and_raising_follows_the_rules() {
    let sleeper = Sleeper::start();
    let pid = sleeper.process.0;
    let mut actor = actor();
    let before = stat_of(pid).nice;
    let lower = (before + 5).min(NICE_MAX);
    actor.renice(sleeper.process, lower).expect("lowered");
    assert_eq!(stat_of(pid).nice, lower);
    // Back to where it was: allowed exactly when the rules say so.
    let me = actor.credentials().expect("my credentials");
    let target = actor
        .target(sleeper.process)
        .expect("readable")
        .expect("running");
    let priority = priority(&me, &target).expect("mine");
    let back = actor.renice(sleeper.process, before);
    if priority.values().any(|nice| nice == before) {
        assert_eq!(back, Ok(()));
        assert_eq!(stat_of(pid).nice, before);
    } else {
        assert_eq!(
            back,
            Err(ActError::NotPermitted(Errno::ACCESS.raw_os_error()))
        );
        assert_eq!(stat_of(pid).nice, lower);
    }
}

#[test]
fn every_thread_of_a_process_is_reniced() {
    // This test's own process, given the nice value it already has: every
    // thread, the harness's and this one, takes it.
    let (ready, waiting) = std::sync::mpsc::channel::<()>();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        let _ready = ready.send(());
        let _stop = stopped.recv();
    });
    waiting.recv().expect("the thread runs");
    let pid = std::process::id();
    let me = (pid, stat_of(pid).start_ticks);
    let nice = stat_of(pid).nice;
    assert_eq!(actor().renice(me, nice), Ok(()));
    stop.send(()).expect("the thread waits");
    worker.join().expect("the thread ends");
}

#[test]
fn a_captured_system_is_not_acted_on() {
    let mut actor = Actor::new(&crate::test_support::desktop());
    assert_eq!(actor.send((1, 1), Sig::Term), Err(ActError::NotLive));
    assert_eq!(actor.renice((1, 1), 19), Err(ActError::NotLive));
}

#[test]
fn errors_say_what_happened() {
    assert_eq!(ActError::from(Errno::SRCH), ActError::Ended);
    let eperm = Errno::PERM.raw_os_error();
    assert_eq!(ActError::from(Errno::PERM), ActError::NotPermitted(eperm));
    assert!(
        ActError::NotPermitted(eperm)
            .to_string()
            .starts_with("the system did not permit it (Operation not permitted")
    );
    let partial = ActError::Partial {
        done: 3,
        of: 4,
        errno: Errno::PERM.raw_os_error(),
    };
    assert!(
        partial
            .to_string()
            .starts_with("only 3 of its 4 threads changed: ")
    );
}
