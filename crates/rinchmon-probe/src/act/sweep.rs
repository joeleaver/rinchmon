//! Ending a planned tree so that none of it escapes: every process is
//! stopped before any is ended.
//!
//! 1. **Stop.** Each process the plan would act on, parents first, is
//!    opened as a pidfd while its pid and start time still match (as
//!    [`Actor::send`] does) and sent `SIGSTOP`. The pidfd is kept, so the
//!    later signals reach the same process and never one that took its
//!    pid.
//! 2. **Wait, then look again.** Once each has stopped, `/proc` is listed
//!    again: a child of a stopped process that was not listed when the
//!    plan was made was made since, or by a fork under way as the stop
//!    came. It is judged by the same rules and, if it may be, stopped
//!    too; and so on until a listing finds none. Waiting for the stop
//!    first matters: a fork already under way finishes before the
//!    thread making it stops, and its child is listed only once it has;
//!    so a process counts as stopped only once every one of its threads
//!    has.
//! 3. **End.** Each kept process is sent the ending signal, children
//!    before their parents (see below). A stopped process keeps `SIGTERM`
//!    pending; `SIGKILL` ends it as it stands.
//! 4. **Continue.** Each process that was stopped is sent `SIGCONT`,
//!    children before their parents too, so that it acts on its pending
//!    `SIGTERM` (by its handler, or by ending), and so that one the
//!    ending signal did not reach is not left frozen.
//!
//! Why children first: when a process ends, a process group it leaves
//! with no member whose parent is in another group of the same session
//! is orphaned, and the kernel sends each member of an orphaned group
//! that holds a stopped process `SIGHUP`, then `SIGCONT`
//! (`kill_orphaned_pgrp` in `kernel/exit.c`). A shell's child, stopped
//! in the shell's group, is orphaned so when the shell ends: sent
//! `SIGKILL` (or continued, to end on its `SIGTERM`) first, the shell
//! could end before its child is signalled, and the child would be
//! continued by the kernel and run, free to fork, or end on `SIGHUP`
//! instead of the ending signal. A process counts as stopped no longer
//! from the moment it is sent `SIGKILL` or `SIGCONT`, before it runs, so
//! signalling children first leaves no stopped descendant of a process
//! for that process's end to orphan. It does not order processes that
//! are not each other's descendants: under [`Scope::Group`](super::Scope::Group), two
//! unrelated members that share a process group (which takes unusual
//! reparenting) can still orphan each other's stopped members, which are
//! then continued by the kernel before their ending signal comes.
//!
//! Why stop first: a process sent `SIGTERM` or `SIGKILL` straight away
//! could, until its own signal came, fork a child the listing missed, or
//! respawn a child it saw end; a stopped process does neither. What can
//! still slip through:
//!
//! - a process that left the tree before the plan's listing: one that
//!   double-forked to become a daemon belongs to whoever adopted it;
//! - a child of a process the plan skips (rinchmon's terminal, another
//!   user's process), which is not stopped and may make more;
//! - a process that does not stop within [`STOP_WAIT`] (asleep in the
//!   kernel, `D`), whose fork under way might finish after the last
//!   listing: the outcome is then not [`settled`](TreeOutcome::settled);
//! - a child of a member whose `SIGSTOP` failed, as only stopped
//!   members are looked under; and a child made with `CLONE_PARENT`,
//!   whose parent is its maker's parent;
//! - a child found after the plan that exits before it is stopped,
//!   leaving its own children to whoever adopts them;
//! - a process restarted by something outside the tree, such as a
//!   service manager that restarts a service once it ends.
//!
//! Each kept pidfd is a file descriptor while the action runs, so a tree
//! larger than rinchmon's file limit allows fails in part, and says so
//! (`EMFILE`).

use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rustix::io::Errno;

use super::family;
use super::tree::{Ending, Skip, TreePlan, Verdict, add, decide};
use super::{ActError, Actor, Sig, ended};
use crate::process::{ProcessState, parse_stat};
use crate::source::Source;

