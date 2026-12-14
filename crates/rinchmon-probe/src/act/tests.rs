//! The actor on this system's own processes: children each test starts
//! and ends itself, and never any other process.

use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::*;
use crate::process::ProcessState;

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

/// The environment variable that makes [`two_threads`] run as a child.
const TWO_THREADS: &str = "RINCHMON_ACT_TWO_THREADS";

/// What [`two_threads`] prints once its worker is lowered: unique, as
/// libtest may print its own text on the same line first.
const READY: &str = "rinchmon-act-two-threads-ready";

/// How much less favoured the worker of a [`TwoThreads`] runs.
const WORKER_LOWER: i32 = 3;

/// Run as a child by [`TwoThreads`] (and a no-op otherwise): a worker
/// thread lowers its own priority by [`WORKER_LOWER`], then the child
/// says it is ready and both threads sleep until it is killed.
#[test]
#[ignore = "a child process for other tests, run by them"]
fn two_threads() {
    use std::io::Write as _;
    if std::env::var_os(TWO_THREADS).is_none() {
        return;
    }
    let (ready, waiting) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let nice = rustix::process::getpriority_process(None).expect("its nice");
        // `/proc/thread-self` names this thread: `<pid>/task/<tid>`.
        let link = std::fs::read_link("/proc/thread-self").expect("this thread");
        let tid = link
            .file_name()
            .and_then(|tid| tid.to_str()?.parse().ok())
            .and_then(Pid::from_raw)
            .expect("its id");
        rustix::process::setpriority_process(Some(tid), nice + WORKER_LOWER)
            .expect("a thread may lower itself");
        ready.send(()).expect("the main thread waits");
        std::thread::sleep(Duration::from_secs(600));
    });
    waiting.recv().expect("the worker is ready");
    println!("{READY}");
    io::stdout().flush().expect("flushed");
    std::thread::sleep(Duration::from_secs(600));
}

/// This test binary run as [`two_threads`]: a process of this test's own,
/// whose worker runs [`WORKER_LOWER`] below its main thread.
struct TwoThreads {
    child: Child,
    process: (u32, u64),
    worker: u32,
}

impl TwoThreads {
    /// `None` when its worker could not be lowered that far, the test
    /// already running near the least favoured value.
    fn start() -> Option<Self> {
        use std::io::BufRead as _;
        let nice = rustix::process::getpriority_process(None).expect("my nice");
        if nice + WORKER_LOWER + 2 > i32::from(NICE_MAX) {
            return None;
        }
        let mut child = Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--ignored",
                "--exact",
                "act::tests::two_threads",
                "--nocapture",
            ])
            .env(TWO_THREADS, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the child starts");
        let stdout = child.stdout.take().expect("its output");
        let (told, ready) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let seen = io::BufReader::new(stdout)
                .lines()
                .any(|line| line.is_ok_and(|line| line.contains(READY)));
            let _told = told.send(seen);
        });
        if ready.recv_timeout(Duration::from_secs(30)) != Ok(true) {
            // Only this test's own child, by its handle.
            let _ended = child.kill();
            let _reaped = child.wait();
            panic!("the child never became ready");
        }
        let pid = child.id();
        // Owned by `Self` from here, so a failure below still ends it.
        let mut me = Self {
            child,
            process: (pid, 0),
            worker: 0,
        };
        me.process.1 = stat_of(pid).start_ticks;
        me.worker = std::fs::read_dir(format!("/proc/{pid}/task"))
            .expect("its threads")
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .find(|&tid: &u32| tid != pid && nice_of(tid) == nice + WORKER_LOWER)
            .expect("its lowered worker");
        Some(me)
    }
}

impl Drop for TwoThreads {
    fn drop(&mut self) {
        // Only this test's own child, by its handle.
        let _ended = self.child.kill();
        let _reaped = self.child.wait();
    }
}

/// Thread `tid`'s nice value.
fn nice_of(tid: u32) -> i32 {
    let tid = Pid::from_raw(i32::try_from(tid).expect("a pid")).expect("not 0");
    rustix::process::getpriority_process(Some(tid)).expect("its nice")
}

#[test]
fn a_thread_moves_only_toward_the_value_in_the_main_threads_direction() {
    // Lowering from 0 to 5.
    assert!(moves(0, 0, 5));
    assert!(moves(0, 4, 5));
    assert!(!moves(0, 5, 5));
    assert!(!moves(0, 10, 5));
    // Raising from 10 to 5.
    assert!(moves(10, 10, 5));
    assert!(moves(10, 19, 5));
    assert!(!moves(10, 5, 5));
    assert!(!moves(10, 0, 5));
    // The value it has: nothing else moves.
    assert!(!moves(5, 0, 5));
    assert!(!moves(5, 10, 5));
}

#[test]
fn lowering_moves_every_thread_not_yet_that_low() {
    let Some(child) = TwoThreads::start() else {
        eprintln!("skipped: this test runs too near the least favoured nice value");
        return;
    };
    let (pid, worker) = (child.process.0, child.worker);
    let main = nice_of(pid);
    let further = main + WORKER_LOWER + 1;
    let further_i8 = i8::try_from(further).expect("a nice value");
    assert_eq!(actor().renice(child.process, further_i8), Ok(()));
    assert_eq!((nice_of(pid), nice_of(worker)), (further, further));
}

#[test]
fn lowering_never_raises_a_thread_already_lower() {
    // The kernel would refuse the raise without `RLIMIT_NICE` room; with
    // it, the program's own choice for its worker is still kept.
    let Some(child) = TwoThreads::start() else {
        eprintln!("skipped: this test runs too near the least favoured nice value");
        return;
    };
    let (pid, worker) = (child.process.0, child.worker);
    let main = nice_of(pid);
    let between = i8::try_from(main + 1).expect("a nice value");
    assert_eq!(actor().renice(child.process, between), Ok(()));
    assert_eq!(
        (nice_of(pid), nice_of(worker)),
        (main + 1, main + WORKER_LOWER)
    );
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
