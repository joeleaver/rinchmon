//! Acting on a process from its row's menu: ending, killing, stopping and
//! continuing it, sending it another signal, or lowering its priority,
//! with the rights rinchmon runs with and nothing more.
//!
//! What may be done is read when the menu opens ([`Standing`]), by the
//! kernel's rules in [`rinchmon_probe::act`]; what may not is shown
//! unavailable, with the reason. End and Kill, a chosen signal and a new
//! priority are confirmed in a dialog that names the process and its pid
//! ([`dialog`]); Stop and Continue act at once. Every outcome, done or
//! refused, is told in a notice ([`notice`]). End tree and Kill tree act
//! on a process and every process under it, or on an app's processes
//! ([`tree`]).

mod dialog;
mod notice;
mod tree;

use std::cell::RefCell;

use rinch::prelude::*;
use rinchmon_probe::Source;
use rinchmon_probe::act::{Actor, Credentials, Priority, Sig, Target};
use rinchmon_probe::detail::Bound;
use rinchmon_probe::process::ProcessState;

pub(super) use dialog::dialog;
pub(super) use notice::notice;
pub(super) use tree::{Subject, offer as tree_offer};

/// How long a notice of something done stays, in milliseconds; one of
/// something refused stays until it is closed.
const NOTICE_MS: u32 = 6000;

/// A process as its row names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named {
    /// Its pid and start time.
    pub(super) process: (u32, u64),
    /// Its row's name and tag, as the row shows them.
    pub(super) label: String,
}

impl Named {
    /// Its name and pid, as the dialogs and notices write it.
    fn title(&self) -> String {
        format!("{} (pid {})", self.label, self.process.0)
    }
}

/// What a dialog asks to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ask {
    /// Ending the process with `SIGTERM`.
    End,
    /// Killing it with `SIGKILL`.
    Kill,
    /// Stopping it with `SIGSTOP`, which may freeze what depends on it.
    Stop,
    /// Sending it one of `allowed`.
    Signal {
        /// The signals it may be sent.
        allowed: Vec<Sig>,
    },
    /// Giving it a nice value.
    Priority {
        /// The values it may be given.
        priority: Priority,
        /// Its soft `RLIMIT_NICE`.
        limit: Bound,
    },
}

/// A dialog's question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Request {
    /// About one process.
    Process {
        /// The process.
        named: Named,
        /// What is asked.
        ask: Ask,
    },
    /// Ending a process tree.
    Tree(tree::TreeAsk),
}

/// The outcome of an action, told in a notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notice {
    /// Which notice it is, so a timer closes only its own.
    id: u64,
    /// Whether the action failed.
    pub(super) failed: bool,
    /// What happened.
    pub(super) text: String,
}

/// What may be done with a process, read when its menu opens.
#[derive(Debug, Clone)]
pub(super) enum Standing {
    /// Its credentials and rinchmon's were read.
    Known {
        /// rinchmon's.
        me: Credentials,
        /// The process's.
        target: Target,
    },
    /// Nothing may be done, for this reason.
    Refused(String),
}

impl Standing {
    /// Whether `sig` may be sent; if not, why.
    pub(super) fn signal(&self, sig: Sig) -> Result<(), String> {
        match self {
            Self::Known { me, target } => {
                rinchmon_probe::act::may_send(me, target, sig).map_err(|why| why.to_string())
            }
            Self::Refused(why) => Err(why.clone()),
        }
    }

    /// The nice values it may be given; if none, why.
    pub(super) fn priority(&self) -> Result<Priority, String> {
        match self {
            Self::Known { me, target } => {
                rinchmon_probe::act::priority(me, target).map_err(|why| why.to_string())
            }
            Self::Refused(why) => Err(why.clone()),
        }
    }

    /// Whether it is stopped by a signal, so it may be continued.
    pub(super) fn stopped(&self) -> bool {
        matches!(self, Self::Known { target, .. } if target.state == ProcessState::Stopped)
    }
}

/// The actions' shared state: a context the trees and the dialog take.
///
/// The actor and the count of notices are kept in signals only so the
/// handle is `Copy`, as the trees' handles are; nothing tracks them.
#[derive(Debug, Clone, Copy)]
pub(super) struct Acting {
    actor: Signal<RefCell<Actor>>,
    /// The dialog's question, while it is open.
    pub(super) request: Signal<Option<Request>>,
    /// The last outcome, until it is closed or times out.
    pub(super) notice: Signal<Option<Notice>>,
    /// How many notices have been told.
    notices: Signal<u64>,
}