/// How long, at most, the action waits for the processes it stopped to
/// show as stopped.
pub const STOP_WAIT: Duration = Duration::from_millis(500);

/// How often the wait looks.
const STOP_POLL: Duration = Duration::from_millis(2);

/// How many times, at most, `/proc` is listed again for children made
/// since: a generation of children each time, which only a tree that forks
/// faster than it can be stopped needs.
const ROUNDS: usize = 32;

/// What ending a tree did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeOutcome {
    /// How many processes the ending signal was sent to.
    pub signalled: usize,
    /// How many had ended before they were reached.
    pub exited: usize,
    /// How many could not be signalled, by why, in order of first seen.
    pub failed: Vec<(ActError, usize)>,
    /// How many processes were found since the plan was made: made by
    /// the tree since, and signalled with it (counted in the above too).
    pub found_since: usize,
    /// Of those, how many were left alone, by why (not counted above).
    pub skipped_since: Vec<(Skip, usize)>,
    /// How many the action stopped and could not continue: left stopped.
    pub left_stopped: usize,
    /// Whether the last listing came after every stopped process had
    /// stopped and found no new child. When not, a child made at the end
    /// may have escaped.
    pub settled: bool,
}

impl TreeOutcome {
    fn fail(&mut self, error: ActError) {
        match self.failed.iter_mut().find(|(seen, _)| *seen == error) {
            Some((_, count)) => *count += 1,
            None => self.failed.push((error, 1)),
        }
    }
}

/// A process the action holds: its pidfd, and whether it stopped it.
#[derive(Debug)]
struct Held {
    process: (u32, u64),
    pidfd: OwnedFd,
    stopped: bool,
}

impl Actor {
    /// Ends the tree `plan` planned, with `ending`'s signal, as the
    /// module's documentation describes.
    ///
    /// # Errors
    ///
    /// [`ActError::NotLive`] when the source is not this system's `/proc`.
    /// Each process's own failure is counted in the outcome.
    pub fn end_tree(&mut self, plan: &TreePlan, ending: Ending) -> Result<TreeOutcome, ActError> {
        if !self.source.is_live() {
            return Err(ActError::NotLive);
        }
        let mut outcome = TreeOutcome {
            signalled: 0,
            exited: 0,
            failed: Vec::new(),
            found_since: 0,
            skipped_since: Vec::new(),
            left_stopped: 0,
            settled: true,
        };
        let mut held = Vec::new();
        for member in &plan.members {
            match plan.verdict(member, ending) {
                Verdict::Act => self.hold(member.process, &mut held, &mut outcome),
                Verdict::Skip(_) | Verdict::Ended => {}
            }
        }
        self.settle(plan, ending, &mut held, &mut outcome);
        // Guarded by `kill_tree_ends_a_parent_that_respawns`, which fails
        // (under load) without it: see the module's documentation.
        family::children_first(&self.seen, &mut held, |one| one.process);
        let sig = ending.sig().raw();
        for one in &held {
            match rustix::process::pidfd_send_signal(&one.pidfd, sig) {
                Ok(()) => outcome.signalled += 1,
                Err(Errno::SRCH) => outcome.exited += 1,
                Err(errno) => outcome.fail(errno.into()),
            }
        }
        for one in held.iter().filter(|one| one.stopped) {
            match rustix::process::pidfd_send_signal(&one.pidfd, Sig::Cont.raw()) {
                Ok(()) | Err(Errno::SRCH) => {}
                Err(_) => outcome.left_stopped += 1,
            }
        }
        Ok(outcome)
    }

