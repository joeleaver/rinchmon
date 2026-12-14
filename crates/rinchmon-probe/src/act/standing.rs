//! What rinchmon may do to a process, decided by the kernel's own rules
//! before anything is tried, so a person is shown why an action is not
//! offered rather than an error for the common case.
//!
//! The rules are those of `kill(2)` and `setpriority(2)` as the kernel
//! applies them (`kernel/signal.c`, `check_kill_permission` and
//! `kill_ok_by_cred`; `kernel/sys.c`, `set_one_prio_perm` and
//! `set_one_prio`; `kernel/sched/syscalls.c`, `can_nice`). A security
//! module (`SELinux`, `AppArmor`) may refuse what they allow; that refusal is
//! the action's outcome, and shown.

use std::fmt;

use super::credentials::{Credentials, Uids};
use super::signal::{Effect, Sig};
use crate::detail::Bound;
use crate::process::ProcessState;

/// The most favoured nice value.
pub const NICE_MIN: i8 = -20;

/// The least favoured nice value.
pub const NICE_MAX: i8 = 19;

/// A process as the rules see it, read at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Its pid.
    pub pid: u32,
    /// What it is doing.
    pub state: ProcessState,
    /// Whether it is a kernel thread.
    pub kernel_thread: bool,
    /// Its session's id; 0 when its session's leader is outside
    /// rinchmon's pid namespace.
    pub session: u32,
    /// How many threads it has, an ended main thread among them while
    /// another runs.
    pub threads: u32,
    /// The signals it handles (`SigCgt`): bit `n - 1` for signal `n`.
    pub caught: u64,
    /// Its user ids.
    pub uids: Uids,
    /// Its main thread's nice value.
    pub nice: i8,
    /// Its soft `RLIMIT_NICE` (`Max nice priority` in
    /// `/proc/<pid>/limits`): how far an unprivileged process may raise
    /// its priority, as `20 - nice`.
    pub nice_limit: Bound,
}

impl Target {
    /// Whether it has ended, and only waits to be collected. Its main
    /// thread having ended is not enough: the process lives on while
    /// another thread runs, though its state reads as a zombie's.
    pub(super) fn ended(&self) -> bool {
        match self.state {
            ProcessState::Dead => true,
            ProcessState::Zombie => self.threads <= 1,
            _ => false,
        }
    }

    /// Whether it has a handler for `sig`.
    fn catches(&self, sig: Sig) -> bool {
        u32::try_from(sig.number() - 1)
            .ok()
            .and_then(|bit| 1_u64.checked_shl(bit))
            .is_some_and(|mask| self.caught & mask != 0)
    }
}

/// Why an action is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The process has ended.
    Ended,
    /// It is a kernel thread, which ignores signals.
    KernelThread,
    /// It runs as another user, and rinchmon has no capability over it.
    OtherUser {
        /// Its real user id.
        uid: u32,
    },
    /// It is the first process of rinchmon's pid namespace, to which the
    /// kernel delivers from inside it only the signals it handles: never
    /// `SIGKILL` or `SIGSTOP`.
    FirstProcess,
    /// It is rinchmon itself, which a stopping signal would freeze with
    /// nothing left to continue it.
    Itself,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ended => f.write_str("It has ended."),
            Self::KernelThread => f.write_str("It is a kernel thread, which ignores signals."),
            Self::OtherUser { uid } => {
                write!(f, "It belongs to another user (uid {uid}).")
            }
            Self::FirstProcess => {
                f.write_str("The system's first process ignores the signals it does not handle.")
            }
            Self::Itself => {
                f.write_str("It is rinchmon itself: stopped, it could not be continued.")
            }
        }
    }
}

/// Whether rinchmon may send `sig` to `target`.
///
/// # Errors
///
/// The [`Refusal`] that keeps it from being offered.
pub fn may_send(me: &Credentials, target: &Target, sig: Sig) -> Result<(), Refusal> {
    if target.ended() {
        return Err(Refusal::Ended);
    }
    // Kernel threads ignore every signal unless they ask for one (a few
    // do, for their own shutdown); none is a person's to send.
    if target.kernel_thread {
        return Err(Refusal::KernelThread);
    }
    // `SIGNAL_UNKILLABLE`: the namespace's init is sent, from inside
    // the namespace, only the signals it has a handler for (`sig_task_ignored`),
    // so never `SIGKILL` or `SIGSTOP`, which none can have.
    if target.pid == 1 && !target.catches(sig) {
        return Err(Refusal::FirstProcess);
    }
    if target.pid == me.pid && sig.effect() == Effect::Stops {
        return Err(Refusal::Itself);
    }
    // `SIGCONT` may also be sent to any process of the sender's session.
    // A session numbered 0 is one this namespace cannot see, so two such
    // are not known to be the same.
    if sig == Sig::Cont && target.session != 0 && target.session == me.session {
        return Ok(());
    }
    let mine = me.uids;
    let theirs = target.uids;
    let owner = [mine.real, mine.effective]
        .into_iter()
        .any(|id| id == theirs.real || id == theirs.saved);
    if owner || me.cap_kill {
        Ok(())
    } else {
        Err(Refusal::OtherUser { uid: theirs.real })
    }
}

/// The nice values rinchmon may give a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Priority {
    /// Its main thread's nice value now.
    pub current: i8,
    /// The most favoured value it may be given: below `current` only with
    /// `CAP_SYS_NICE` or room under its `RLIMIT_NICE`. Every value from
    /// here to [`NICE_MAX`] may be given.
    pub most_favoured: i8,
}

impl Priority {
    /// Whether it may be raised above where it is.
    #[must_use]
    pub fn may_raise(&self) -> bool {
        self.most_favoured < self.current
    }

    /// Every nice value it may be given, most favoured first.
    pub fn values(&self) -> impl Iterator<Item = i8> {
        self.most_favoured..=NICE_MAX
    }
}

/// The nice values rinchmon may give `target`.
///
/// # Errors
///
/// The [`Refusal`] that keeps a change of priority from being offered.
pub fn priority(me: &Credentials, target: &Target) -> Result<Priority, Refusal> {
    if target.ended() {
        return Err(Refusal::Ended);
    }
    let owner = me.uids.effective == target.uids.real || me.uids.effective == target.uids.effective;
    if !owner && !me.cap_sys_nice {
        return Err(Refusal::OtherUser {
            uid: target.uids.real,
        });
    }
    let by_limit = if me.cap_sys_nice {
        NICE_MIN
    } else {
        match target.nice_limit {
            Bound::Unlimited => NICE_MIN,
            // `nice_to_rlimit`: nice `n` needs a limit of `20 - n`.
            Bound::Value(limit) => {
                let limit = i8::try_from(limit.min(40)).unwrap_or(40);
                (20 - limit).max(NICE_MIN)
            }
        }
    };
    let current = target.nice.clamp(NICE_MIN, NICE_MAX);
    Ok(Priority {
        current,
        most_favoured: by_limit.min(current),
    })
}

#[cfg(test)]
#[path = "standing_tests.rs"]
mod tests;
