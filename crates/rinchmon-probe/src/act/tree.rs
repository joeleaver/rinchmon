//! A process tree's action, planned: which processes End tree or Kill
//! tree would signal, and which it would leave alone and why, fixed when
//! the person is asked to confirm.
//!
//! A tree is a process and every process under it ([`Scope::Under`]), or
//! the processes an app groups ([`Scope::Group`]), as `/proc` lists them
//! when the plan is made. Left out of it, and counted as skipped:
//!
//! - rinchmon itself, and every process above it ([`Skip::Itself`],
//!   [`Skip::RunsRinchmon`]): ending the terminal rinchmon runs in, or
//!   the session that started it, would end rinchmon too;
//! - what the kernel's rules keep rinchmon from stopping or signalling
//!   ([`may_send`]): kernel threads, other users' processes, the first
//!   process of rinchmon's pid namespace;
//! - a process whose credentials could not be read.
//!
//! Each is decided from `SIGSTOP` and the ending signal both, since the
//! action sends both ([`sweep`](super::sweep)). A process that has ended
//! is neither signalled nor skipped: it is not counted.

use std::fmt;

use super::family::{self, Seen};
use super::{Actor, Credentials, Refusal, Sig, Target, may_send};
use crate::error::Unavailable;

/// Which signal ends the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// `SIGTERM`: each process is asked to end.
    End,
    /// `SIGKILL`: each process is ended at once.
    Kill,
}

impl Ending {
    /// Its signal.
    #[must_use]
    pub fn sig(self) -> Sig {
        match self {
            Self::End => Sig::Term,
            Self::Kill => Sig::Kill,
        }
    }
}

/// Which processes a tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope<'a> {
    /// This process (its pid and start time) and every process under it.
    Under((u32, u64)),
    /// These processes (pids and start times), such as an app's.
    Group(&'a [(u32, u64)]),
}

/// Why a process of a tree is left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Skip {
    /// It is rinchmon itself.
    Itself,
    /// rinchmon runs under it, so ending it could end rinchmon.
    RunsRinchmon,
    /// It is a kernel thread.
    KernelThread,
    /// It belongs to another user.
    OtherUser {
        /// Its real user id.
        uid: u32,
    },
    /// It is the first process of rinchmon's pid namespace, which cannot
    /// be stopped.
    FirstProcess,
    /// Its credentials could not be read.
    Unreadable,
}

impl Skip {
    /// The skip for a refusal of the rules; `None` for one that has ended.
    fn of(refusal: Refusal) -> Option<Self> {
        match refusal {
            Refusal::Ended => None,
            Refusal::KernelThread => Some(Self::KernelThread),
            Refusal::OtherUser { uid } => Some(Self::OtherUser { uid }),
            Refusal::FirstProcess => Some(Self::FirstProcess),
            Refusal::Itself => Some(Self::Itself),
        }
    }
}

impl fmt::Display for Skip {
    /// What the processes it leaves alone are, as a list of them names
    /// them ("another user's processes (uid 0)").
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Itself => f.write_str("rinchmon itself"),
            Self::RunsRinchmon => {
                f.write_str("what rinchmon runs in, as ending it would end rinchmon")
            }
            Self::KernelThread => f.write_str("kernel threads"),
            Self::OtherUser { uid } => write!(f, "another user's processes (uid {uid})"),
            Self::FirstProcess => {
                f.write_str("the system's first process, which cannot be stopped")
            }
            Self::Unreadable => f.write_str("processes whose credentials could not be read"),
        }
    }
}

/// What the plan decided for one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// It is stopped, then signalled.
    Act,
    /// It is left alone.
    Skip(Skip),
    /// It has ended.
    Ended,
}

/// A process of a tree, as the plan read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Member {
    /// Its pid and start time.
    pub(super) process: (u32, u64),
    /// How the rules see it; `None` when it could not be read.
    target: Option<Target>,
    /// Whether it is rinchmon or above it.
    guard: Option<Skip>,
}

/// A tree's action, planned: fixed when it is confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreePlan {
    /// rinchmon's rights.
    pub(super) me: Credentials,
    /// The tree's processes, parents before children.
    pub(super) members: Vec<Member>,
    /// Every process listed when the plan was made, sorted: a child not
    /// among them was made since.
    pub(super) before: Vec<(u32, u64)>,
}