    /// Opens `process` and stops it, keeping it in `held`; one that has
    /// ended, or cannot be opened, is counted in `outcome` instead.
    fn hold(&mut self, process: (u32, u64), held: &mut Vec<Held>, outcome: &mut TreeOutcome) {
        let pidfd = match self.open(process) {
            Ok(pidfd) => pidfd,
            Err(ActError::Ended) => {
                outcome.exited += 1;
                return;
            }
            Err(error) => {
                outcome.fail(error);
                return;
            }
        };
        match rustix::process::pidfd_send_signal(&pidfd, Sig::Stop.raw()) {
            Ok(()) => held.push(Held {
                process,
                pidfd,
                stopped: true,
            }),
            Err(Errno::SRCH) => outcome.exited += 1,
            // Not stopped (a security module may refuse one signal and
            // not another): it is still sent the ending signal.
            Err(_) => held.push(Held {
                process,
                pidfd,
                stopped: false,
            }),
        }
    }

    /// Waits for the held processes to stop, then lists `/proc` for
    /// children made since and holds them too, until a listing finds none.
    fn settle(
        &mut self,
        plan: &TreePlan,
        ending: Ending,
        held: &mut Vec<Held>,
        outcome: &mut TreeOutcome,
    ) {
        let deadline = Instant::now() + STOP_WAIT;
        let mut from = 0;
        let mut met = Vec::new();
        let mut parents = Vec::new();
        let mut found = Vec::new();
        for _ in 0..ROUNDS {
            if !self.wait_stopped(&held[from..], deadline) {
                outcome.settled = false;
            }
            if self.scan().is_err() {
                outcome.settled = false;
                return;
            }
            parents.clear();
            parents.extend(held.iter().filter(|one| one.stopped).map(|one| one.process));
            found.clear();
            family::new_children(&self.seen, &parents, &plan.before, &mut found);
            found.retain(|process| !met.contains(process));
            if found.is_empty() {
                return;
            }
            met.extend_from_slice(&found);
            from = held.len();
            for &process in &found {
                outcome.found_since += 1;
                match self.target(process) {
                    Ok(Some(target)) => match decide(&plan.me, &target, ending) {
                        Verdict::Act => self.hold(process, held, outcome),
                        Verdict::Skip(skip) => add(&mut outcome.skipped_since, skip),
                        Verdict::Ended => outcome.exited += 1,
                    },
                    Ok(None) => outcome.exited += 1,
                    Err(_) => add(&mut outcome.skipped_since, Skip::Unreadable),
                }
            }
        }
        outcome.settled = false;
    }

    /// Waits until each of `held` that was stopped shows as stopped, or
    /// has ended, or `deadline` passes; whether all did.
    fn wait_stopped(&mut self, held: &[Held], deadline: Instant) -> bool {
        let mut waiting: Vec<&Held> = held.iter().filter(|one| one.stopped).collect();
        loop {
            waiting.retain(|one| !self.has_stopped(one));
            if waiting.is_empty() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(STOP_POLL);
        }
    }

    /// Whether `one` shows as stopped, or has ended: every one of its
    /// threads stopped or gone. `SIGSTOP` stops each thread on its own, and
    /// a fork under way in one thread finishes before that thread stops,
    /// so the main thread showing `T` is not enough.
    fn has_stopped(&mut self, one: &Held) -> bool {
        if ended(&one.pidfd).unwrap_or(true) {
            return true;
        }
        let pid = one.process.0;
        let path = self.source.proc_path(format!("{pid}/stat"));
        if Source::read_raw(&path, &mut self.buf).is_err() {
            return true;
        }
        match parse_stat(&self.buf) {
            Ok((stat, _)) if stat.start_ticks == one.process.1 => {}
            _ => return true,
        }
        let Ok(threads) = std::fs::read_dir(self.source.proc_path(format!("{pid}/task"))) else {
            return true;
        };
        for thread in threads.flatten() {
            let path = thread.path().join("stat");
            // A thread that has gone since the listing is not running.
            if Source::read_raw(&path, &mut self.buf).is_err() {
                continue;
            }
            // One that cannot be read as stopped is taken as running: the
            // wait is bounded by its deadline either way.
            let running = parse_stat(&self.buf).map_or(true, |(stat, _)| {
                !matches!(
                    stat.state,
                    ProcessState::Stopped
                        | ProcessState::TracingStop
                        | ProcessState::Zombie
                        | ProcessState::Dead
                )
            });
            if running {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
