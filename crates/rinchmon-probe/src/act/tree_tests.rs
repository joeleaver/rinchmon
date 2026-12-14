//! Planning and ending process trees: the rules on plans made by hand, and
//! the whole action on trees each test starts itself. A test signals only
//! processes it started, by pid and start time.

use std::io::Write as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::*;
use crate::act::{ActError, Ending, Sig, Uids};
use crate::detail::Bound;
use crate::process::{ProcessState, parse_stat};
use crate::source::Source;

const ME: u32 = 1000;

fn me() -> Credentials {
    Credentials {
        pid: 50,
        uids: Uids {
            real: ME,
            effective: ME,
            saved: ME,
        },
        session: 7,
        cap_kill: false,
        cap_sys_nice: false,
    }
}

fn target(pid: u32, uid: u32) -> Target {
    Target {
        pid,
        state: ProcessState::Sleeping,
        kernel_thread: false,
        session: 7,
        threads: 1,
        caught: 0,
        uids: Uids {
            real: uid,
            effective: uid,
            saved: uid,
        },
        nice: 0,
        nice_limit: Bound::Value(0),
    }
}

fn member(target: Option<Target>, guard: Option<Skip>, pid: u32) -> Member {
    Member {
        process: (pid, 1),
        target,
        guard,
    }
}

#[test]
fn a_plan_counts_what_it_signals_and_skips_and_why() {
    let kernel = Target {
        kernel_thread: true,
        ..target(3, 0)
    };
    let zombie = Target {
        state: ProcessState::Zombie,
        ..target(9, ME)
    };
    let plan = TreePlan {
        me: me(),
        members: vec![
            member(Some(target(2, ME)), Some(Skip::RunsRinchmon), 2),
            member(Some(kernel), None, 3),
            member(Some(target(4, ME)), None, 4),
            member(Some(target(5, 0)), None, 5),
            member(Some(target(6, 0)), None, 6),
            member(None, None, 7),
            member(Some(target(50, ME)), Some(Skip::Itself), 50),
            member(Some(target(8, ME)), None, 8),
            member(Some(zombie), None, 9),
        ],
        before: Vec::new(),
    };
    assert_eq!(plan.len(), 9);
    let assessment = plan.assess(Ending::End);
    assert_eq!(assessment.acted, 2);
    assert_eq!(
        assessment.skipped,
        [
            (Skip::RunsRinchmon, 1),
            (Skip::KernelThread, 1),
            (Skip::OtherUser { uid: 0 }, 2),
            (Skip::Unreadable, 1),
            (Skip::Itself, 1),
        ]
    );
    assert_eq!(plan.assess(Ending::Kill), assessment);
}

#[test]
fn rinchmon_is_never_acted_on_even_unguarded() {
    let me = me();
    assert_eq!(
        decide(&me, &target(me.pid, ME), Ending::Kill),
        Verdict::Skip(Skip::Itself)
    );
}

#[test]
fn the_first_process_is_skipped_since_it_cannot_be_stopped() {
    // It handles SIGTERM, so End alone would reach it; SIGSTOP never does.
    let first = Target {
        caught: 1 << (Sig::Term.number() - 1),
        ..target(1, ME)
    };
    assert_eq!(
        decide(&me(), &first, Ending::End),
        Verdict::Skip(Skip::FirstProcess)
    );
}

#[test]
fn capability_reaches_other_users() {
    let me = Credentials {
        cap_kill: true,
        ..me()
    };
    assert_eq!(decide(&me, &target(5, 0), Ending::End), Verdict::Act);
}

#[test]
fn skips_read_as_noun_phrases() {
    assert_eq!(Skip::Itself.to_string(), "rinchmon itself");
    assert_eq!(
        Skip::OtherUser { uid: 0 }.to_string(),
        "another user's processes (uid 0)"
    );
}

// The whole action, on trees the tests start.

/// A shell this test started, in a process group of its own, so that
/// what it started can be found, and ended at the end, by pid.
struct Shell {
    child: Child,
    process: (u32, u64),
}

impl Shell {
    fn start(script: &str) -> Self {
        let child = Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("sh starts");
        let pid = child.id();
        let process = (pid, start_of(pid).expect("running"));
        Self { child, process }
    }

    /// Waits until it has `count` children running.
    fn wait_for_children(&self, count: usize) {
        assert!(
            wait_until(|| group(self.process.0).len() == count + 1),
            "{count} children did not start"
        );
    }

    /// The signal that ended it, waiting for it to end.
    fn ended_by(&mut self) -> Option<i32> {
        self.child.wait().expect("waits").signal()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let mut actor = Actor::new(&Source::live());
        // Only what this test started: its own process group, by pid and
        // start time.
        for process in group(self.process.0) {
            let _ended = actor.send(process, Sig::Kill);
        }
        let _reaped = self.child.wait();
    }
}

/// The start time of process `pid`; `None` once it has gone.
fn start_of(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(parse_stat(&text).ok()?.0.start_ticks)
}

/// The processes of the process group `leader` leads still running (not
/// zombies).
fn group(leader: u32) -> Vec<(u32, u64)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("/proc lists").flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        // After the command name: state, ppid, pgrp.
        let Some((_, after)) = text.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = after.split_ascii_whitespace().collect();
        let Ok((stat, _)) = parse_stat(&text) else {
            continue;
        };
        if fields.get(2) == Some(&leader.to_string().as_str()) && stat.state != ProcessState::Zombie
        {
            found.push((pid, stat.start_ticks));
        }
    }
    found
}