/// What a plan would do with one signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    /// How many processes it would signal.
    pub acted: usize,
    /// How many it would leave alone, by why, in order of first seen.
    pub skipped: Vec<(Skip, usize)>,
}

impl TreePlan {
    /// How many processes the tree holds that had not ended, those it
    /// would skip included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.members.len()
    }

    /// Whether it holds no process.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// What ending it with `ending` would do.
    #[must_use]
    pub fn assess(&self, ending: Ending) -> Assessment {
        let mut assessment = Assessment {
            acted: 0,
            skipped: Vec::new(),
        };
        for member in &self.members {
            match self.verdict(member, ending) {
                Verdict::Act => assessment.acted += 1,
                Verdict::Skip(skip) => add(&mut assessment.skipped, skip),
                Verdict::Ended => {}
            }
        }
        assessment
    }

    /// What ending with `ending` does with `member`.
    pub(super) fn verdict(&self, member: &Member, ending: Ending) -> Verdict {
        if let Some(guard) = member.guard {
            return Verdict::Skip(guard);
        }
        let Some(target) = &member.target else {
            return Verdict::Skip(Skip::Unreadable);
        };
        decide(&self.me, target, ending)
    }
}

/// What ending with `ending` does with `target`, by the rules for each
/// signal the action sends it.
pub(super) fn decide(me: &Credentials, target: &Target, ending: Ending) -> Verdict {
    if target.pid == me.pid {
        return Verdict::Skip(Skip::Itself);
    }
    for sig in [Sig::Stop, ending.sig()] {
        if let Err(refusal) = may_send(me, target, sig) {
            return Skip::of(refusal).map_or(Verdict::Ended, Verdict::Skip);
        }
    }
    Verdict::Act
}

/// Counts one more `skip` in `counts`.
pub(super) fn add(counts: &mut Vec<(Skip, usize)>, skip: Skip) {
    match counts.iter_mut().find(|(seen, _)| *seen == skip) {
        Some((_, count)) => *count += 1,
        None => counts.push((skip, 1)),
    }
}

impl Actor {
    /// Plans ending the tree `scope` names, as `/proc` lists it now;
    /// `None` when none of it is running.
    ///
    /// # Errors
    ///
    /// Why rinchmon's rights or the list of processes could not be read.
    pub fn plan_tree(&mut self, scope: Scope<'_>) -> Result<Option<TreePlan>, Unavailable> {
        let me = self.credentials()?;
        self.scan()?;
        let mut processes = Vec::new();
        match scope {
            Scope::Under(root) => {
                if family::find(&self.seen, root).is_none() {
                    return Ok(None);
                }
                processes.push(root);
                family::descendants(&self.seen, root, &mut processes);
            }
            Scope::Group(group) => {
                for &process in group {
                    if family::find(&self.seen, process).is_some() && !processes.contains(&process)
                    {
                        processes.push(process);
                    }
                }
            }
        }
        let above = family::ancestors(&self.seen, me.pid);
        let before = self.seen.iter().map(Seen::id).collect();
        let mut members = Vec::with_capacity(processes.len());
        for process in processes {
            let target = match self.target(process) {
                Ok(Some(target)) if !target.ended() => Some(target),
                // Ended, or a zombie waiting to be collected.
                Ok(_) => continue,
                Err(_) => None,
            };
            let guard = if process.0 == me.pid {
                Some(Skip::Itself)
            } else if above.contains(&process) {
                Some(Skip::RunsRinchmon)
            } else {
                None
            };
            members.push(Member {
                process,
                target,
                guard,
            });
        }
        Ok((!members.is_empty()).then_some(TreePlan {
            me,
            members,
            before,
        }))
    }

    /// Lists every process into `self.seen`.
    pub(super) fn scan(&mut self) -> Result<(), Unavailable> {
        family::scan(
            &self.source,
            &mut self.lister,
            &mut self.pids,
            &mut self.buf,
            &mut self.seen,
        )
        .map_err(|error| Unavailable::from(&error))
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