impl Acting {
    /// Acting on `source`'s processes.
    pub(super) fn new(source: &Source) -> Self {
        Self {
            actor: Signal::new(RefCell::new(Actor::new(source))),
            request: Signal::new(None),
            notice: Signal::new(None),
            notices: Signal::new(0),
        }
    }

    /// What may be done with `process` now.
    pub(super) fn standing(self, process: (u32, u64)) -> Standing {
        self.with_actor(|actor| Self::read_standing(actor, process))
    }

    /// Calls `f` with the actor, tracking nothing.
    fn with_actor<R>(self, f: impl FnOnce(&mut Actor) -> R) -> R {
        untracked(|| self.actor.with(|actor| f(&mut actor.borrow_mut())))
    }

    fn read_standing(actor: &mut Actor, process: (u32, u64)) -> Standing {
        let me = match actor.credentials() {
            Ok(me) => me,
            Err(why) => return Standing::Refused(format!("rinchmon's rights {why}.")),
        };
        match actor.target(process) {
            Ok(Some(target)) => Standing::Known { me, target },
            Ok(None) => Standing::Refused("It has ended.".to_owned()),
            Err(why) => Standing::Refused(format!("Its credentials {why}.")),
        }
    }

    /// Asks, in the dialog, to confirm `ask` for `named`.
    pub(super) fn ask(self, named: Named, ask: Ask) {
        self.request.set(Some(Request::Process { named, ask }));
    }

    /// Asks to confirm sending `named` a signal, offering those it may be
    /// sent.
    pub(super) fn ask_signal(self, named: Named) {
        let standing = self.standing(named.process);
        let allowed: Vec<Sig> = Sig::ALL
            .into_iter()
            .filter(|&sig| standing.signal(sig).is_ok())
            .collect();
        if allowed.is_empty() {
            let why = standing.signal(Sig::Term).err().unwrap_or_default();
            self.tell(
                true,
                format!("No signal can be sent to {}. {why}", named.title()),
            );
        } else {
            self.ask(named, Ask::Signal { allowed });
        }
    }

    /// Asks to confirm a new priority for `named`, offering the values it
    /// may be given.
    pub(super) fn ask_priority(self, named: Named) {
        let standing = self.standing(named.process);
        match (&standing, standing.priority()) {
            (Standing::Known { target, .. }, Ok(priority)) => {
                let limit = target.nice_limit;
                self.ask(named, Ask::Priority { priority, limit });
            }
            (_, refused) => {
                let why = refused.err().unwrap_or_default();
                let title = named.title();
                self.tell(
                    true,
                    format!("The priority of {title} cannot be changed. {why}"),
                );
            }
        }
    }

    /// Sends `sig` to `named`, and tells the outcome.
    pub(super) fn send(self, named: &Named, sig: Sig) {
        let sent = self.with_actor(|actor| actor.send(named.process, sig));
        let title = named.title();
        match sent {
            Ok(()) => self.tell(false, format!("Sent {sig} to {title}.")),
            Err(why) => self.tell(true, format!("{sig} was not sent to {title}: {why}.")),
        }
    }

    /// Gives `named` the nice value `nice`, and tells the outcome.
    pub(super) fn renice(self, named: &Named, nice: i8) {
        let reniced = self.with_actor(|actor| actor.renice(named.process, nice));
        let title = named.title();
        match reniced {
            Ok(()) => self.tell(false, format!("{title} now has nice value {nice}.")),
            Err(why) => self.tell(
                true,
                format!("The priority of {title} was not changed: {why}."),
            ),
        }
    }

    /// Tells `text` in the notice: an outcome that `failed` stays until
    /// closed, another closes itself after a while.
    fn tell(self, failed: bool, text: String) {
        let id = untracked(|| self.notices.get()) + 1;
        self.notices.set(id);
        self.notice.set(Some(Notice { id, failed, text }));
        if !failed {
            let notice = self.notice;
            set_timeout(NOTICE_MS, move || {
                if notice.with(|shown| shown.as_ref().is_some_and(|shown| shown.id == id)) {
                    notice.set(None);
                }
            });
        }
    }
}