fn wait_until(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn actor() -> Actor {
    Actor::new(&Source::live())
}

fn plan_under(actor: &mut Actor, root: (u32, u64)) -> TreePlan {
    actor
        .plan_tree(Scope::Under(root))
        .expect("readable")
        .expect("running")
}

#[test]
fn end_tree_ends_a_shell_and_its_children() {
    let mut shell = Shell::start("sleep 600 & sleep 600 & wait");
    shell.wait_for_children(2);
    let mut actor = actor();
    let plan = plan_under(&mut actor, shell.process);
    assert_eq!(plan.len(), 3);
    assert_eq!(plan.members[0].process, shell.process);
    let assessment = plan.assess(Ending::End);
    assert_eq!((assessment.acted, assessment.skipped.len()), (3, 0));
    let outcome = actor.end_tree(&plan, Ending::End).expect("live");
    assert_eq!((outcome.signalled, outcome.exited), (3, 0));
    assert!(outcome.failed.is_empty() && outcome.settled);
    assert_eq!(outcome.left_stopped, 0);
    assert_eq!(shell.ended_by(), Some(Sig::Term.number()));
    assert!(wait_until(|| group(shell.process.0).is_empty()));
}

#[test]
fn kill_tree_ends_a_parent_that_respawns() {
    let mut shell = Shell::start("while :; do sleep 600; done");
    shell.wait_for_children(1);
    let mut actor = actor();
    let plan = plan_under(&mut actor, shell.process);
    let outcome = actor.end_tree(&plan, Ending::Kill).expect("live");
    assert_eq!(outcome.signalled, 2);
    assert_eq!(shell.ended_by(), Some(Sig::Kill.number()));
    assert!(wait_until(|| group(shell.process.0).is_empty()));
}

#[test]
fn children_made_after_the_plan_are_ended_with_it() {
    let mut shell = Shell::start("sleep 600 & read go; sleep 600 & wait");
    shell.wait_for_children(1);
    let mut actor = actor();
    let plan = plan_under(&mut actor, shell.process);
    assert_eq!(plan.len(), 2);
    let stdin = shell.child.stdin.as_mut().expect("piped");
    stdin.write_all(b"go\n").expect("written");
    shell.wait_for_children(2);
    let outcome = actor.end_tree(&plan, Ending::End).expect("live");
    assert_eq!(outcome.found_since, 1);
    assert_eq!(outcome.signalled, 3);
    assert!(outcome.skipped_since.is_empty() && outcome.settled);
    assert_eq!(shell.ended_by(), Some(Sig::Term.number()));
    assert!(wait_until(|| group(shell.process.0).is_empty()));
}

#[test]
fn a_process_that_ended_since_the_plan_is_counted_as_exited() {
    let mut shell = Shell::start("sleep 600 & sleep 600 & wait");
    shell.wait_for_children(2);
    let mut actor = actor();
    let plan = plan_under(&mut actor, shell.process);
    let gone = plan.members[1].process;
    actor.send(gone, Sig::Kill).expect("sent");
    assert!(wait_until(|| !group(shell.process.0).contains(&gone)));
    let outcome = actor.end_tree(&plan, Ending::End).expect("live");
    assert_eq!((outcome.signalled, outcome.exited), (2, 1));
    assert_eq!(shell.ended_by(), Some(Sig::Term.number()));
}

#[test]
fn rinchmon_and_what_it_runs_under_are_left_out() {
    // Planned only: nothing here is signalled.
    let mut actor = actor();
    let me = actor.credentials().expect("my credentials");
    let parent = std::os::unix::process::parent_id();
    let group = [
        (me.pid, start_of(me.pid).expect("running")),
        (parent, start_of(parent).expect("running")),
    ];
    let plan = actor
        .plan_tree(Scope::Group(&group))
        .expect("readable")
        .expect("running");
    let assessment = plan.assess(Ending::Kill);
    assert_eq!(assessment.acted, 0);
    assert_eq!(
        assessment.skipped,
        [(Skip::Itself, 1), (Skip::RunsRinchmon, 1)]
    );
}

#[test]
fn a_tree_that_ended_has_no_plan() {
    let mut shell = Shell::start("exit 0");
    shell.child.wait().expect("reaped");
    let mut actor = actor();
    assert_eq!(actor.plan_tree(Scope::Under(shell.process)), Ok(None));
    assert_eq!(actor.plan_tree(Scope::Group(&[shell.process])), Ok(None));
}

#[test]
fn only_this_systems_processes_are_ended() {
    let shell = Shell::start("sleep 600");
    let mut live = actor();
    let plan = plan_under(&mut live, shell.process);
    let mut other = Actor::new(&Source::at("/nonexistent"));
    assert_eq!(other.end_tree(&plan, Ending::Kill), Err(ActError::NotLive));
}

#[test]
fn a_zombie_child_is_not_a_tree() {
    // `sleep` never collects the child the shell left it, so the child
    // stays a zombie under it.
    let shell = Shell::start("true & exec sleep 600");
    let zombie = || {
        std::fs::read_dir("/proc")
            .expect("/proc lists")
            .flatten()
            .filter_map(|entry| std::fs::read_to_string(entry.path().join("stat")).ok())
            .filter_map(|text| parse_stat(&text).ok().map(|(stat, _)| stat))
            .any(|stat| stat.ppid == shell.process.0 && stat.state == ProcessState::Zombie)
    };
    assert!(wait_until(zombie), "no zombie child");
    let mut actor = actor();
    let plan = actor
        .plan_tree(Scope::Under((
            shell.process.0,
            start_of(shell.process.0).expect("running"),
        )))
        .expect("readable")
        .expect("running");
    assert_eq!(plan.len(), 1);
}
